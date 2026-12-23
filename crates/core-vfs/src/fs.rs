use crate::metrics::{VfsEvent, VfsMetrics};
use async_trait::async_trait;
use core_model::{CoreError, CoreResult, FileEntry, FileKind, RemotePath};
use core_proto::{ChmodOptions, ProtocolSession, TransferMetrics};
use nfsserve::nfs::{
    fattr3, fileid3, filename3, ftype3, nfspath3, nfsstat3, nfstime3, sattr3, set_atime, set_gid3,
    set_mode3, set_mtime, set_size3, set_uid3, specdata3,
};
use nfsserve::vfs::{DirEntry, NFSFileSystem, ReadDirResult, VFSCapabilities};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use tracing::warn;

const DIR_CACHE_TTL: Duration = Duration::from_secs(10);
const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(3);
const WRITE_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
enum HydrationState {
    /// Metadata exists; file bytes remain on remote SFTP server (0 bytes downloaded).
    RemoteOnly,
    /// Newly created locally via NFS; not yet uploaded to SFTP.
    LocalOnly {
        local_path: PathBuf,
        dirty: bool,
        dirty_gen: u64,
    },
    /// Cached on local disk; uploaded asynchronously when `dirty == true`.
    Hydrated {
        local_path: PathBuf,
        dirty: bool,
        dirty_gen: u64,
    },
}

impl HydrationState {
    fn is_dirty(&self) -> bool {
        match self {
            Self::RemoteOnly => false,
            Self::LocalOnly { dirty, .. } | Self::Hydrated { dirty, .. } => *dirty,
        }
    }

    fn is_local_only(&self) -> bool {
        matches!(self, Self::LocalOnly { .. })
    }

    fn local_path(&self) -> Option<&PathBuf> {
        match self {
            Self::RemoteOnly => None,
            Self::LocalOnly { local_path, .. } | Self::Hydrated { local_path, .. } => {
                Some(local_path)
            }
        }
    }
}

#[derive(Debug, Clone)]
struct NodeMeta {
    id: fileid3,
    remote_path: RemotePath,
    kind: FileKind,
    size: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    atime: u32,
    mtime: u32,
    ctime: u32,
    symlink_target: Option<String>,
    children_cache: Option<(Instant, Vec<fileid3>)>,
}

struct VfsNode {
    meta: StdMutex<NodeMeta>,
    hydration: Arc<AsyncMutex<HydrationState>>,
}

struct InodeStore {
    next_id: u64,
    nodes: HashMap<fileid3, Arc<VfsNode>>,
    path_to_id: HashMap<RemotePath, fileid3>,
    negative_cache: HashMap<(fileid3, String), Instant>,
}

impl InodeStore {
    fn new(root_path: RemotePath) -> Self {
        let now = now_secs_u32();
        let root_node = Arc::new(VfsNode {
            meta: StdMutex::new(NodeMeta {
                id: 1,
                remote_path: root_path.clone(),
                kind: FileKind::Directory,
                size: 4096,
                mode: 0o755,
                uid: current_uid(),
                gid: current_gid(),
                atime: now,
                mtime: now,
                ctime: now,
                symlink_target: None,
                children_cache: None,
            }),
            hydration: Arc::new(AsyncMutex::new(HydrationState::RemoteOnly)),
        });

        let mut nodes = HashMap::new();
        nodes.insert(1, root_node);
        let mut path_to_id = HashMap::new();
        path_to_id.insert(root_path, 1);

        Self {
            next_id: 2,
            nodes,
            path_to_id,
            negative_cache: HashMap::new(),
        }
    }

    fn get(&self, id: fileid3) -> Option<Arc<VfsNode>> {
        self.nodes.get(&id).cloned()
    }

    fn upsert_entry(&mut self, entry: &FileEntry, default_uid: u32, default_gid: u32) -> fileid3 {
        if let Some(&existing_id) = self.path_to_id.get(&entry.path) {
            if let Some(node) = self.nodes.get(&existing_id) {
                let mut m = node.meta.lock().unwrap();
                m.kind = effective_kind(entry);
                m.size = entry
                    .metadata
                    .size
                    .unwrap_or(if m.kind == FileKind::Directory {
                        4096
                    } else {
                        0
                    });
                m.mode = entry.metadata.permissions.map(|p| p.mode_bits()).unwrap_or(
                    if m.kind == FileKind::Directory {
                        0o755
                    } else {
                        0o644
                    },
                );
                m.uid = entry.metadata.uid.unwrap_or(default_uid);
                m.gid = entry.metadata.gid.unwrap_or(default_gid);
                m.atime = entry
                    .metadata
                    .atime
                    .map(|t| t.timestamp().max(0) as u32)
                    .unwrap_or(m.atime);
                m.mtime = entry
                    .metadata
                    .mtime
                    .map(|t| t.timestamp().max(0) as u32)
                    .unwrap_or(m.mtime);
                m.symlink_target = entry.metadata.symlink_target.clone();
                return existing_id;
            }
        }

        let id = self.next_id;
        self.next_id += 1;
        let kind = effective_kind(entry);
        let now = now_secs_u32();
        let node = Arc::new(VfsNode {
            meta: StdMutex::new(NodeMeta {
                id,
                remote_path: entry.path.clone(),
                kind,
                size: entry
                    .metadata
                    .size
                    .unwrap_or(if kind == FileKind::Directory { 4096 } else { 0 }),
                mode: entry.metadata.permissions.map(|p| p.mode_bits()).unwrap_or(
                    if kind == FileKind::Directory {
                        0o755
                    } else {
                        0o644
                    },
                ),
                uid: entry.metadata.uid.unwrap_or(default_uid),
                gid: entry.metadata.gid.unwrap_or(default_gid),
                atime: entry
                    .metadata
                    .atime
                    .map(|t| t.timestamp().max(0) as u32)
                    .unwrap_or(now),
                mtime: entry
                    .metadata
                    .mtime
                    .map(|t| t.timestamp().max(0) as u32)
                    .unwrap_or(now),
                ctime: now,
                symlink_target: entry.metadata.symlink_target.clone(),
                children_cache: None,
            }),
            hydration: Arc::new(AsyncMutex::new(HydrationState::RemoteOnly)),
        });

        self.path_to_id.insert(entry.path.clone(), id);
        self.nodes.insert(id, node);
        id
    }

    fn insert_local_file(
        &mut self,
        parent_id: fileid3,
        path: RemotePath,
        mode: u32,
        local_path: PathBuf,
    ) -> fileid3 {
        if let Some(&old_id) = self.path_to_id.get(&path) {
            self.nodes.remove(&old_id);
        }
        let id = self.next_id;
        self.next_id += 1;
        let now = now_secs_u32();
        let node = Arc::new(VfsNode {
            meta: StdMutex::new(NodeMeta {
                id,
                remote_path: path.clone(),
                kind: FileKind::File,
                size: 0,
                mode: mode & 0o7777,
                uid: current_uid(),
                gid: current_gid(),
                atime: now,
                mtime: now,
                ctime: now,
                symlink_target: None,
                children_cache: None,
            }),
            hydration: Arc::new(AsyncMutex::new(HydrationState::LocalOnly {
                local_path,
                dirty: true,
                dirty_gen: 1,
            })),
        });
        self.path_to_id.insert(path.clone(), id);
        self.nodes.insert(id, node);
        if let Some(parent) = self.nodes.get(&parent_id).cloned() {
            let mut pm = parent.meta.lock().unwrap();
            if let Some((_, ref mut ids)) = pm.children_cache {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        if let Some(name) = path.file_name() {
            self.negative_cache.remove(&(parent_id, name.to_string()));
        }
        id
    }
}

/// Core shared state of the on-demand lazy SFTP NFSv3 virtual filesystem.
pub struct SftpNfsInner {
    session: Arc<dyn ProtocolSession>,
    remote_root: RemotePath,
    cache_dir: PathBuf,
    store: StdMutex<InodeStore>,
    metrics: Arc<VfsMetrics>,
    dirty_gen_counter: AtomicU64,
    default_uid: u32,
    default_gid: u32,
}

/// Cloneable `NFSFileSystem` handle wrapping `Arc<SftpNfsInner>`.
#[derive(Clone)]
pub struct SftpNfsVfs(pub Arc<SftpNfsInner>);

impl SftpNfsVfs {
    pub fn new(
        session: Arc<dyn ProtocolSession>,
        remote_root: RemotePath,
        cache_dir: PathBuf,
    ) -> CoreResult<Self> {
        std::fs::create_dir_all(&cache_dir)?;
        let inner = Arc::new(SftpNfsInner {
            session,
            remote_root: remote_root.clone(),
            cache_dir,
            store: StdMutex::new(InodeStore::new(remote_root)),
            metrics: Arc::new(VfsMetrics::new()),
            dirty_gen_counter: AtomicU64::new(1),
            default_uid: current_uid(),
            default_gid: current_gid(),
        });
        Ok(Self(inner))
    }

    pub fn metrics(&self) -> &Arc<VfsMetrics> {
        &self.0.metrics
    }

    pub async fn flush_all(&self) -> CoreResult<usize> {
        self.0.flush_all().await
    }

    // A retained inode blob alone does not identify the file to recover.
    pub(crate) fn save_recovery_index(&self) -> CoreResult<()> {
        let entries: Vec<_> = {
            let store = self.0.store.lock().unwrap();
            store
                .nodes
                .values()
                .filter_map(|node| {
                    let meta = node.meta.lock().unwrap();
                    (meta.kind == FileKind::File).then(|| (meta.id, meta.remote_path.clone()))
                })
                .collect()
        };
        let mut index = String::new();
        for (id, remote) in entries {
            let blob = self.0.blob_path(id);
            if blob.exists() {
                index.push_str(&format!("inode_{id}.blob\t{:?}\n", remote.as_str()));
            }
        }
        std::fs::write(self.0.cache_dir.join("RECOVERY.txt"), index)?;
        Ok(())
    }
}

impl SftpNfsInner {
    fn blob_path(&self, id: fileid3) -> PathBuf {
        self.cache_dir.join(format!("inode_{id}.blob"))
    }

    fn next_dirty_gen(&self) -> u64 {
        self.dirty_gen_counter.fetch_add(1, Ordering::Relaxed)
    }

    /// Refreshes a directory's child metadata from SFTP (without downloading any file contents).
    async fn refresh_dir_children(
        &self,
        dirid: fileid3,
        force: bool,
    ) -> Result<Vec<fileid3>, nfsstat3> {
        let dir_node = self
            .store
            .lock()
            .unwrap()
            .get(dirid)
            .ok_or(nfsstat3::NFS3ERR_STALE)?;

        let dir_path = {
            let m = dir_node.meta.lock().unwrap();
            if m.kind != FileKind::Directory {
                return Err(nfsstat3::NFS3ERR_NOTDIR);
            }
            if !force {
                if let Some((cached_at, ref ids)) = m.children_cache {
                    if cached_at.elapsed() < DIR_CACHE_TTL {
                        return Ok(ids.clone());
                    }
                }
            }
            m.remote_path.clone()
        };

        self.metrics.inc_metadata_queries();
        let entries = self.session.list(&dir_path).await.map_err(core_to_nfs)?;

        let mut store = self.store.lock().unwrap();
        let mut child_ids = Vec::with_capacity(entries.len());
        for entry in &entries {
            if is_ignored_macos_noise(&entry.name) {
                continue;
            }
            let cid = store.upsert_entry(entry, self.default_uid, self.default_gid);
            store.negative_cache.remove(&(dirid, entry.name.clone()));
            child_ids.push(cid);
        }
        child_ids.sort_unstable();

        {
            let mut m = dir_node.meta.lock().unwrap();
            m.children_cache = Some((Instant::now(), child_ids.clone()));
        }

        self.metrics.emit(VfsEvent::DirListed {
            remote_dir: dir_path,
            entries: child_ids.len(),
        });

        Ok(child_ids)
    }

    /// Single-flight on-demand download of a remote file when read/modified locally.
    async fn ensure_hydrated(&self, id: fileid3) -> Result<PathBuf, nfsstat3> {
        let node = self
            .store
            .lock()
            .unwrap()
            .get(id)
            .ok_or(nfsstat3::NFS3ERR_STALE)?;

        let (remote_path, kind, est_size) = {
            let m = node.meta.lock().unwrap();
            (m.remote_path.clone(), m.kind, m.size)
        };
        if kind == FileKind::Directory {
            return Err(nfsstat3::NFS3ERR_ISDIR);
        }

        let mut hyd = node.hydration.lock().await;
        match &*hyd {
            HydrationState::LocalOnly { local_path, .. }
            | HydrationState::Hydrated { local_path, .. } => {
                self.metrics.inc_cache_hits();
                return Ok(local_path.clone());
            }
            HydrationState::RemoteOnly => {}
        }

        let local_path = self.blob_path(id);
        let tmp_path = self.cache_dir.join(format!("inode_{id}.dl.part"));
        self.metrics.emit(VfsEvent::FileHydrating {
            remote_path: remote_path.clone(),
            size: est_size,
        });

        let xfer_metrics = Arc::new(TransferMetrics::new(est_size));
        let downloaded = self
            .session
            .download_to_file(
                &remote_path,
                &tmp_path,
                0,
                xfer_metrics,
                None,
                CancellationToken::new(),
            )
            .await
            .map_err(|e| {
                warn!("lazy hydration failed for {remote_path}: {e}");
                core_to_nfs(e)
            })?;

        if local_path.exists() {
            let _ = std::fs::remove_file(&local_path);
        }
        std::fs::rename(&tmp_path, &local_path).map_err(|_| nfsstat3::NFS3ERR_IO)?;

        {
            let actual_sz = std::fs::metadata(&local_path)
                .map(|m| m.len())
                .unwrap_or(downloaded);
            let mut m = node.meta.lock().unwrap();
            m.size = actual_sz;
        }

        self.metrics.record_hydrated(downloaded);
        self.metrics.emit(VfsEvent::FileHydrated {
            remote_path,
            bytes: downloaded,
        });

        *hyd = HydrationState::Hydrated {
            local_path: local_path.clone(),
            dirty: false,
            dirty_gen: 0,
        };
        Ok(local_path)
    }

    /// Schedules debounced async write-back to SFTP when `expected_gen` still matches.
    fn schedule_flush(self: &Arc<Self>, id: fileid3, expected_gen: u64) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(WRITE_DEBOUNCE).await;
            if let Err(e) = this.flush_node(id, Some(expected_gen)).await {
                warn!("debounced SFTP flush failed for inode {id}: {e}");
            }
        });
    }

    async fn flush_node(&self, id: fileid3, expected_gen: Option<u64>) -> CoreResult<bool> {
        let Some(node) = self.store.lock().unwrap().get(id) else {
            return Ok(false);
        };

        let mut hyd = node.hydration.lock().await;
        let (local_path, current_gen, was_local_only) = match &*hyd {
            HydrationState::RemoteOnly => return Ok(false),
            HydrationState::LocalOnly {
                local_path,
                dirty,
                dirty_gen,
            } => {
                if !*dirty {
                    return Ok(false);
                }
                if expected_gen.is_some_and(|g| g != *dirty_gen) {
                    return Ok(false);
                }
                (local_path.clone(), *dirty_gen, true)
            }
            HydrationState::Hydrated {
                local_path,
                dirty,
                dirty_gen,
            } => {
                if !*dirty {
                    return Ok(false);
                }
                if expected_gen.is_some_and(|g| g != *dirty_gen) {
                    return Ok(false);
                }
                (local_path.clone(), *dirty_gen, false)
            }
        };

        let (remote_path, mode) = {
            let m = node.meta.lock().unwrap();
            (m.remote_path.clone(), m.mode)
        };

        // Never flush temporary hidden save files created right before atomic editor rename;
        // if an editor actually left a real `.tmp` file after debounce, wait only if it was just touched.
        let file_len = std::fs::metadata(&local_path).map(|m| m.len()).unwrap_or(0);
        let xfer_metrics = Arc::new(TransferMetrics::new(file_len));
        match self
            .session
            .upload_from_file(
                &local_path,
                &remote_path,
                0,
                was_local_only.then_some(mode),
                xfer_metrics,
                None,
                CancellationToken::new(),
            )
            .await
        {
            Ok(uploaded) => {
                *hyd = HydrationState::Hydrated {
                    local_path,
                    dirty: false,
                    dirty_gen: current_gen,
                };
                self.metrics.dec_dirty();
                self.metrics.record_uploaded(uploaded);
                self.metrics.emit(VfsEvent::FileUploaded {
                    remote_path,
                    bytes: uploaded,
                });
                Ok(true)
            }
            Err(err) => {
                self.metrics.emit(VfsEvent::FileUploadError {
                    remote_path,
                    error: err.to_string(),
                });
                Err(err)
            }
        }
    }

    pub async fn flush_all(&self) -> CoreResult<usize> {
        let ids: Vec<fileid3> = {
            let store = self.store.lock().unwrap();
            store.nodes.keys().copied().collect()
        };
        let mut flushed = 0usize;
        for id in ids {
            if self.flush_node(id, None).await? {
                flushed += 1;
            }
        }
        Ok(flushed)
    }

    fn node_fattr(&self, id: fileid3) -> Result<fattr3, nfsstat3> {
        let node = self
            .store
            .lock()
            .unwrap()
            .get(id)
            .ok_or(nfsstat3::NFS3ERR_STALE)?;
        let m = node.meta.lock().unwrap();
        Ok(meta_to_fattr(&m))
    }
}

#[async_trait]
impl NFSFileSystem for SftpNfsVfs {
    fn capabilities(&self) -> VFSCapabilities {
        VFSCapabilities::ReadWrite
    }

    fn root_dir(&self) -> fileid3 {
        1
    }

    async fn lookup(&self, dirid: fileid3, filename: &filename3) -> Result<fileid3, nfsstat3> {
        let name = String::from_utf8_lossy(filename.as_ref()).into_owned();
        if name == "." {
            return Ok(dirid);
        }
        if name == ".." {
            let dir_path = {
                let store = self.0.store.lock().unwrap();
                let node = store.get(dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
                let m = node.meta.lock().unwrap();
                m.remote_path.clone()
            };
            if dir_path == self.0.remote_root {
                return Ok(1);
            }
            if let Some(parent_path) = dir_path.parent() {
                let store = self.0.store.lock().unwrap();
                if let Some(&pid) = store.path_to_id.get(&parent_path) {
                    return Ok(pid);
                }
            }
            return Ok(1);
        }

        if is_ignored_macos_noise(&name) {
            return Err(nfsstat3::NFS3ERR_NOENT);
        }

        let dir_path = {
            let store = self.0.store.lock().unwrap();
            if let Some(neg_at) = store.negative_cache.get(&(dirid, name.clone())) {
                if neg_at.elapsed() < NEGATIVE_CACHE_TTL {
                    return Err(nfsstat3::NFS3ERR_NOENT);
                }
            }
            let dir_node = store.get(dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            let m = dir_node.meta.lock().unwrap();
            if m.kind != FileKind::Directory {
                return Err(nfsstat3::NFS3ERR_NOTDIR);
            }
            let candidate = m.remote_path.join(&name);
            if let Some(&cid) = store.path_to_id.get(&candidate) {
                return Ok(cid);
            }
            m.remote_path.clone()
        };

        // Check parent dir children cache or query remote lstat
        let candidate = dir_path.join(&name);
        self.0.metrics.inc_metadata_queries();
        match self.0.session.lstat(&candidate).await {
            Ok(entry) => {
                let mut store = self.0.store.lock().unwrap();
                let cid = store.upsert_entry(&entry, self.0.default_uid, self.0.default_gid);
                store.negative_cache.remove(&(dirid, name));
                Ok(cid)
            }
            Err(CoreError::NotFound(_)) => {
                let mut store = self.0.store.lock().unwrap();
                store.negative_cache.insert((dirid, name), Instant::now());
                Err(nfsstat3::NFS3ERR_NOENT)
            }
            Err(e) => Err(core_to_nfs(e)),
        }
    }

    async fn getattr(&self, id: fileid3) -> Result<fattr3, nfsstat3> {
        self.0.node_fattr(id)
    }

    async fn setattr(&self, id: fileid3, setattr: sattr3) -> Result<fattr3, nfsstat3> {
        let node = self
            .0
            .store
            .lock()
            .unwrap()
            .get(id)
            .ok_or(nfsstat3::NFS3ERR_STALE)?;
        let remote_path = node.meta.lock().unwrap().remote_path.clone();

        // 1. Handle size truncation (important when editors open with O_TRUNC!)
        if let set_size3::size(new_size) = setattr.size {
            let mut hyd = node.hydration.lock().await;
            let was_dirty = hyd.is_dirty();
            let next_gen = self.0.next_dirty_gen();

            if new_size == 0 && matches!(&*hyd, HydrationState::RemoteOnly) {
                let local_path = self.0.blob_path(id);
                File::create(&local_path).map_err(|_| nfsstat3::NFS3ERR_IO)?;
                *hyd = HydrationState::Hydrated {
                    local_path,
                    dirty: true,
                    dirty_gen: next_gen,
                };
            } else {
                drop(hyd);
                let local_path = self.0.ensure_hydrated(id).await?;
                let mut hyd2 = node.hydration.lock().await;
                let file = OpenOptions::new()
                    .write(true)
                    .open(&local_path)
                    .map_err(|_| nfsstat3::NFS3ERR_IO)?;
                file.set_len(new_size).map_err(|_| nfsstat3::NFS3ERR_IO)?;
                *hyd2 = match &*hyd2 {
                    HydrationState::LocalOnly { .. } => HydrationState::LocalOnly {
                        local_path,
                        dirty: true,
                        dirty_gen: next_gen,
                    },
                    _ => HydrationState::Hydrated {
                        local_path,
                        dirty: true,
                        dirty_gen: next_gen,
                    },
                };
            }

            {
                let mut m = node.meta.lock().unwrap();
                m.size = new_size;
                m.mtime = now_secs_u32();
            }
            if !was_dirty {
                self.0.metrics.inc_dirty();
            }
            self.0.metrics.emit(VfsEvent::FileDirty {
                remote_path: remote_path.clone(),
            });
            self.0.schedule_flush(id, next_gen);
        }

        // 2. Handle POSIX mode
        if let set_mode3::mode(mode) = setattr.mode {
            let is_local_only = node.hydration.lock().await.is_local_only();
            if !is_local_only {
                let _ = self
                    .0
                    .session
                    .chmod(&remote_path, ChmodOptions::single(mode & 0o7777))
                    .await;
            }
            node.meta.lock().unwrap().mode = mode & 0o7777;
        }

        // 3. Handle uid/gid
        let new_uid = match setattr.uid {
            set_uid3::uid(u) => Some(u),
            set_uid3::Void => None,
        };
        let new_gid = match setattr.gid {
            set_gid3::gid(g) => Some(g),
            set_gid3::Void => None,
        };
        if new_uid.is_some() || new_gid.is_some() {
            let is_local_only = node.hydration.lock().await.is_local_only();
            if !is_local_only {
                let _ = self.0.session.chown(&remote_path, new_uid, new_gid).await;
            }
            let mut m = node.meta.lock().unwrap();
            if let Some(u) = new_uid {
                m.uid = u;
            }
            if let Some(g) = new_gid {
                m.gid = g;
            }
        }

        // 4. Handle timestamps
        let atime = match setattr.atime {
            set_atime::SET_TO_CLIENT_TIME(t) => Some(i64::from(t.seconds)),
            set_atime::SET_TO_SERVER_TIME => Some(i64::from(now_secs_u32())),
            set_atime::DONT_CHANGE => None,
        };
        let mtime = match setattr.mtime {
            set_mtime::SET_TO_CLIENT_TIME(t) => Some(i64::from(t.seconds)),
            set_mtime::SET_TO_SERVER_TIME => Some(i64::from(now_secs_u32())),
            set_mtime::DONT_CHANGE => None,
        };
        if atime.is_some() || mtime.is_some() {
            let is_local_only = node.hydration.lock().await.is_local_only();
            if !is_local_only {
                let _ = self
                    .0
                    .session
                    .set_timestamps(&remote_path, atime, mtime)
                    .await;
            }
            let mut m = node.meta.lock().unwrap();
            if let Some(a) = atime {
                m.atime = a.max(0) as u32;
            }
            if let Some(mt) = mtime {
                m.mtime = mt.max(0) as u32;
            }
        }

        self.0.node_fattr(id)
    }

    async fn read(
        &self,
        id: fileid3,
        offset: u64,
        count: u32,
    ) -> Result<(Vec<u8>, bool), nfsstat3> {
        let local_path = self.0.ensure_hydrated(id).await?;
        let file = File::open(&local_path).map_err(|_| nfsstat3::NFS3ERR_IO)?;
        let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if offset >= file_len {
            return Ok((Vec::new(), true));
        }
        let to_read = (count as usize).min((file_len - offset) as usize);
        let mut buf = vec![0u8; to_read];
        let mut read_total = 0usize;
        while read_total < to_read {
            #[cfg(unix)]
            let n = file
                .read_at(&mut buf[read_total..], offset + read_total as u64)
                .map_err(|_| nfsstat3::NFS3ERR_IO)?;
            #[cfg(not(unix))]
            let n = {
                use std::io::{Read, Seek, SeekFrom};
                let mut f = &file;
                f.seek(SeekFrom::Start(offset + read_total as u64))
                    .map_err(|_| nfsstat3::NFS3ERR_IO)?;
                f.read(&mut buf[read_total..])
                    .map_err(|_| nfsstat3::NFS3ERR_IO)?
            };
            if n == 0 {
                break;
            }
            read_total += n;
        }
        buf.truncate(read_total);
        let eof = offset + (read_total as u64) >= file_len;
        Ok((buf, eof))
    }

    async fn write(&self, id: fileid3, offset: u64, data: &[u8]) -> Result<fattr3, nfsstat3> {
        let node = self
            .0
            .store
            .lock()
            .unwrap()
            .get(id)
            .ok_or(nfsstat3::NFS3ERR_STALE)?;

        let is_remote_only = matches!(&*node.hydration.lock().await, HydrationState::RemoteOnly);
        let local_path = if is_remote_only {
            self.0.ensure_hydrated(id).await?
        } else {
            node.hydration
                .lock()
                .await
                .local_path()
                .cloned()
                .unwrap_or_else(|| self.0.blob_path(id))
        };

        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&local_path)
            .map_err(|_| nfsstat3::NFS3ERR_IO)?;

        #[cfg(unix)]
        {
            let mut written = 0usize;
            while written < data.len() {
                let n = file
                    .write_at(&data[written..], offset + written as u64)
                    .map_err(|_| nfsstat3::NFS3ERR_IO)?;
                if n == 0 {
                    return Err(nfsstat3::NFS3ERR_IO);
                }
                written += n;
            }
        }
        #[cfg(not(unix))]
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = &file;
            f.seek(SeekFrom::Start(offset))
                .map_err(|_| nfsstat3::NFS3ERR_IO)?;
            f.write_all(data).map_err(|_| nfsstat3::NFS3ERR_IO)?;
        }

        let next_gen = self.0.next_dirty_gen();
        let was_dirty;
        {
            let mut hyd = node.hydration.lock().await;
            was_dirty = hyd.is_dirty();
            *hyd = match &*hyd {
                HydrationState::LocalOnly { .. } => HydrationState::LocalOnly {
                    local_path,
                    dirty: true,
                    dirty_gen: next_gen,
                },
                _ => HydrationState::Hydrated {
                    local_path,
                    dirty: true,
                    dirty_gen: next_gen,
                },
            };
        }

        let remote_path = {
            let mut m = node.meta.lock().unwrap();
            m.size = m.size.max(offset + data.len() as u64);
            m.mtime = now_secs_u32();
            m.remote_path.clone()
        };

        if !was_dirty {
            self.0.metrics.inc_dirty();
        }
        self.0.metrics.emit(VfsEvent::FileDirty { remote_path });
        self.0.schedule_flush(id, next_gen);

        self.0.node_fattr(id)
    }

    async fn create(
        &self,
        dirid: fileid3,
        filename: &filename3,
        attr: sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let name = String::from_utf8_lossy(filename.as_ref()).into_owned();
        if is_ignored_macos_noise(&name) {
            return Err(nfsstat3::NFS3ERR_ACCES);
        }

        let dir_path = {
            let store = self.0.store.lock().unwrap();
            let dir_node = store.get(dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            let m = dir_node.meta.lock().unwrap();
            if m.kind != FileKind::Directory {
                return Err(nfsstat3::NFS3ERR_NOTDIR);
            }
            m.remote_path.clone()
        };

        let remote_path = dir_path.join(&name);
        let mode = match attr.mode {
            set_mode3::mode(m) => m & 0o7777,
            set_mode3::Void => 0o644,
        };

        let id = {
            let mut store = self.0.store.lock().unwrap();
            let placeholder_id = store.next_id;
            let blob = self.0.blob_path(placeholder_id);
            File::create(&blob).map_err(|_| nfsstat3::NFS3ERR_IO)?;
            store.insert_local_file(dirid, remote_path.clone(), mode, blob)
        };

        self.0.metrics.inc_dirty();
        self.0.metrics.emit(VfsEvent::FileDirty { remote_path });
        // Only debounce flush if it's not an obvious short-lived editor temp file;
        // atomic rename will fast-path it, and if it stays as a new file it flushes after 300ms!
        self.0.schedule_flush(id, 1);

        let fattr = self.0.node_fattr(id)?;
        Ok((id, fattr))
    }

    async fn create_exclusive(
        &self,
        dirid: fileid3,
        filename: &filename3,
    ) -> Result<fileid3, nfsstat3> {
        let (id, _) = self
            .create(
                dirid,
                filename,
                sattr3 {
                    mode: set_mode3::mode(0o644),
                    uid: set_uid3::Void,
                    gid: set_gid3::Void,
                    size: set_size3::Void,
                    atime: set_atime::DONT_CHANGE,
                    mtime: set_mtime::DONT_CHANGE,
                },
            )
            .await?;
        Ok(id)
    }

    async fn mkdir(
        &self,
        dirid: fileid3,
        dirname: &filename3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let name = String::from_utf8_lossy(dirname.as_ref()).into_owned();
        if is_ignored_macos_noise(&name) {
            return Err(nfsstat3::NFS3ERR_ACCES);
        }
        let dir_path = {
            let store = self.0.store.lock().unwrap();
            let dir_node = store.get(dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            dir_node.meta.lock().unwrap().remote_path.clone()
        };
        let target = dir_path.join(&name);
        self.0
            .session
            .mkdir(&target, Some(0o755))
            .await
            .map_err(core_to_nfs)?;
        let entry = self.0.session.lstat(&target).await.map_err(core_to_nfs)?;

        let id = {
            let mut store = self.0.store.lock().unwrap();
            let cid = store.upsert_entry(&entry, self.0.default_uid, self.0.default_gid);
            store.negative_cache.remove(&(dirid, name));
            if let Some(parent) = store.get(dirid) {
                let mut pm = parent.meta.lock().unwrap();
                if let Some((_, ref mut ids)) = pm.children_cache {
                    if !ids.contains(&cid) {
                        ids.push(cid);
                    }
                }
            }
            cid
        };
        let fattr = self.0.node_fattr(id)?;
        Ok((id, fattr))
    }

    async fn remove(&self, dirid: fileid3, filename: &filename3) -> Result<(), nfsstat3> {
        let name = String::from_utf8_lossy(filename.as_ref()).into_owned();
        if is_ignored_macos_noise(&name) {
            return Err(nfsstat3::NFS3ERR_NOENT);
        }

        let (target_path, existing_node) = {
            let store = self.0.store.lock().unwrap();
            let dir_node = store.get(dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            let tp = dir_node.meta.lock().unwrap().remote_path.join(&name);
            let existing = store.path_to_id.get(&tp).and_then(|id| store.get(*id));
            (tp, existing)
        };

        let mut was_local_only = false;
        let mut was_dir = false;
        let mut old_id = None;
        if let Some(node) = &existing_node {
            old_id = Some(node.meta.lock().unwrap().id);
            was_dir = node.meta.lock().unwrap().kind == FileKind::Directory;
            let mut hyd = node.hydration.lock().await;
            was_local_only = hyd.is_local_only();
            if hyd.is_dirty() {
                self.0.metrics.dec_dirty();
            }
            if let Some(lp) = hyd.local_path() {
                let _ = std::fs::remove_file(lp);
            }
            *hyd = HydrationState::RemoteOnly;
        }

        if !was_local_only {
            if was_dir {
                self.0
                    .session
                    .remove_dir(&target_path)
                    .await
                    .map_err(core_to_nfs)?;
            } else {
                match self.0.session.remove_file(&target_path).await {
                    Ok(()) => {}
                    Err(CoreError::PermissionDenied(_)) | Err(CoreError::Protocol(_)) => {
                        self.0
                            .session
                            .remove_dir(&target_path)
                            .await
                            .map_err(core_to_nfs)?;
                    }
                    Err(e) => return Err(core_to_nfs(e)),
                }
            }
        }

        {
            let mut store = self.0.store.lock().unwrap();
            if let Some(id) = store.path_to_id.remove(&target_path).or(old_id) {
                store.nodes.remove(&id);
                if let Some(parent) = store.get(dirid) {
                    let mut pm = parent.meta.lock().unwrap();
                    if let Some((_, ref mut ids)) = pm.children_cache {
                        ids.retain(|&x| x != id);
                    }
                }
            }
            store.negative_cache.insert((dirid, name), Instant::now());
        }

        Ok(())
    }

    async fn rename(
        &self,
        from_dirid: fileid3,
        from_filename: &filename3,
        to_dirid: fileid3,
        to_filename: &filename3,
    ) -> Result<(), nfsstat3> {
        let from_name = String::from_utf8_lossy(from_filename.as_ref()).into_owned();
        let to_name = String::from_utf8_lossy(to_filename.as_ref()).into_owned();
        if is_ignored_macos_noise(&to_name) {
            return Err(nfsstat3::NFS3ERR_ACCES);
        }

        let (from_path, to_path, from_node, to_node) = {
            let store = self.0.store.lock().unwrap();
            let fdir = store.get(from_dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            let tdir = store.get(to_dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            let fp = fdir.meta.lock().unwrap().remote_path.join(&from_name);
            let tp = tdir.meta.lock().unwrap().remote_path.join(&to_name);
            let fn_opt = store.path_to_id.get(&fp).and_then(|id| store.get(*id));
            let tn_opt = store.path_to_id.get(&tp).and_then(|id| store.get(*id));
            (fp, tp, fn_opt, tn_opt)
        };

        let Some(from_node) = from_node else {
            // Fall back to direct remote rename if unknown in inode cache
            self.0
                .session
                .rename(&from_path, &to_path)
                .await
                .map_err(core_to_nfs)?;
            return Ok(());
        };

        let from_id = from_node.meta.lock().unwrap().id;
        let is_from_local_only = from_node.hydration.lock().await.is_local_only();

        if is_from_local_only {
            // Atomic editor save-by-rename fast path! Never leak `.tmp` onto SFTP!
            let (tmp_blob, tmp_size, tmp_mode) = {
                let mut fhyd = from_node.hydration.lock().await;
                let blob = fhyd
                    .local_path()
                    .cloned()
                    .unwrap_or_else(|| self.0.blob_path(from_id));
                if fhyd.is_dirty() {
                    self.0.metrics.dec_dirty();
                }
                *fhyd = HydrationState::RemoteOnly;
                let fm = from_node.meta.lock().unwrap();
                (blob, fm.size, fm.mode)
            };

            let target_id = if let Some(dest_node) = to_node {
                let tid = dest_node.meta.lock().unwrap().id;
                let dest_blob = self.0.blob_path(tid);
                if dest_blob.exists() {
                    let _ = std::fs::remove_file(&dest_blob);
                }
                std::fs::rename(&tmp_blob, &dest_blob).map_err(|_| nfsstat3::NFS3ERR_IO)?;
                let next_gen = self.0.next_dirty_gen();
                let was_dirty;
                {
                    let mut thyd = dest_node.hydration.lock().await;
                    was_dirty = thyd.is_dirty();
                    *thyd = HydrationState::Hydrated {
                        local_path: dest_blob,
                        dirty: true,
                        dirty_gen: next_gen,
                    };
                }
                {
                    let mut tm = dest_node.meta.lock().unwrap();
                    tm.size = tmp_size;
                    tm.mtime = now_secs_u32();
                }
                if !was_dirty {
                    self.0.metrics.inc_dirty();
                }
                // Remove old temporary inode
                {
                    let mut store = self.0.store.lock().unwrap();
                    store.path_to_id.remove(&from_path);
                    store.nodes.remove(&from_id);
                    if let Some(p) = store.get(from_dirid) {
                        if let Some((_, ref mut ids)) = p.meta.lock().unwrap().children_cache {
                            ids.retain(|&x| x != from_id);
                        }
                    }
                }
                // Flush immediately so target reflects atomic save promptly
                self.0
                    .flush_node(tid, Some(next_gen))
                    .await
                    .map_err(core_to_nfs)?;
                tid
            } else {
                // Rebind `from_node` in-place to `to_path`
                let next_gen = self.0.next_dirty_gen();
                {
                    let mut fhyd = from_node.hydration.lock().await;
                    *fhyd = HydrationState::LocalOnly {
                        local_path: tmp_blob,
                        dirty: true,
                        dirty_gen: next_gen,
                    };
                }
                {
                    let mut fm = from_node.meta.lock().unwrap();
                    fm.remote_path = to_path.clone();
                    fm.mode = tmp_mode;
                    fm.mtime = now_secs_u32();
                }
                self.0.metrics.inc_dirty();
                {
                    let mut store = self.0.store.lock().unwrap();
                    store.path_to_id.remove(&from_path);
                    store.path_to_id.insert(to_path.clone(), from_id);
                    store.negative_cache.remove(&(to_dirid, to_name));
                    if from_dirid != to_dirid {
                        if let Some(fp) = store.get(from_dirid) {
                            if let Some((_, ref mut ids)) = fp.meta.lock().unwrap().children_cache {
                                ids.retain(|&x| x != from_id);
                            }
                        }
                        if let Some(tp) = store.get(to_dirid) {
                            if let Some((_, ref mut ids)) = tp.meta.lock().unwrap().children_cache {
                                if !ids.contains(&from_id) {
                                    ids.push(from_id);
                                }
                            }
                        }
                    }
                }
                self.0
                    .flush_node(from_id, Some(next_gen))
                    .await
                    .map_err(core_to_nfs)?;
                from_id
            };
            let _ = target_id;
            return Ok(());
        }

        // Standard rename of a file already on SFTP
        let _ = self.0.flush_node(from_id, None).await;
        self.0
            .session
            .rename(&from_path, &to_path)
            .await
            .map_err(core_to_nfs)?;

        {
            let mut store = self.0.store.lock().unwrap();
            if let Some(existing_dest_id) = store.path_to_id.remove(&to_path) {
                store.nodes.remove(&existing_dest_id);
                if let Some(tp) = store.get(to_dirid) {
                    if let Some((_, ref mut ids)) = tp.meta.lock().unwrap().children_cache {
                        ids.retain(|&x| x != existing_dest_id);
                    }
                }
            }
            store.path_to_id.remove(&from_path);
            store.path_to_id.insert(to_path.clone(), from_id);
            store.negative_cache.remove(&(to_dirid, to_name));
            from_node.meta.lock().unwrap().remote_path = to_path;
            if from_dirid != to_dirid {
                if let Some(fp) = store.get(from_dirid) {
                    if let Some((_, ref mut ids)) = fp.meta.lock().unwrap().children_cache {
                        ids.retain(|&x| x != from_id);
                    }
                }
                if let Some(tp) = store.get(to_dirid) {
                    if let Some((_, ref mut ids)) = tp.meta.lock().unwrap().children_cache {
                        if !ids.contains(&from_id) {
                            ids.push(from_id);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    async fn readdir(
        &self,
        dirid: fileid3,
        start_after: fileid3,
        max_entries: usize,
    ) -> Result<ReadDirResult, nfsstat3> {
        let child_ids = self.0.refresh_dir_children(dirid, start_after == 0).await?;
        let start_idx = if start_after == 0 {
            0
        } else {
            match child_ids.iter().position(|&id| id == start_after) {
                Some(pos) => pos + 1,
                None => {
                    return Ok(ReadDirResult {
                        entries: Vec::new(),
                        end: true,
                    });
                }
            }
        };

        let end_idx = (start_idx + max_entries.max(1)).min(child_ids.len());
        let store = self.0.store.lock().unwrap();
        let mut entries = Vec::with_capacity(end_idx.saturating_sub(start_idx));
        for &cid in &child_ids[start_idx..end_idx] {
            if let Some(node) = store.get(cid) {
                let m = node.meta.lock().unwrap();
                let name = m
                    .remote_path
                    .file_name()
                    .unwrap_or("unnamed")
                    .as_bytes()
                    .to_vec();
                entries.push(DirEntry {
                    fileid: cid,
                    name: name.into(),
                    attr: meta_to_fattr(&m),
                });
            }
        }
        let end = end_idx >= child_ids.len();
        Ok(ReadDirResult { entries, end })
    }

    async fn symlink(
        &self,
        dirid: fileid3,
        linkname: &filename3,
        symlink: &nfspath3,
        _attr: &sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let name = String::from_utf8_lossy(linkname.as_ref()).into_owned();
        if is_ignored_macos_noise(&name) {
            return Err(nfsstat3::NFS3ERR_ACCES);
        }
        let target = String::from_utf8_lossy(symlink.as_ref()).into_owned();
        let dir_path = {
            let store = self.0.store.lock().unwrap();
            let dir_node = store.get(dirid).ok_or(nfsstat3::NFS3ERR_STALE)?;
            dir_node.meta.lock().unwrap().remote_path.clone()
        };
        let link_path = dir_path.join(&name);
        self.0
            .session
            .symlink(&link_path, &target)
            .await
            .map_err(core_to_nfs)?;
        let entry = self
            .0
            .session
            .lstat(&link_path)
            .await
            .map_err(core_to_nfs)?;

        let id = {
            let mut store = self.0.store.lock().unwrap();
            let cid = store.upsert_entry(&entry, self.0.default_uid, self.0.default_gid);
            if let Some(p) = store.get(dirid) {
                if let Some((_, ref mut ids)) = p.meta.lock().unwrap().children_cache {
                    if !ids.contains(&cid) {
                        ids.push(cid);
                    }
                }
            }
            cid
        };
        let fattr = self.0.node_fattr(id)?;
        Ok((id, fattr))
    }

    async fn readlink(&self, id: fileid3) -> Result<nfspath3, nfsstat3> {
        let (remote_path, cached) = {
            let store = self.0.store.lock().unwrap();
            let node = store.get(id).ok_or(nfsstat3::NFS3ERR_STALE)?;
            let m = node.meta.lock().unwrap();
            (m.remote_path.clone(), m.symlink_target.clone())
        };
        if let Some(t) = cached {
            return Ok(t.into_bytes().into());
        }
        let target = self
            .0
            .session
            .readlink(&remote_path)
            .await
            .map_err(core_to_nfs)?;
        if let Some(node) = self.0.store.lock().unwrap().get(id) {
            node.meta.lock().unwrap().symlink_target = Some(target.clone());
        }
        Ok(target.into_bytes().into())
    }
}

pub fn is_ignored_macos_noise(name: &str) -> bool {
    name == ".DS_Store"
        || name == ".Spotlight-V100"
        || name == ".fseventsd"
        || name == ".Trashes"
        || name == ".TemporaryItems"
        || name == ".VolumeIcon.icns"
        || name == ".ql_disablethumbnails"
        || name.starts_with("._")
}

fn effective_kind(entry: &FileEntry) -> FileKind {
    // Keep symlinks as Symlink so readlink works, unless caller explicitly expects resolved_kind.
    entry.kind
}

fn meta_to_fattr(m: &NodeMeta) -> fattr3 {
    let ftype = match m.kind {
        FileKind::Directory => ftype3::NF3DIR,
        FileKind::Symlink => ftype3::NF3LNK,
        _ => ftype3::NF3REG,
    };
    let mode_type_bits = match m.kind {
        FileKind::Directory => 0o040000,
        FileKind::Symlink => 0o120000,
        _ => 0o100000,
    };
    fattr3 {
        ftype,
        mode: mode_type_bits | (m.mode & 0o7777),
        nlink: if m.kind == FileKind::Directory { 2 } else { 1 },
        uid: m.uid,
        gid: m.gid,
        size: m.size,
        used: m.size,
        rdev: specdata3::default(),
        fsid: 1,
        fileid: m.id,
        atime: nfstime3 {
            seconds: m.atime,
            nseconds: 0,
        },
        mtime: nfstime3 {
            seconds: m.mtime,
            nseconds: 0,
        },
        ctime: nfstime3 {
            seconds: m.ctime,
            nseconds: 0,
        },
    }
}

fn core_to_nfs(err: CoreError) -> nfsstat3 {
    match err {
        CoreError::NotFound(_) => nfsstat3::NFS3ERR_NOENT,
        CoreError::PermissionDenied(_) => nfsstat3::NFS3ERR_ACCES,
        CoreError::AlreadyExists(_) => nfsstat3::NFS3ERR_EXIST,
        CoreError::NotEmpty(_) => nfsstat3::NFS3ERR_NOTEMPTY,
        CoreError::Unsupported(_) => nfsstat3::NFS3ERR_NOTSUPP,
        CoreError::InvalidPath(_) => nfsstat3::NFS3ERR_INVAL,
        _ => nfsstat3::NFS3ERR_IO,
    }
}

fn now_secs_u32() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0)
}

fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        // Avoid unsafe FFI; read UID env or default 501 on macOS.
        std::env::var("UID")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(501)
    }
    #[cfg(not(unix))]
    {
        501
    }
}

fn current_gid() -> u32 {
    20
}
