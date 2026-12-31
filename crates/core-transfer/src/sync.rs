use crate::manager::{TransferManager, compute_local_checksum};
use chrono::{DateTime, Utc};
use core_model::{
    ChecksumAlgo, ConflictPolicy, CoreError, CoreResult, FileKind, RemotePath, TransferOptions,
};
use core_proto::{ProtocolSession, RateLimiter};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncDirection {
    Upload,
    Download,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncCompareMode {
    /// Compare shared files by content and use timestamps to select direction.
    #[default]
    SizeAndMtime,
    /// Explicit CLI shortcut that treats equal lengths as equal.
    SizeOnly,
    /// Also hash new files and recheck their contents before transfer.
    Checksum,
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub direction: SyncDirection,
    pub compare: SyncCompareMode,
    pub delete_extra: bool,
    pub dry_run: bool,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            direction: SyncDirection::Upload,
            compare: SyncCompareMode::SizeAndMtime,
            delete_extra: false,
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SyncAction {
    Upload {
        local: PathBuf,
        remote: RemotePath,
    },
    Download {
        remote: RemotePath,
        local: PathBuf,
    },
    MkdirLocal(PathBuf),
    MkdirRemote(RemotePath),
    DeleteLocal(PathBuf),
    DeleteRemote(RemotePath),
    Skip(String),
    Conflict {
        local: PathBuf,
        remote: RemotePath,
        type_mismatch: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct SyncPlan {
    pub actions: Vec<SyncAction>,
    snapshots: HashMap<SyncAction, Snapshot>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub dirs_created: usize,
    pub deleted: usize,
    pub skipped: usize,
    pub conflicts: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeItem {
    pub kind: FileKind,
    pub size: u64,
    pub mtime: Option<DateTime<Utc>>,
    revision: Option<String>,
}

impl TreeItem {
    fn local(meta: std::fs::Metadata) -> Self {
        let kind = if meta.is_dir() {
            FileKind::Directory
        } else if meta.is_file() {
            FileKind::File
        } else {
            FileKind::Other
        };
        Self {
            kind,
            size: meta.len(),
            mtime: meta.modified().ok().map(Into::into),
            revision: None,
        }
    }

    fn remote(entry: core_model::FileEntry) -> Self {
        Self {
            kind: entry.kind,
            size: entry.metadata.size.unwrap_or(0),
            // S3 ListObjects exposes fractions, HTTP Last-Modified only seconds.
            // Preserve ETag identity separately so a same-second swap is detected.
            mtime: entry
                .metadata
                .mtime
                .and_then(|t| DateTime::from_timestamp(t.timestamp(), 0)),
            revision: entry.metadata.checksum,
        }
    }
}

#[derive(Debug, Clone)]
struct Snapshot {
    local: PathBuf,
    remote: RemotePath,
    left: Option<TreeItem>,
    right: Option<TreeItem>,
    local_sha: Option<String>,
    remote_sha: Option<String>,
}

impl SyncPlan {
    pub fn metadata(&self, action: &SyncAction) -> Option<(&TreeItem, &TreeItem)> {
        let s = self.snapshots.get(action)?;
        Some((s.left.as_ref()?, s.right.as_ref()?))
    }

    /// A type mismatch cannot be resolved by overwriting a file.
    pub fn resolve(&mut self, index: usize, direction: SyncDirection) -> bool {
        let Some(
            action @ SyncAction::Conflict {
                local,
                remote,
                type_mismatch: false,
            },
        ) = self.actions.get(index)
        else {
            return false;
        };
        let resolved = match direction {
            SyncDirection::Upload => SyncAction::Upload {
                local: local.clone(),
                remote: remote.clone(),
            },
            SyncDirection::Download => SyncAction::Download {
                local: local.clone(),
                remote: remote.clone(),
            },
            SyncDirection::Mirror => return false,
        };
        let Some(snapshot) = self.snapshots.remove(action) else {
            return false;
        };
        self.snapshots.insert(resolved.clone(), snapshot);
        self.actions[index] = resolved;
        true
    }

    async fn unchanged(
        &self,
        session: &dyn ProtocolSession,
        action: &SyncAction,
        report: &mut SyncReport,
    ) -> CoreResult<bool> {
        let snapshot = self
            .snapshots
            .get(action)
            .ok_or_else(|| CoreError::InvalidPath("missing sync snapshot".into()))?;
        // Do not process descendants of a directory whose identity changed.
        if report
            .conflicts
            .iter()
            .any(|path| snapshot.local.starts_with(path))
        {
            return Ok(false);
        }
        let left = match std::fs::symlink_metadata(&snapshot.local) {
            Ok(meta) => Some(TreeItem::local(meta)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let right = match session.lstat(&snapshot.remote).await {
            Ok(entry) => Some(TreeItem::remote(entry)),
            Err(CoreError::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        // Parent directory timestamps change when children are processed.
        let matches = |a: &Option<TreeItem>, b: &Option<TreeItem>| {
            a == b
                || matches!((a,b), (Some(x),Some(y)) if x.kind==FileKind::Directory && y.kind==FileKind::Directory)
        };
        let mut same = matches(&left, &snapshot.left) && matches(&right, &snapshot.right);
        if same && let Some(expected) = &snapshot.local_sha {
            same = local_sha(&snapshot.local).await? == *expected;
        }
        if same && let (Some(expected), Some(item)) = (&snapshot.remote_sha, &snapshot.right) {
            same = remote_sha(session, &snapshot.remote, item.size).await? == *expected;
        }
        if !same {
            report.conflicts.push(snapshot.local.clone());
        }
        Ok(same)
    }
}

async fn local_sha(path: &Path) -> CoreResult<String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || compute_local_checksum(&path, ChecksumAlgo::Sha256))
        .await
        .map_err(|err| CoreError::Other(err.to_string()))?
}

async fn remote_sha(
    session: &dyn ProtocolSession,
    path: &RemotePath,
    size: u64,
) -> CoreResult<String> {
    match session.checksum(path, ChecksumAlgo::Sha256).await {
        Ok(sha) => Ok(sha),
        // A restricted SFTP account may only support reading raw bytes.
        Err(CoreError::Unsupported(_) | CoreError::Protocol(_)) => {
            use sha2::{Digest, Sha256};
            let mut digest = Sha256::new();
            let mut offset = 0;
            while offset < size {
                let len = (size - offset).min(1024 * 1024) as usize;
                let bytes = session.read_range(path, offset, len).await?;
                if bytes.is_empty() || bytes.len() > len {
                    return Err(CoreError::Protocol(format!(
                        "unexpected range while comparing {path}"
                    )));
                }
                offset += bytes.len() as u64;
                digest.update(bytes);
            }
            Ok(hex::encode(digest.finalize()))
        }
        Err(e) => Err(e),
    }
}

pub async fn plan_sync(
    session: &dyn ProtocolSession,
    local_root: &Path,
    remote_root: &RemotePath,
    options: &SyncOptions,
) -> CoreResult<SyncPlan> {
    // A missing destination may be created. A missing source must never look empty.
    match options.direction {
        SyncDirection::Upload if !local_root.is_dir() => {
            return Err(CoreError::InvalidPath(format!(
                "missing source directory: {}",
                local_root.display()
            )));
        }
        SyncDirection::Download if !session.stat(remote_root).await?.is_dir_or_link_to_dir() => {
            return Err(CoreError::InvalidPath(format!(
                "not a source directory: {remote_root}"
            )));
        }
        _ => {}
    }
    let local_tree = scan_local_tree(local_root, options.direction == SyncDirection::Upload)?;
    let remote_tree = scan_remote_tree(
        session,
        remote_root,
        options.direction == SyncDirection::Download,
    )
    .await?;

    let mut plan = SyncPlan::default();
    let mut blocked = BTreeSet::<PathBuf>::new();
    let keys: BTreeSet<_> = local_tree.keys().chain(remote_tree.keys()).collect();
    for rel in keys {
        let local = local_root.join(rel);
        if local.ancestors().any(|p| blocked.contains(p)) {
            continue;
        }
        let remote = remote_root.join(rel);
        let left = local_tree.get(rel);
        let right = remote_tree.get(rel);
        let mut snapshot = Snapshot {
            local: local.clone(),
            remote: remote.clone(),
            left: left.cloned(),
            right: right.cloned(),
            local_sha: None,
            remote_sha: None,
        };
        let direction = options.direction;
        let action = match (left, right) {
            (Some(l), Some(r))
                if l.kind != r.kind || !matches!(l.kind, FileKind::Directory | FileKind::File) =>
            {
                blocked.insert(local.clone());
                SyncAction::Conflict {
                    local,
                    remote,
                    type_mismatch: true,
                }
            }
            (Some(l), Some(_)) if l.kind == FileKind::Directory => SyncAction::Skip(rel.clone()),
            (Some(l), Some(r)) => {
                // Ambiguous times cannot prove equality or decide a safe winner.
                let ambiguous = match (l.mtime, r.mtime) {
                    (Some(a), Some(b)) => a.timestamp().abs_diff(b.timestamp()) <= 2,
                    _ => true,
                };
                if options.compare == SyncCompareMode::SizeOnly && l.size == r.size {
                    SyncAction::Skip(rel.clone())
                } else {
                    let lhash = local_sha(&local).await?;
                    let rhash = remote_sha(session, &remote, r.size).await?;
                    let equal = l.size == r.size && lhash == rhash;
                    snapshot.local_sha = Some(lhash);
                    snapshot.remote_sha = Some(rhash);
                    // Some backends cannot preserve mtimes. Never re-upload
                    // byte-identical content just because timestamps differ.
                    if equal {
                        SyncAction::Skip(rel.clone())
                    } else if direction == SyncDirection::Mirror && ambiguous {
                        SyncAction::Conflict {
                            local,
                            remote,
                            type_mismatch: false,
                        }
                    } else if direction == SyncDirection::Upload
                        || (direction == SyncDirection::Mirror && l.mtime > r.mtime)
                    {
                        SyncAction::Upload { local, remote }
                    } else {
                        SyncAction::Download { local, remote }
                    }
                }
            }
            (Some(l), None) if matches!(l.kind, FileKind::File | FileKind::Directory) => {
                if direction == SyncDirection::Download {
                    if !options.delete_extra {
                        continue;
                    }
                    if l.kind == FileKind::File {
                        snapshot.local_sha = Some(local_sha(&local).await?);
                    }
                    SyncAction::DeleteLocal(local)
                } else if l.kind == FileKind::Directory {
                    SyncAction::MkdirRemote(remote)
                } else {
                    if options.compare == SyncCompareMode::Checksum {
                        snapshot.local_sha = Some(local_sha(&local).await?);
                    }
                    SyncAction::Upload { local, remote }
                }
            }
            (None, Some(r)) if matches!(r.kind, FileKind::File | FileKind::Directory) => {
                if direction == SyncDirection::Upload {
                    if !options.delete_extra {
                        continue;
                    }
                    if r.kind == FileKind::File {
                        snapshot.remote_sha = Some(remote_sha(session, &remote, r.size).await?);
                    }
                    SyncAction::DeleteRemote(remote)
                } else if r.kind == FileKind::Directory {
                    SyncAction::MkdirLocal(local)
                } else {
                    if options.compare == SyncCompareMode::Checksum {
                        snapshot.remote_sha = Some(remote_sha(session, &remote, r.size).await?);
                    }
                    SyncAction::Download { local, remote }
                }
            }
            _ => continue,
        };
        if !matches!(action, SyncAction::Skip(_)) {
            plan.snapshots.insert(action.clone(), snapshot);
        }
        plan.actions.push(action);
    }
    Ok(plan)
}

pub async fn execute_sync(
    session: &dyn ProtocolSession,
    manager: &TransferManager,
    plan: &SyncPlan,
    options: &SyncOptions,
    limiter: Option<Arc<dyn RateLimiter>>,
    cancel: CancellationToken,
) -> CoreResult<SyncReport> {
    let mut report = SyncReport::default();
    if options.dry_run {
        for a in &plan.actions {
            match a {
                SyncAction::Skip(_) => report.skipped += 1,
                SyncAction::Conflict { local, .. } => report.conflicts.push(local.clone()),
                SyncAction::Upload { .. } => report.uploaded += 1,
                SyncAction::Download { .. } => report.downloaded += 1,
                SyncAction::MkdirLocal(_) | SyncAction::MkdirRemote(_) => report.dirs_created += 1,
                SyncAction::DeleteLocal(_) | SyncAction::DeleteRemote(_) => report.deleted += 1,
            }
        }
        return Ok(report);
    }

    let xfer_opts = TransferOptions {
        conflict_policy: ConflictPolicy::Overwrite,
        preserve_permissions: true,
        preserve_timestamps: true,
        verify_checksum: None,
        recursive: false,
    };

    // First create directories, then transfer files, then delete extras in reverse order.
    for a in &plan.actions {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match a {
            SyncAction::MkdirLocal(p) => {
                if !plan.unchanged(session, a, &mut report).await? {
                    continue;
                }
                tokio::fs::create_dir_all(p).await?;
                report.dirs_created += 1;
            }
            SyncAction::MkdirRemote(p) => {
                if !plan.unchanged(session, a, &mut report).await? {
                    continue;
                }
                session.mkdir_all(p, None).await?;
                report.dirs_created += 1;
            }
            _ => {}
        }
    }

    for a in &plan.actions {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match a {
            SyncAction::Upload { local, remote } => {
                if !plan.unchanged(session, a, &mut report).await? {
                    continue;
                }
                manager
                    .upload_file(
                        session,
                        local,
                        remote,
                        &xfer_opts,
                        limiter.clone(),
                        cancel.clone(),
                    )
                    .await?;
                report.uploaded += 1;
            }
            SyncAction::Download { remote, local } => {
                if !plan.unchanged(session, a, &mut report).await? {
                    continue;
                }
                manager
                    .download_file(
                        session,
                        remote,
                        local,
                        &xfer_opts,
                        limiter.clone(),
                        cancel.clone(),
                    )
                    .await?;
                report.downloaded += 1;
            }
            SyncAction::Skip(_) => report.skipped += 1,
            SyncAction::Conflict { local, .. } => report.conflicts.push(local.clone()),
            _ => {}
        }
    }

    for a in plan.actions.iter().rev() {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match a {
            SyncAction::DeleteLocal(p) => {
                if !plan.unchanged(session, a, &mut report).await? {
                    continue;
                }
                if p.exists() {
                    if p.is_dir() {
                        std::fs::remove_dir(p)?;
                    } else {
                        std::fs::remove_file(p)?;
                    }
                    report.deleted += 1;
                }
            }
            SyncAction::DeleteRemote(p) => {
                if !plan.unchanged(session, a, &mut report).await? {
                    continue;
                }
                if session.exists(p).await? {
                    // Children have already been processed. Never delete new, unplanned entries.
                    if session.lstat(p).await?.kind == FileKind::Directory {
                        session.remove_dir(p).await?;
                    } else {
                        session.remove_file(p).await?;
                    }
                    report.deleted += 1;
                }
            }
            _ => {}
        }
    }

    Ok(report)
}

fn scan_local_tree(root: &Path, required: bool) -> CoreResult<BTreeMap<String, TreeItem>> {
    let mut map = BTreeMap::new();
    if !required && !root.try_exists()? {
        return Ok(map);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let p = entry.path();
            let rel = p
                .strip_prefix(root)
                .map_err(|e| CoreError::Other(e.to_string()))?
                .to_str()
                .ok_or_else(|| CoreError::InvalidPath(format!("non-UTF-8 path: {}", p.display())))?
                .to_owned();
            // The map is shared with remote POSIX paths. Windows separators
            // must not create a second entry for each nested item.
            #[cfg(windows)]
            let rel = rel.replace('\\', "/");
            let item = TreeItem::local(entry.metadata()?);
            if item.kind == FileKind::Directory {
                stack.push(p);
            }
            map.insert(rel, item);
        }
    }
    Ok(map)
}

async fn scan_remote_tree(
    session: &dyn ProtocolSession,
    root: &RemotePath,
    required: bool,
) -> CoreResult<BTreeMap<String, TreeItem>> {
    let mut map = BTreeMap::new();
    if !required && !session.exists(root).await? {
        return Ok(map);
    }
    // Build relative keys from validated direct children. SFTP joins "." without
    // a prefix, while S3 always lists absolute paths even for relative roots.
    let mut stack = vec![(root.clone(), String::new())];
    while let Some((dir, parent)) = stack.pop() {
        let mut rx = session.list_stream(&dir, 128).await?;
        while let Some(batch) = rx.recv().await {
            for entry in batch? {
                let name = &entry.name;
                let expected = dir.join(name);
                if !crate::valid_local_name(name)
                    || (entry.path != expected
                        && (dir.is_absolute()
                            || entry.path != RemotePath::root().join(expected.as_str())))
                {
                    return Err(CoreError::InvalidPath(format!(
                        "unexpected child {} in {dir}, sync aborted",
                        entry.path
                    )));
                }
                let rel = format!("{parent}{name}");
                if map.contains_key(&rel) {
                    return Err(CoreError::InvalidPath(format!(
                        "conflicting remote entries: {rel}"
                    )));
                }

                if entry.kind == FileKind::Directory {
                    stack.push((entry.path.clone(), format!("{rel}/")));
                }
                map.insert(rel, TreeItem::remote(entry));
            }
        }
    }
    Ok(map)
}

#[test]
fn nested_local_paths_match_posix_sync_keys() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("subdir");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("测试.txt"), b"data").unwrap();
    let tree = scan_local_tree(dir.path(), true).unwrap();
    assert_eq!(tree["subdir/测试.txt"].size, 4);
}
