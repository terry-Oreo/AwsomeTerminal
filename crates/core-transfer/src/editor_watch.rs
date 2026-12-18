use crate::manager::{TransferManager, compute_local_checksum};
use core_model::{ChecksumAlgo, ConflictPolicy, CoreError, CoreResult, RemotePath, TransferOptions};
use core_proto::ProtocolSession;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

#[derive(Debug, Clone)]
pub enum EditorSyncEvent {
    Uploaded { remote_path: RemotePath, bytes: u64 },
    RemoteConflict { remote_path: RemotePath },
    Error(String),
}

/// Cyberduck-style external editor session: downloads remote file to a temp path,
/// watches for local saves via `notify` (FSEvents on macOS), and auto-uploads changes.
pub struct ExternalEditorSession {
    pub local_path: PathBuf,
    pub remote_path: RemotePath,
    last_local_hash: String,
    last_remote_mtime: Option<i64>,
    _watcher: RecommendedWatcher,
    rx: mpsc::UnboundedReceiver<()>,
}

impl ExternalEditorSession {
    pub async fn start(
        session: &dyn ProtocolSession,
        manager: &TransferManager,
        remote: &RemotePath,
        work_dir: &Path,
    ) -> CoreResult<Self> {
        tokio::fs::create_dir_all(work_dir).await?;
        let fname = remote.file_name().unwrap_or("edited_file");
        let local_path = work_dir.join(fname);

        let entry = session.stat(remote).await?;
        let last_remote_mtime = entry.metadata.mtime.map(|dt| dt.timestamp());

        let opts = TransferOptions {
            conflict_policy: ConflictPolicy::Overwrite,
            preserve_permissions: false,
            preserve_timestamps: false,
            verify_checksum: None,
            recursive: false,
        };
        manager
            .download_file(session, remote, &local_path, &opts, None, CancellationToken::new())
            .await?;

        let last_local_hash = compute_local_checksum(&local_path, ChecksumAlgo::Sha256)?;

        let (tx, rx) = mpsc::unbounded_channel();
        let watch_target = local_path.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                let is_write = matches!(
                    ev.kind,
                    EventKind::Modify(_) | EventKind::Create(_)
                );
                if is_write && ev.paths.iter().any(|p| p == &watch_target || p.file_name() == watch_target.file_name()) {
                    let _ = tx.send(());
                }
            }
        })
        .map_err(|e| CoreError::Other(format!("create file watcher: {e}")))?;

        let watch_dir = local_path.parent().unwrap_or(work_dir);
        watcher
            .watch(watch_dir, RecursiveMode::NonRecursive)
            .map_err(|e| CoreError::Other(format!("watch {}: {e}", watch_dir.display())))?;

        Ok(Self {
            local_path,
            remote_path: remote.clone(),
            last_local_hash,
            last_remote_mtime,
            _watcher: watcher,
            rx,
        })
    }

    /// Waits for the next debounced save event (or cancellation) and uploads if content changed.
    /// Returns `Ok(None)` when `cancel` is triggered.
    pub async fn process_next_save(
        &mut self,
        session: &dyn ProtocolSession,
        manager: &TransferManager,
        cancel: &CancellationToken,
    ) -> CoreResult<Option<EditorSyncEvent>> {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(None),
                ev = self.rx.recv() => {
                    if ev.is_none() {
                        return Ok(None);
                    }
                    // Debounce rapid editor write-rename bursts
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    while self.rx.try_recv().is_ok() {}

                    if !self.local_path.exists() {
                        continue;
                    }
                    let new_hash = match compute_local_checksum(&self.local_path, ChecksumAlgo::Sha256) {
                        Ok(h) => h,
                        Err(e) => {
                            warn!("editor watch hash error: {e}");
                            continue;
                        }
                    };
                    if new_hash == self.last_local_hash {
                        continue;
                    }

                    // Check remote conflict if remote file was modified externally since our last sync
                    if let Ok(remote_now) = session.stat(&self.remote_path).await {
                        let remote_mtime_now = remote_now.metadata.mtime.map(|dt| dt.timestamp());
                        if let (Some(prev), Some(curr)) = (self.last_remote_mtime, remote_mtime_now) {
                            if curr > prev {
                                return Ok(Some(EditorSyncEvent::RemoteConflict {
                                    remote_path: self.remote_path.clone(),
                                }));
                            }
                        }
                    }

                    let opts = TransferOptions {
                        conflict_policy: ConflictPolicy::Overwrite,
                        preserve_permissions: false,
                        preserve_timestamps: false,
                        verify_checksum: None,
                        recursive: false,
                    };
                    let rec = manager
                        .upload_file(
                            session,
                            &self.local_path,
                            &self.remote_path,
                            &opts,
                            None,
                            cancel.clone(),
                        )
                        .await?;
                    self.last_local_hash = new_hash;
                    if let Ok(updated) = session.stat(&self.remote_path).await {
                        self.last_remote_mtime = updated.metadata.mtime.map(|dt| dt.timestamp());
                    }
                    info!("auto-uploaded edited file to {}", self.remote_path);
                    return Ok(Some(EditorSyncEvent::Uploaded {
                        remote_path: self.remote_path.clone(),
                        bytes: rec.transferred_bytes,
                    }));
                }
            }
        }
    }
}

/// Runs the watch loop until `cancel` is triggered, invoking `on_event` for each sync result.
pub async fn run_editor_watch_loop<F>(
    mut editor: ExternalEditorSession,
    session: Arc<dyn ProtocolSession>,
    manager: Arc<TransferManager>,
    cancel: CancellationToken,
    mut on_event: F,
) -> CoreResult<()>
where
    F: FnMut(EditorSyncEvent),
{
    while let Some(ev) = editor
        .process_next_save(session.as_ref(), &manager, &cancel)
        .await?
    {
        on_event(ev);
    }
    Ok(())
}
