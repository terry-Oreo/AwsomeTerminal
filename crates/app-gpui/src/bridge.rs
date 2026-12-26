use crate::i18n::tr;
use async_trait::async_trait;
use core_model::{
    ArchiveFormat, Capabilities, ChecksumAlgo, CoreError, CoreResult, FileEntry, ProtocolKind,
    QuotaInfo, RemotePath, S3SignatureVersion, SftpProfile, TransferOptions,
};
use core_pool::SftpPool;
use core_proto::{
    ChmodOptions, ConflictContext, ConflictResolution, HostKeyDecision, HostKeyPrompt,
    InteractionHandler, KeyboardInteractivePrompt, ProtocolSession,
};
use core_store::{
    AppStore, CredentialStore, default_db_path, import_duck_plist, s3_account_key, sftp_account_key,
};
use core_transfer::{
    EditorSyncEvent, ExternalEditorSession, TransferManager, run_editor_watch_loop,
};
use core_vfs::{
    LazyFolderMount, LocalEditor, VfsActivityLog, VfsMetricsSnapshot, detect_local_editors,
    mount_remote_folder, open_path_in_editor,
};
use proto_s3::{ResolvedS3Config, S3Credentials, connect_s3};
use proto_sftp::{AuthCredentials, connect_sftp};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub enum GuiInteractionRequest {
    VerifyHostKey {
        prompt: HostKeyPrompt,
        reply: oneshot::Sender<HostKeyDecision>,
    },
    Password {
        protocol: ProtocolKind,
        username: String,
        host: String,
        reply: oneshot::Sender<Option<String>>,
    },
    Passphrase {
        key_path: String,
        reply: oneshot::Sender<Option<String>>,
    },
    KeyboardInteractive {
        name: String,
        instructions: String,
        prompts: Vec<KeyboardInteractivePrompt>,
        reply: oneshot::Sender<Option<Vec<String>>>,
    },
    Conflict {
        ctx: ConflictContext,
        upload: bool,
        reply: oneshot::Sender<(ConflictResolution, bool)>,
    },
    Restart {
        local: PathBuf,
        remote: RemotePath,
        upload: bool,
        reply: oneshot::Sender<bool>,
    },
}

pub struct GuiInteractionHandler {
    protocol: ProtocolKind,
    conflict_lock: tokio::sync::Mutex<()>,
    tx: mpsc::UnboundedSender<GuiInteractionRequest>,
}

#[async_trait]
impl InteractionHandler for GuiInteractionHandler {
    async fn verify_host_key(&self, prompt: HostKeyPrompt) -> CoreResult<HostKeyDecision> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(GuiInteractionRequest::VerifyHostKey { prompt, reply })
            .map_err(|_| CoreError::Cancelled)?;
        rx.await.map_err(|_| CoreError::Cancelled)
    }

    async fn prompt_password(&self, username: &str, host: &str) -> CoreResult<String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(GuiInteractionRequest::Password {
                protocol: self.protocol,
                username: username.to_string(),
                host: host.to_string(),
                reply,
            })
            .map_err(|_| CoreError::Cancelled)?;
        rx.await
            .map_err(|_| CoreError::Cancelled)?
            .ok_or(CoreError::Cancelled)
    }

    async fn prompt_passphrase(&self, key_path: &str) -> CoreResult<String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(GuiInteractionRequest::Passphrase {
                key_path: key_path.to_string(),
                reply,
            })
            .map_err(|_| CoreError::Cancelled)?;
        rx.await
            .map_err(|_| CoreError::Cancelled)?
            .ok_or_else(|| CoreError::AuthFailed("cancelled by user".into()))
    }

    async fn prompt_keyboard_interactive(
        &self,
        name: &str,
        instructions: &str,
        prompts: Vec<KeyboardInteractivePrompt>,
    ) -> CoreResult<Vec<String>> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(GuiInteractionRequest::KeyboardInteractive {
                name: name.to_string(),
                instructions: instructions.to_string(),
                prompts,
                reply,
            })
            .map_err(|_| CoreError::Cancelled)?;
        rx.await
            .map_err(|_| CoreError::Cancelled)?
            .ok_or_else(|| CoreError::AuthFailed("cancelled by user".into()))
    }

    async fn resolve_conflict(&self, ctx: ConflictContext) -> CoreResult<ConflictResolution> {
        let _guard = self.conflict_lock.lock().await;
        let (upload, previous) = crate::conflicts::current().ok_or(CoreError::Cancelled)?;
        if let Some(choice) = previous {
            return Ok(choice);
        }
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(GuiInteractionRequest::Conflict { ctx, upload, reply })
            .map_err(|_| CoreError::Cancelled)?;
        let (choice, all) = rx.await.map_err(|_| CoreError::Cancelled)?;
        if all || choice == ConflictResolution::Cancel {
            crate::conflicts::remember(choice);
        }
        Ok(choice)
    }

    // Never inherit a batch decision when resume would become replacement.
    async fn confirm_restart(
        &self,
        local: &std::path::Path,
        remote: &RemotePath,
    ) -> CoreResult<bool> {
        let _guard = self.conflict_lock.lock().await;
        let (upload, previous) = crate::conflicts::current().ok_or(CoreError::Cancelled)?;
        if previous == Some(ConflictResolution::Cancel) {
            return Ok(false);
        }
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(GuiInteractionRequest::Restart {
                local: local.to_owned(),
                remote: remote.clone(),
                upload,
                reply,
            })
            .map_err(|_| CoreError::Cancelled)?;
        let allow = rx.await.map_err(|_| CoreError::Cancelled)?;
        if !allow {
            crate::conflicts::remember(ConflictResolution::Cancel);
        }
        Ok(allow)
    }
}

#[derive(Debug, Clone)]
pub struct SshConfigHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct MountedFolderInfo {
    pub id: Uuid,
    pub label: String,
    pub remote_root: RemotePath,
    pub mount_point: PathBuf,
    pub port: u16,
    pub metrics: VfsMetricsSnapshot,
    pub recent_events: Vec<VfsActivityLog>,
}

#[derive(Debug, Clone)]
pub struct EditorWatchInfo {
    pub id: Uuid,
    pub remote_path: RemotePath,
    pub status: String,
}

// Track final and partial paths across tabs, including enclosing directory jobs.
#[derive(Default)]
struct Downloads(Mutex<HashSet<PathBuf>>);

struct Reservation<'a> {
    downloads: &'a Downloads,
    keys: [PathBuf; 2],
}

impl Downloads {
    fn reserve(&self, dest: &std::path::Path) -> CoreResult<Reservation<'_>> {
        let name = dest.display();
        let parent = dest
            .parent()
            .ok_or_else(|| CoreError::InvalidPath(name.to_string()))?;
        let file = dest
            .file_name()
            .ok_or_else(|| CoreError::InvalidPath(name.to_string()))?;
        let key = PathBuf::from(
            parent
                .canonicalize()?
                .join(file)
                .to_string_lossy()
                .to_lowercase(),
        );
        let keys = [core_transfer::part_file_path(&key), key];
        let mut held = self.0.lock().unwrap();
        if keys
            .iter()
            .any(|k| held.iter().any(|v| v.starts_with(k) || k.starts_with(v)))
        {
            return Err(CoreError::Other(tf!(
                "另一个任务正在下载同名文件或目录 {name}",
                "A download is already using the name {name}"
            )));
        }
        held.extend(keys.iter().cloned());
        Ok(Reservation {
            downloads: self,
            keys,
        })
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut held = self.downloads.0.lock().unwrap();
        for key in &self.keys {
            held.remove(key);
        }
    }
}

// Folder pickers return existing directories. A new transfer target may lack its last component.
fn check_separate_paths(local: &std::path::Path, mounted: &std::path::Path) -> CoreResult<()> {
    fn resolve(path: &std::path::Path) -> CoreResult<PathBuf> {
        let path = match path.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    return Err(e.into());
                };
                parent.canonicalize()?.join(name)
            }
            Err(e) => return Err(e.into()),
        };
        Ok(PathBuf::from(path.to_string_lossy().to_lowercase()))
    }
    let a = resolve(local)?;
    let b = resolve(mounted)?;
    if a.starts_with(&b) || b.starts_with(&a) {
        return Err(CoreError::Other(tf!(
            "本地路径与挂载卷路径重叠，请选择其他位置",
            "Local and mounted paths overlap. Choose another location."
        )));
    }
    Ok(())
}

enum ExternalTarget {
    Remote(String),
    Mounted {
        root: PathBuf,
        device: u64,
        inode: u64,
    },
}

impl ExternalTarget {
    fn mounted(path: PathBuf) -> CoreResult<Self> {
        let root = path.canonicalize()?;
        let meta = root.metadata()?;
        Ok(Self::Mounted {
            root,
            device: meta.dev(),
            inode: meta.ino(),
        })
    }

    fn mounted_path(&self) -> CoreResult<Option<&PathBuf>> {
        let Self::Mounted {
            root,
            device,
            inode,
        } = self
        else {
            return Ok(None);
        };
        let meta = root.metadata()?;
        if (meta.dev(), meta.ino()) != (*device, *inode) {
            return Err(CoreError::Disconnected(tf!(
                "挂载目录已改变，请重新选择。",
                "Mounted folder changed. Select it again."
            )));
        }
        Ok(Some(root))
    }

    fn label(&self) -> String {
        match self {
            Self::Remote(name) => format!("rclone://{name}"),
            Self::Mounted { root, .. } => root.display().to_string(),
        }
    }
}

#[derive(Clone, Default)]
pub(crate) enum OpenLocation {
    #[default]
    Default,
    MissingCwd,
    Reveal(String),
}

fn reveal_location(path: RemotePath, directory: bool) -> CoreResult<(RemotePath, Option<String>)> {
    if directory {
        return Ok((path, None));
    }
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::InvalidPath(path.to_string()))?;
    Ok((parent, path.file_name().map(str::to_owned)))
}

pub struct BackendBridge {
    pub rt: Arc<tokio::runtime::Runtime>,
    pub store: Arc<AppStore>,
    pub _pool: Arc<SftpPool>,
    pub manager: Arc<TransferManager>,
    pub interaction: Arc<dyn InteractionHandler>,
    pub interaction_rx: Mutex<Option<mpsc::UnboundedReceiver<GuiInteractionRequest>>>,
    pub editors: Vec<LocalEditor>,
    downloads: Arc<Downloads>,
    connections: Arc<Mutex<HashMap<Uuid, Vec<std::sync::Weak<BackendBridge>>>>>,
    external: std::sync::OnceLock<ExternalTarget>,
    pub s3: std::sync::OnceLock<Arc<proto_s3::S3SessionHandle>>,
    active_session: Mutex<Option<(Option<SftpProfile>, Arc<dyn ProtocolSession>)>>,
    mounts: Arc<Mutex<HashMap<Uuid, LazyFolderMount>>>,
    editor_watches: Arc<Mutex<HashMap<Uuid, (EditorWatchInfo, CancellationToken)>>>,
}

impl BackendBridge {
    pub fn new() -> CoreResult<Arc<Self>> {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(4)
                .build()
                .map_err(|e| CoreError::Other(format!("tokio runtime: {e}")))?,
        );
        let db_path = default_db_path();
        let store = Arc::new(AppStore::open(&db_path)?);
        let (tx, rx) = mpsc::unbounded_channel();
        let interaction: Arc<dyn InteractionHandler> = Arc::new(GuiInteractionHandler {
            protocol: ProtocolKind::Sftp,
            tx,
            conflict_lock: Default::default(),
        });
        let pool = Arc::new(SftpPool::default());
        let manager = Arc::new(TransferManager::new(
            4,
            Some(Arc::clone(&store)),
            Arc::clone(&interaction),
        ));
        if let Err(error) = manager.restore_interrupted(
            &tf!("原连接不可用", "Connection unavailable"),
            &tf!(
                "传输中断，重试前请核对连接和路径。",
                "Interrupted. Check the connection and paths before retrying."
            ),
        ) {
            tracing::warn!("Could not load the transfer journal: {error}");
        }
        if let Ok(data) = std::fs::read(default_db_path().with_file_name("transfers.json"))
            && let Ok((concurrency, upload_bps, download_bps, verify)) =
                serde_json::from_slice(&data)
        {
            let _ = manager.configure(core_transfer::manager::TransferLimits {
                concurrency,
                upload_bps,
                download_bps,
                verify,
            });
        }
        let editors = detect_local_editors();

        Ok(Arc::new(Self {
            rt,
            store,
            _pool: pool,
            manager,
            interaction,
            interaction_rx: Mutex::new(Some(rx)),
            editors,
            downloads: Arc::default(),
            connections: Arc::default(),
            external: Default::default(),
            s3: Default::default(),
            active_session: Mutex::new(None),
            mounts: Arc::default(),
            editor_watches: Arc::new(Mutex::new(HashMap::new())),
        }))
    }

    /// Never retarget a session referenced by an in-flight file operation.
    pub fn new_connection(&self, label: &str, profile: Option<&SftpProfile>) -> Arc<Self> {
        let protocol = profile.map(|p| p.protocol).unwrap_or_default();
        let (tx, rx) = mpsc::unbounded_channel();
        let interaction: Arc<dyn InteractionHandler> = Arc::new(GuiInteractionHandler {
            protocol,
            tx,
            conflict_lock: Default::default(),
        });
        Arc::new(Self {
            rt: self.rt.clone(),
            store: self.store.clone(),
            _pool: self._pool.clone(),
            manager: Arc::new(
                self.manager
                    .for_connection(label, interaction.clone())
                    .with_bookmark(profile.map(|p| p.id)),
            ),
            interaction,
            interaction_rx: Mutex::new(Some(rx)),
            editors: self.editors.clone(),
            downloads: self.downloads.clone(),
            connections: self.connections.clone(),
            external: Default::default(),
            s3: Default::default(),
            active_session: Mutex::new(None),
            mounts: self.mounts.clone(),
            editor_watches: self.editor_watches.clone(),
        })
    }

    pub fn take_interaction_rx(&self) -> Option<mpsc::UnboundedReceiver<GuiInteractionRequest>> {
        self.interaction_rx.lock().unwrap().take()
    }

    pub fn list_bookmarks(&self) -> Vec<SftpProfile> {
        self.store.list_bookmarks().unwrap_or_default()
    }

    pub fn delete_bookmark(&self, id: Uuid) -> CoreResult<bool> {
        crate::passwords::delete(&self.store, &crate::passwords::keychain(), id)
    }

    pub fn import_duck_file(&self, path: &std::path::Path) -> CoreResult<SftpProfile> {
        let xml = std::fs::read_to_string(path)?;
        let p = import_duck_plist(&xml)?;
        self.store.upsert_bookmark(&p)?;
        Ok(p)
    }

    pub fn discover_ssh_config_hosts(&self) -> Vec<SshConfigHost> {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        let cfg_path = home.join(".ssh").join("config");
        let Ok(content) = std::fs::read_to_string(&cfg_path) else {
            return Vec::new();
        };

        let mut hosts = Vec::new();
        let mut current: Option<SshConfigHost> = None;
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else {
                continue;
            };
            let rest: Vec<&str> = parts.collect();
            if key.eq_ignore_ascii_case("Host") {
                if let Some(prev) = current.take() {
                    hosts.push(prev);
                }
                if let Some(alias) = rest.first()
                    && !alias.contains('*')
                    && !alias.contains('?')
                    && !alias.starts_with('!')
                {
                    current = Some(SshConfigHost {
                        alias: (*alias).to_string(),
                        hostname: None,
                        user: None,
                        port: None,
                    });
                }
            } else if let Some(ref mut cur) = current {
                if key.eq_ignore_ascii_case("HostName") {
                    cur.hostname = rest.first().map(|s| (*s).to_string());
                } else if key.eq_ignore_ascii_case("User") {
                    cur.user = rest.first().map(|s| (*s).to_string());
                } else if key.eq_ignore_ascii_case("Port") {
                    cur.port = rest.first().and_then(|s| s.parse().ok());
                }
            }
        }
        if let Some(last) = current {
            hosts.push(last);
        }
        hosts
    }

    pub fn active_profile(&self) -> Option<SftpProfile> {
        self.active_session
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(p, _)| p.clone())
    }

    pub fn current_session(&self) -> Option<Arc<dyn ProtocolSession>> {
        self.active_session
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, s)| Arc::clone(s))
    }

    pub fn current_capabilities(&self) -> Capabilities {
        self.current_session()
            .map(|s| s.capabilities())
            .unwrap_or_else(Capabilities::empty)
    }

    pub fn save_s3_secret(&self, profile: &SftpProfile, secret: &str) -> CoreResult<()> {
        if secret.trim().is_empty() {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        let cred_store = core_store::MacOsKeychainStore::default();
        #[cfg(not(target_os = "macos"))]
        let cred_store = core_store::MemoryCredentialStore::default();

        let key = s3_account_key(
            &profile.host,
            profile.effective_port(),
            profile.username.as_deref().unwrap_or(""),
        );
        cred_store.set_password(&key, secret.trim())
    }

    pub fn check_mounted_paths(
        &self,
        local: &std::path::Path,
        remote: &RemotePath,
    ) -> CoreResult<()> {
        if let Some(target) = self.external.get()
            && let Some(root) = target.mounted_path()?
        {
            check_separate_paths(local, &root.join(remote.as_str().trim_start_matches('/')))?;
        }
        Ok(())
    }

    pub fn external_label(&self) -> Option<String> {
        self.external.get().map(ExternalTarget::label)
    }

    pub fn external_reconnect(&self) -> CoreResult<Option<(String, Option<PathBuf>)>> {
        Ok(match self.external.get() {
            Some(ExternalTarget::Remote(name)) => Some((name.clone(), None)),
            Some(target) => Some((String::new(), target.mounted_path()?.cloned())),
            None => None,
        })
    }

    pub async fn connect_external(
        &self,
        name: String,
        mounted: Option<PathBuf>,
        root: &RemotePath,
    ) -> CoreResult<Vec<FileEntry>> {
        let target = match mounted {
            Some(path) => ExternalTarget::mounted(path)?,
            None => ExternalTarget::Remote(name),
        };
        let session = match &target {
            ExternalTarget::Mounted { root, .. } => proto_sftp::rclone::mounted(root).await?,
            ExternalTarget::Remote(name) => proto_sftp::rclone::connect(name).await?,
        };
        let entries = session.list(root).await?;
        self.external
            .set(target)
            .map_err(|_| CoreError::Other("Already connected".into()))?;
        *self.active_session.lock().unwrap() = Some((None, Arc::new(session)));
        Ok(entries)
    }

    pub async fn connect_async(
        self: &Arc<Self>,
        profile: SftpProfile,
        s3_creds_override: Option<S3Credentials>,
        location: OpenLocation,
    ) -> CoreResult<(RemotePath, Vec<FileEntry>, Option<String>)> {
        let sess: Arc<dyn ProtocolSession> = if profile.is_s3() {
            let mut creds = resolve_s3_keychain_creds(&profile, s3_creds_override);
            if ResolvedS3Config::from_profile(&profile, &creds).is_err()
                && profile.s3_options().signature_version != S3SignatureVersion::Anonymous
                && creds.secret_access_key.is_none()
            {
                if let Some(ak) = profile.username.as_deref().filter(|s| !s.is_empty()) {
                    let sk = self.interaction.prompt_password(ak, &profile.host).await?;
                    creds.secret_access_key = Some(sk);
                }
            }
            let session = Arc::new(connect_s3(&profile, &creds).await?);
            let _ = self.s3.set(session.clone());
            session
        } else if profile.protocol.is_ftp() {
            proto_sftp::rclone::ftp::validate(&profile)?;
            let user = profile.username.as_deref().unwrap_or_default();
            let server = format!("{}:{}", profile.host, profile.effective_port());
            let password = self.interaction.prompt_password(user, &server).await?;
            Arc::new(proto_sftp::rclone::ftp::connect(&profile, &password).await?)
        } else {
            let creds = resolve_keychain_creds(&profile);
            Arc::new(connect_sftp(&profile, &creds, Arc::clone(&self.interaction)).await?)
        };

        // Resolve a terminal link only after authentication, on the session
        // that will list it. Preserve a symlink's own name for file selection.
        let (initial_dir, reveal) = if let OpenLocation::Reveal(raw) = location {
            let path = if let Some(relative) = raw.strip_prefix("~/") {
                sess.home_dir().await?.join(relative)
            } else {
                let path = RemotePath::new(&raw);
                if !path.is_absolute() {
                    return Err(CoreError::InvalidPath(raw));
                }
                path
            };
            let metadata = sess.stat(&path).await?;
            let (dir, file) = reveal_location(path, metadata.is_dir_or_link_to_dir())?;
            (sess.canonicalize(&dir).await?, file)
        } else {
            let dir = match &profile.default_path {
                Some(p) if !p.is_empty() => sess.canonicalize(&RemotePath::new(p)).await?,
                _ => sess.home_dir().await?,
            };
            (dir, None)
        };
        let entries = sess.list(&initial_dir).await?;
        let _ = self.store.record_profile_history(&profile, &initial_dir);
        let id = profile.id;
        *self.active_session.lock().unwrap() = Some((Some(profile), sess));
        let mut connections = self.connections.lock().unwrap();
        connections.retain(|_, entries| {
            entries.retain(|weak| weak.strong_count() > 0);
            !entries.is_empty()
        });
        connections
            .entry(id)
            .or_default()
            .push(Arc::downgrade(self));
        Ok((initial_dir, entries, reveal))
    }

    pub fn retry_connection(&self, id: Uuid) -> Option<Arc<Self>> {
        self.connections
            .lock()
            .unwrap()
            .get(&id)?
            .iter()
            .rev()
            .filter_map(std::sync::Weak::upgrade)
            .find(|bridge| bridge.current_session().is_some_and(|s| s.is_alive()))
    }

    pub async fn retry_file(
        &self,
        record: core_model::TransferRecord,
        confirmed: Uuid,
    ) -> CoreResult<()> {
        let (profile, session) = self
            .active_session
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        if profile.map(|p| p.id) != Some(confirmed) || !record.local_path.is_absolute() {
            return Err(CoreError::InvalidPath(
                record.local_path.display().to_string(),
            ));
        }
        self.check_mounted_paths(&record.local_path, &record.remote_path)?;
        let direction = record.direction;
        let _reservation = direction
            .is_download()
            .then(|| self.downloads.reserve(&record.local_path))
            .transpose()?;
        let job = self.manager.retry_confirmed(record, confirmed)?;
        // The target may have changed while disconnected. Retry alone does not
        // authorize overwriting or resuming against a different object.
        let opts = TransferOptions {
            conflict_policy: core_model::ConflictPolicy::Ask,
            ..Default::default()
        };
        crate::conflicts::batch(
            !direction.is_download(),
            job.run(session.as_ref(), &opts, None),
        )
        .await?;
        Ok(())
    }

    pub async fn list_dir(&self, path: &RemotePath) -> CoreResult<Vec<FileEntry>> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.list(path).await
    }

    pub async fn mkdir(&self, path: &RemotePath) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.mkdir_all(path, Some(0o755)).await
    }

    pub async fn touch(&self, path: &RemotePath) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.touch(path).await
    }

    pub async fn rename(&self, from: &RemotePath, to: &RemotePath) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.rename(from, to).await
    }

    pub async fn move_entries(&self, entries: &[FileEntry], target: &RemotePath) -> CoreResult<()> {
        let session = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        if !session.stat(target).await?.is_dir_or_link_to_dir() {
            return Err(CoreError::InvalidPath(target.to_string()));
        }
        // Check every destination before moving anything. Never silently replace a sibling.
        for entry in entries {
            let dest = target.join(&entry.name);
            if target == &entry.path || target.as_str().starts_with(&format!("{}/", entry.path)) {
                return Err(CoreError::InvalidPath(target.to_string()));
            }
            if session.exists(&dest).await? {
                return Err(CoreError::AlreadyExists(dest.to_string()));
            }
        }
        for entry in entries {
            session
                .rename(&entry.path, &target.join(&entry.name))
                .await?;
        }
        Ok(())
    }

    pub async fn delete_entry(&self, entry: &FileEntry) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        if entry.is_dir_or_link_to_dir() {
            sess.remove_dir_recursive(&entry.path).await?;
        } else {
            sess.remove_file(&entry.path).await?;
        }
        Ok(())
    }

    pub async fn chmod(&self, path: &RemotePath, opts: ChmodOptions) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.chmod(path, opts).await
    }

    pub async fn server_copy(
        &self,
        src: &RemotePath,
        dst: &RemotePath,
        recursive: bool,
    ) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.server_copy(src, dst, recursive).await
    }

    pub async fn compress_tar_gz(&self, source: &RemotePath) -> CoreResult<RemotePath> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        let name = source.file_name().unwrap_or("archive");
        let parent = source.parent().unwrap_or_else(RemotePath::root);
        let archive = parent.join(format!("{name}.tar.gz"));
        sess.compress(std::slice::from_ref(source), &archive, ArchiveFormat::TarGz)
            .await?;
        Ok(archive)
    }

    pub async fn uncompress(&self, archive: &RemotePath, dest_dir: &RemotePath) -> CoreResult<()> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.uncompress(archive, dest_dir).await
    }

    pub async fn checksum(&self, path: &RemotePath, algo: ChecksumAlgo) -> CoreResult<String> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.checksum(path, algo).await
    }

    pub async fn quota(&self, path: &RemotePath) -> CoreResult<Option<QuotaInfo>> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        sess.quota(path).await
    }

    pub async fn preview_head(&self, path: &RemotePath, max_bytes: usize) -> CoreResult<String> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        let data = sess.read_range(path, 0, max_bytes).await?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    }

    pub fn download_folder() -> PathBuf {
        std::fs::read_to_string(default_db_path().with_file_name("downloads.txt"))
            .map(PathBuf::from)
            .ok()
            .filter(|path| path.is_absolute())
            .or_else(dirs::download_dir)
            .unwrap_or_else(std::env::temp_dir)
    }

    pub fn set_download_folder(path: &std::path::Path) -> CoreResult<()> {
        let value = path
            .to_str()
            .filter(|_| path.is_absolute() && path.is_dir())
            .ok_or_else(|| CoreError::InvalidPath(path.display().to_string()))?;
        std::fs::write(default_db_path().with_file_name("downloads.txt"), value)?;
        Ok(())
    }

    // Prepare each file synchronously so the complete selection is journaled
    // before polling the first transfer. Each folder is represented by one durable root.
    pub fn download_to<'a>(
        &'a self,
        entry: &'a FileEntry,
        dest: PathBuf,
    ) -> impl Future<Output = CoreResult<PathBuf>> + 'a {
        let valid = std::path::Path::new(&entry.name)
            .file_name()
            .and_then(|n| n.to_str())
            == Some(&entry.name);
        let cancel = CancellationToken::new();
        let job = valid.then(|| {
            if entry.is_dir_or_link_to_dir() {
                self.manager.queue_download_dir(&dest, &entry.path, cancel)
            } else {
                self.manager.queue_download(&dest, &entry.path, cancel)
            }
        });
        async move {
            let job = job.ok_or_else(|| CoreError::InvalidPath(entry.name.clone()))?;
            let sess = self
                .current_session()
                .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
            self.check_mounted_paths(&dest, &entry.path)?;
            let _reservation = self.downloads.reserve(&dest)?;
            let opts = TransferOptions {
                conflict_policy: core_model::ConflictPolicy::Ask,
                ..Default::default()
            };
            Ok(job.run(sess.as_ref(), &opts, None).await?.local_path)
        }
    }

    pub fn upload_local_path<'a>(
        &'a self,
        local: PathBuf,
        remote_dir: &RemotePath,
    ) -> impl Future<Output = CoreResult<()>> + 'a {
        let name = local
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload".into());
        let remote = remote_dir.join(name);
        let cancel = CancellationToken::new();
        let job = if local.is_dir() {
            self.manager.queue_upload_dir(&local, &remote, cancel)
        } else {
            self.manager.queue_upload(&local, &remote, cancel)
        };
        async move {
            let sess = self
                .current_session()
                .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
            self.check_mounted_paths(&local, &remote)?;
            let opts = TransferOptions {
                conflict_policy: core_model::ConflictPolicy::Ask,
                ..Default::default()
            };
            job.run(sess.as_ref(), &opts, None).await?;
            Ok(())
        }
    }

    /// Mounts a remote folder lazily (files download only when opened) and opens it in `editor`.
    pub async fn mount_and_open_folder(
        &self,
        remote_dir: RemotePath,
        editor: LocalEditor,
    ) -> CoreResult<MountedFolderInfo> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        let label = remote_dir.file_name().unwrap_or("remote").to_string();
        let sess_trait: Arc<dyn ProtocolSession> = sess;
        let mount = mount_remote_folder(sess_trait, remote_dir, label, None).await?;
        open_path_in_editor(&editor, mount.mount_point())?;

        let info = MountedFolderInfo {
            id: mount.id,
            label: mount.label.clone(),
            remote_root: mount.remote_root.clone(),
            mount_point: mount.mount_point.clone(),
            port: mount.port,
            metrics: mount.metrics_snapshot(),
            recent_events: mount.recent_events(),
        };
        self.mounts.lock().unwrap().insert(mount.id, mount);
        Ok(info)
    }

    /// Single-file edit: downloads to temp, launches `editor`, watches for saves, auto-uploads.
    pub async fn edit_file_locally(
        &self,
        remote_file: RemotePath,
        editor: LocalEditor,
    ) -> CoreResult<EditorWatchInfo> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        let id = Uuid::new_v4();
        let work_dir = dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("MySftp")
            .join("edits")
            .join(id.to_string());

        let sess_trait: Arc<dyn ProtocolSession> = sess;
        let session_watch = ExternalEditorSession::start(
            sess_trait.as_ref(),
            &self.manager,
            &remote_file,
            &work_dir,
        )
        .await?;
        let local_path = session_watch.local_path.clone();
        open_path_in_editor(&editor, &local_path)?;

        let info = EditorWatchInfo {
            id,
            remote_path: remote_file.clone(),
            status: tr("已打开，保存即自动回传").to_string(),
        };
        let cancel = CancellationToken::new();
        self.editor_watches
            .lock()
            .unwrap()
            .insert(id, (info.clone(), cancel.clone()));

        let watches_map = Arc::clone(&self.editor_watches);
        let manager = Arc::clone(&self.manager);
        self.rt.spawn(async move {
            let status = watches_map.clone();
            let result =
                run_editor_watch_loop(session_watch, sess_trait, manager, cancel, move |ev| {
                    if let Ok(mut guard) = watches_map.lock()
                        && let Some((w, _)) = guard.get_mut(&id)
                    {
                        w.status = match ev {
                            EditorSyncEvent::Uploaded { bytes, .. } => {
                                tf!("已回传 {bytes} B", "Uploaded {bytes} B")
                            }
                            EditorSyncEvent::RemoteConflict { .. } => {
                                tr("远端有冲突，已跳过自动覆盖").to_string()
                            }
                            EditorSyncEvent::Error(e) => tf!("回传错误: {e}", "Upload failed: {e}"),
                        };
                    }
                })
                .await;
            if let Err(err) = result
                && let Some((watch, _)) = status.lock().unwrap().get_mut(&id)
            {
                watch.status = tf!("自动回传已停止: {err}", "Auto-upload stopped: {err}");
            }
        });

        Ok(info)
    }

    pub fn mounted_folders_snapshot(&self) -> Vec<MountedFolderInfo> {
        self.mounts
            .lock()
            .unwrap()
            .values()
            .map(|m| MountedFolderInfo {
                id: m.id,
                label: m.label.clone(),
                remote_root: m.remote_root.clone(),
                mount_point: m.mount_point.clone(),
                port: m.port,
                metrics: m.metrics_snapshot(),
                recent_events: m.recent_events(),
            })
            .collect()
    }

    pub fn editor_watches_snapshot(&self) -> Vec<EditorWatchInfo> {
        self.editor_watches
            .lock()
            .unwrap()
            .values()
            .map(|(info, _)| info.clone())
            .collect()
    }

    pub fn stop_editor_watch(&self, id: Uuid) {
        if let Some((_, cancel)) = self.editor_watches.lock().unwrap().remove(&id) {
            cancel.cancel();
        }
    }

    pub async fn flush_mount(&self, id: Uuid) -> CoreResult<usize> {
        let mount = {
            let mut guard = self.mounts.lock().unwrap();
            guard.remove(&id)
        };
        if let Some(m) = mount {
            let res = m.flush_all().await;
            self.mounts.lock().unwrap().insert(id, m);
            res
        } else {
            Ok(0)
        }
    }

    pub async fn unmount_folder(&self, id: Uuid) -> CoreResult<()> {
        let mount = self.mounts.lock().unwrap().remove(&id);
        if let Some(mut m) = mount
            && let Err(err) = m.try_unmount().await
        {
            self.mounts.lock().unwrap().insert(id, m);
            return Err(err);
        }
        Ok(())
    }

    pub fn open_mount_in_editor(&self, id: Uuid, editor: &LocalEditor) -> CoreResult<()> {
        let guard = self.mounts.lock().unwrap();
        let mount = guard
            .get(&id)
            .ok_or_else(|| CoreError::NotFound("mount not found".into()))?;
        open_path_in_editor(editor, mount.mount_point())
    }

    pub fn unmount_all_sync(&self) {
        let mounts: Vec<LazyFolderMount> = {
            let mut guard = self.mounts.lock().unwrap();
            guard.drain().map(|(_, v)| v).collect()
        };
        if mounts.is_empty() {
            return;
        }
        self.rt.block_on(async {
            for m in mounts {
                if let Err(err) = m.unmount().await {
                    tracing::error!("Error uploading mounted files on exit: {err}");
                    eprintln!("OreoTerm: {err}");
                }
            }
        });
    }

    pub fn terminal_args(&self, dir: &RemotePath) -> CoreResult<Vec<String>> {
        let sess = self
            .current_session()
            .ok_or_else(|| CoreError::Disconnected("not connected".into()))?;
        if !sess.capabilities().contains(Capabilities::REMOTE_EXEC) {
            return Err(CoreError::Unsupported(
                tr("当前协议不支持远端 SSH 终端").into(),
            ));
        }
        Ok(sess.open_terminal_args(dir))
    }
}

fn resolve_keychain_creds(profile: &SftpProfile) -> AuthCredentials {
    if profile.ssh_key_only() {
        return AuthCredentials::default();
    }
    #[cfg(target_os = "macos")]
    let cred_store = core_store::MacOsKeychainStore::default();
    #[cfg(not(target_os = "macos"))]
    let cred_store = core_store::MemoryCredentialStore::default();

    let key = sftp_account_key(
        &profile.host,
        profile.port.unwrap_or(22),
        profile.username.as_deref().unwrap_or(""),
    );
    let password = if profile.ssh_login.is_some() {
        crate::passwords::read(profile, &cred_store).ok().flatten()
    } else {
        cred_store.get_password(&key).ok().flatten()
    };
    AuthCredentials {
        password,
        passphrase: None,
    }
}

fn resolve_s3_keychain_creds(
    profile: &SftpProfile,
    override_creds: Option<S3Credentials>,
) -> S3Credentials {
    let mut creds = override_creds.unwrap_or_default();
    if creds.access_key_id.is_none() {
        creds.access_key_id = profile.username.clone();
    }
    if creds.secret_access_key.is_none() {
        #[cfg(target_os = "macos")]
        let cred_store = core_store::MacOsKeychainStore::default();
        #[cfg(not(target_os = "macos"))]
        let cred_store = core_store::MemoryCredentialStore::default();

        let key = s3_account_key(
            &profile.host,
            profile.effective_port(),
            creds.access_key_id.as_deref().unwrap_or(""),
        );
        creds.secret_access_key = cred_store.get_password(&key).ok().flatten();
    }
    creds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_does_not_silently_switch_to_a_replacement_mount() {
        let tmp = tempfile::tempdir().unwrap();
        let mount = tmp.path().join("volume");
        std::fs::create_dir(&mount).unwrap();
        let target = ExternalTarget::mounted(mount.clone()).unwrap();
        assert_eq!(
            target.mounted_path().unwrap(),
            Some(&mount.canonicalize().unwrap())
        );
        std::fs::rename(&mount, tmp.path().join("old")).unwrap();
        std::fs::create_dir(&mount).unwrap();
        assert!(target.mounted_path().is_err());
        let remote = ExternalTarget::Remote("My Cloud".into());
        assert_eq!(remote.label(), "rclone://My Cloud");
        assert!(remote.mounted_path().unwrap().is_none());
    }

    #[test]
    fn mounted_transfers_reject_overlapping_trees_and_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let alias = dir.path().join("alias");
        std::fs::create_dir(&source).unwrap();
        std::os::unix::fs::symlink(&source, &alias).unwrap();
        assert!(check_separate_paths(&source, &source).is_err());
        assert!(check_separate_paths(&source, &alias.join("new")).is_err());
        assert!(check_separate_paths(&source.join("new"), &alias).is_err());
        assert!(check_separate_paths(&source, &dir.path().join("source-2")).is_ok());
    }

    #[test]
    fn simultaneous_downloads_cannot_share_a_destination_or_partial_file() {
        let downloads = Downloads::default();
        let base = std::env::temp_dir();
        let first = downloads.reserve(&base.join("Export.csv")).unwrap();
        assert!(downloads.reserve(&base.join("export.csv")).is_err());
        assert!(
            downloads
                .reserve(&base.join("Export.csv.mysftp.part"))
                .is_err()
        );
        assert!(downloads.reserve(&base.join("other.csv")).is_ok());
        assert!(
            downloads
                .reserve(&std::env::current_dir().unwrap().join("export.csv"))
                .is_ok()
        );
        drop(first);
        assert!(downloads.reserve(&base.join("Export.csv")).is_ok());
    }
}

#[test]
fn remote_link_uses_metadata_instead_of_filename_punctuation() {
    let dotted = RemotePath::new("/srv/app.v2");
    assert_eq!(
        reveal_location(dotted.clone(), true).unwrap(),
        (dotted, None)
    );
    let file = RemotePath::new("/srv/README");
    assert_eq!(
        reveal_location(file, false).unwrap(),
        (RemotePath::new("/srv"), Some("README".into()))
    );
    assert!(reveal_location(RemotePath::root(), false).is_err());
}
