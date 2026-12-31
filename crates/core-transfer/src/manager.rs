use chrono::Utc;
use core_model::{
    ChecksumAlgo, ConflictPolicy, CoreError, CoreResult, FileKind, RemotePath, TransferDirection,
    TransferId, TransferOptions, TransferRecord, TransferState,
};
use core_proto::{
    ChmodOptions, ConflictContext, ConflictResolution, InteractionHandler, ProtocolSession,
    RateLimiter, TransferMetrics, TransferSnapshot,
};
use core_store::AppStore;
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

mod directory;

const RECENT_RESULTS: usize = 40;

struct ActiveTransfer {
    source: Arc<str>,
    metrics: Arc<TransferMetrics>,
    cancel: CancellationToken,
    record: Mutex<TransferRecord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferLimits {
    pub concurrency: usize,
    pub upload_bps: u64,
    pub download_bps: u64,
    pub verify: bool,
}

/// Manages concurrent transfers, atomic `.part` download resume, conflict resolution,
/// local checksum verification, and optional SQLite journal persistence.
pub struct TransferManager {
    concurrency: Arc<Semaphore>,
    limits: Arc<Mutex<TransferLimits>>,
    up: Arc<crate::TokenBucketLimiter>,
    down: Arc<crate::TokenBucketLimiter>,
    active: Arc<Mutex<HashMap<TransferId, Arc<ActiveTransfer>>>>,
    finished: Arc<Mutex<VecDeque<TransferId>>>,
    folder_progress: Option<Arc<TransferMetrics>>,
    bookmark: Option<Uuid>,
    source: Arc<str>,
    store: Option<Arc<AppStore>>,
    interaction: Arc<dyn InteractionHandler>,
}

/// Captures the exact paths before a batch starts. A waiting file keeps its
/// journal ID when promoted to a running transfer, including after Keep Both.
pub struct QueuedFile<'a> {
    manager: &'a TransferManager,
    id: TransferId,
    settled: bool,
    direction: TransferDirection,
    local: PathBuf,
    remote: RemotePath,
    cancel: CancellationToken,
}

impl QueuedFile<'_> {
    pub async fn run(
        mut self,
        session: &dyn ProtocolSession,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
    ) -> CoreResult<TransferRecord> {
        let result = if self.cancel.is_cancelled() {
            Err(CoreError::Cancelled)
        } else if self.direction.is_directory() {
            self.run_directory(session, options, limiter).await
        } else {
            self.run_file(session, options, limiter).await
        };
        if let Err(e) = &result {
            self.finish_waiting(e);
        }
        self.settled = true;
        result
    }

    async fn run_file(
        &self,
        session: &dyn ProtocolSession,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
    ) -> CoreResult<TransferRecord> {
        if self.direction == TransferDirection::Download {
            self.manager
                .download_inner(
                    self.id,
                    session,
                    &self.remote,
                    &self.local,
                    options,
                    limiter,
                    self.cancel.clone(),
                )
                .await
        } else {
            self.manager
                .upload_inner(
                    self.id,
                    session,
                    &self.local,
                    &self.remote,
                    options,
                    limiter,
                    self.cancel.clone(),
                )
                .await
        }
    }

    fn finish_waiting(&self, err: &CoreError) {
        if self.manager.track_queue(self.direction)
            && matches!(
                self.manager.snapshot(self.id),
                Some((TransferState::Queued | TransferState::Running, _))
            )
        {
            let state = if matches!(err, CoreError::Cancelled) {
                TransferState::Cancelled
            } else {
                TransferState::Failed
            };
            self.manager
                .update_active_state(self.id, state, 0, Some(err.to_string()));
        }
    }
}

impl Drop for QueuedFile<'_> {
    fn drop(&mut self) {
        if self.settled || !self.manager.track_queue(self.direction) {
            return;
        }
        // A stopped batch must never leave phantom live rows in the panel.
        if self.cancel.is_cancelled() {
            self.finish_waiting(&CoreError::Cancelled);
        } else {
            self.finish_waiting(&CoreError::Other(
                "Batch interrupted before transfer".into(),
            ));
        }
    }
}

impl TransferManager {
    pub fn new(
        max_concurrent: usize,
        store: Option<Arc<AppStore>>,
        interaction: Arc<dyn InteractionHandler>,
    ) -> Self {
        Self {
            concurrency: Arc::new(Semaphore::new(max_concurrent.max(1))),
            limits: Arc::new(Mutex::new(TransferLimits {
                concurrency: max_concurrent.max(1),
                upload_bps: 0,
                download_bps: 0,
                verify: false,
            })),
            up: Arc::new(crate::TokenBucketLimiter::new(None)),
            down: Arc::new(crate::TokenBucketLimiter::new(None)),
            active: Arc::default(),
            finished: Arc::default(),
            folder_progress: None,
            bookmark: None,
            source: Arc::from(""),
            store,
            interaction,
        }
    }

    /// Share the queue and cancellation registry across independent connections.
    pub fn for_connection(&self, source: &str, interaction: Arc<dyn InteractionHandler>) -> Self {
        Self {
            concurrency: self.concurrency.clone(),
            limits: self.limits.clone(),
            up: self.up.clone(),
            down: self.down.clone(),
            active: self.active.clone(),
            finished: self.finished.clone(),
            folder_progress: None,
            bookmark: None,
            store: self.store.clone(),
            source: Arc::from(source),
            interaction,
        }
    }

    pub fn limits(&self) -> TransferLimits {
        *self.limits.lock().unwrap()
    }

    pub fn configure(&self, next: TransferLimits) -> CoreResult<()> {
        if !(1..=32).contains(&next.concurrency) {
            return Err(CoreError::Config("concurrency must be 1–32".into()));
        }
        let mut limits = self.limits.lock().unwrap();
        if next.concurrency < limits.concurrency {
            self.concurrency
                .try_acquire_many((limits.concurrency - next.concurrency) as u32)
                .map_err(|_| CoreError::Other("too many active transfers".into()))?
                .forget();
        } else if next.concurrency > limits.concurrency {
            self.concurrency
                .add_permits(next.concurrency - limits.concurrency);
        }
        self.up.set_bytes_per_sec(Some(next.upload_bps));
        self.down.set_bytes_per_sec(Some(next.download_bps));
        *limits = next;
        Ok(())
    }

    pub fn with_bookmark(mut self, bookmark: Option<Uuid>) -> Self {
        self.bookmark = bookmark;
        self
    }

    /// Restore the journal once, before opening any connections. The progress
    /// panel and every window share the same rows, including orphaned transfers.
    pub fn restore_interrupted(&self, missing: &str, interrupted: &str) -> CoreResult<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let records = store.list_transfers(true)?;
        if records.is_empty() {
            return Ok(());
        }
        let labels: HashMap<_, Arc<str>> = store
            .list_bookmarks()?
            .into_iter()
            .map(|p| {
                let name = if p.nickname.is_empty() {
                    p.host
                } else {
                    p.nickname
                };
                (p.id, Arc::from(name))
            })
            .collect();
        let mut active = self.active.lock().expect("active mutex poisoned");
        for mut record in records {
            let source = record.bookmark_id.and_then(|id| labels.get(&id)).cloned();
            record.state = TransferState::Failed;
            record.error.get_or_insert_with(|| interrupted.into());
            let metrics = Arc::new(TransferMetrics::new(record.total_bytes));
            metrics.set_bytes_transferred(record.transferred_bytes);
            active.entry(record.id).or_insert_with(|| {
                Arc::new(ActiveTransfer {
                    source: source.unwrap_or_else(|| Arc::from(missing)),
                    metrics,
                    cancel: CancellationToken::new(),
                    record: Mutex::new(record),
                })
            });
        }
        Ok(())
    }

    /// Cheap toolbar counts across all connections. Paused jobs are pending.
    pub fn activity_counts(&self) -> (usize, usize) {
        let active = self.active.lock().expect("active mutex poisoned");
        let (mut pending, mut failed) = (0, 0);
        for item in active.values() {
            match item.record.lock().expect("rec mutex poisoned").state {
                TransferState::Queued | TransferState::Running | TransferState::Paused => {
                    pending += 1
                }
                TransferState::Failed => failed += 1,
                TransferState::Completed | TransferState::Cancelled => {}
            }
        }
        (pending, failed)
    }

    pub fn active_count(&self) -> usize {
        self.activity_counts().0
    }

    /// Keep running jobs visible even during a directory transfer with many small files.
    pub fn activity(&self, recent: usize) -> Vec<(Arc<str>, TransferRecord, TransferSnapshot)> {
        let mut rows: Vec<_> = {
            let active = self.active.lock().expect("active mutex poisoned");
            active
                .values()
                .map(|item| {
                    let record = item.record.lock().expect("rec mutex poisoned");
                    let group = match record.state {
                        TransferState::Failed if recent != 0 => 1,
                        TransferState::Completed
                        | TransferState::Cancelled
                        | TransferState::Failed => 2,
                        _ => 0,
                    };
                    (group, std::cmp::Reverse(record.updated_at), item.clone())
                })
                .collect()
        };
        rows.sort_unstable_by_key(|(done, time, _)| (*done, *time));
        let limit = rows.partition_point(|(group, ..)| *group < 2) + recent;
        rows.into_iter()
            .take(limit)
            .map(|(_, _, item)| {
                let record = item.record.lock().expect("rec mutex poisoned").clone();
                (item.source.clone(), record, item.metrics.snapshot())
            })
            .collect()
    }

    /// Snapshots all tracked transfers for 60/120Hz GPU UI polling without channel overhead.
    pub fn snapshot_all(&self) -> Vec<(TransferId, TransferState, TransferSnapshot)> {
        let guard = self.active.lock().expect("active mutex poisoned");
        guard
            .iter()
            .map(|(id, item)| {
                let state = item.record.lock().expect("rec mutex poisoned").state;
                (*id, state, item.metrics.snapshot())
            })
            .collect()
    }

    pub fn snapshot(&self, id: TransferId) -> Option<(TransferState, TransferSnapshot)> {
        let guard = self.active.lock().expect("active mutex poisoned");
        guard.get(&id).map(|item| {
            let state = item.record.lock().expect("rec mutex poisoned").state;
            (state, item.metrics.snapshot())
        })
    }

    /// Keep a single journal row through repeated failures, including after restart.
    pub fn retry(&self, record: TransferRecord) -> CoreResult<QueuedFile<'_>> {
        self.enqueue_retry(record, None)
    }

    /// Retry a specific, still-visible row on the explicitly confirmed session.
    /// The original journal identity stays intact until all checks pass.
    pub fn retry_confirmed(
        &self,
        record: TransferRecord,
        confirmed: Uuid,
    ) -> CoreResult<QueuedFile<'_>> {
        self.enqueue_retry(record, Some(confirmed))
    }

    fn enqueue_retry(
        &self,
        mut record: TransferRecord,
        confirmed: Option<Uuid>,
    ) -> CoreResult<QueuedFile<'_>> {
        if self.bookmark.is_none()
            || confirmed.or(record.bookmark_id) != self.bookmark
            || !matches!(
                record.direction,
                TransferDirection::Upload
                    | TransferDirection::Download
                    | TransferDirection::UploadDirectory
                    | TransferDirection::DownloadDirectory
            )
        {
            return Err(CoreError::InvalidPath(record.remote_path.to_string()));
        }
        let mut finished = self.finished.lock().unwrap();
        let mut active = self.active.lock().unwrap();
        let id = record.id;
        if let Some(job) = active.get(&id) {
            let current = job.record.lock().unwrap();
            if !matches!(
                current.state,
                TransferState::Failed | TransferState::Cancelled
            ) || current.bookmark_id != record.bookmark_id
                || current.direction != record.direction
                || current.local_path != record.local_path
                || current.remote_path != record.remote_path
                || (confirmed.is_some() && current.updated_at != record.updated_at)
            {
                return Err(CoreError::Other(
                    "Transfer changed or already started".into(),
                ));
            }
        } else if confirmed.is_some() {
            return Err(CoreError::Other("Transfer was dismissed".into()));
        }
        record.bookmark_id = self.bookmark;
        let cancel = CancellationToken::new();
        let direction = record.direction;
        let local = record.local_path.clone();
        let remote = record.remote_path.clone();
        record.state = TransferState::Queued;
        record.error = None;
        record.updated_at = Utc::now();
        record.transferred_bytes = 0;
        if let Some(store) = &self.store {
            store.upsert_transfer(&record)?;
        }
        finished.retain(|old| *old != id);
        active.insert(
            id,
            Arc::new(ActiveTransfer {
                source: self.source.clone(),
                metrics: Arc::new(TransferMetrics::new(record.total_bytes)),
                cancel: cancel.clone(),
                record: Mutex::new(record),
            }),
        );
        Ok(QueuedFile {
            manager: self,
            id,
            settled: false,
            direction,
            local,
            remote,
            cancel,
        })
    }

    /// Forget one failed or cancelled job when dismissed.
    pub fn retire_interrupted(&self, id: TransferId) -> CoreResult<()> {
        let mut active = self.active.lock().expect("active mutex poisoned");
        if let Some(job) = active.get(&id)
            && !matches!(
                job.record.lock().unwrap().state,
                TransferState::Cancelled | TransferState::Failed
            )
        {
            return Err(CoreError::Other("transfer is still active".into()));
        }
        if let Some(store) = &self.store {
            store.retire_interrupted(id)?;
        }
        active.remove(&id);
        Ok(())
    }

    pub fn pause(&self, id: TransferId, paused: bool) {
        let guard = self.active.lock().expect("active mutex poisoned");
        if let Some(item) = guard.get(&id) {
            let mut record = item.record.lock().expect("rec mutex poisoned");
            if matches!(record.state, TransferState::Running | TransferState::Paused) {
                item.metrics.set_paused(paused);
                record.state = if paused {
                    TransferState::Paused
                } else {
                    TransferState::Running
                };
            }
        }
    }

    pub fn cancel(&self, id: TransferId) -> bool {
        let guard = self.active.lock().expect("active mutex poisoned");
        if let Some(item) = guard.get(&id) {
            item.cancel.cancel();
            true
        } else {
            false
        }
    }

    fn track_queue(&self, direction: TransferDirection) -> bool {
        direction.is_directory()
            || self.bookmark.is_some()
            || (!self.source.is_empty() && self.folder_progress.is_none())
    }

    fn queue_file(
        &self,
        direction: TransferDirection,
        local: &Path,
        remote: &RemotePath,
        cancel: CancellationToken,
    ) -> QueuedFile<'_> {
        let id = Uuid::new_v4();
        let cancel = cancel.child_token();
        if self.track_queue(direction) {
            let now = Utc::now();
            let record = TransferRecord {
                id,
                bookmark_id: self.bookmark,
                direction,
                state: TransferState::Queued,
                local_path: local.to_owned(),
                remote_path: remote.clone(),
                total_bytes: 0,
                transferred_bytes: 0,
                error: None,
                created_at: now,
                updated_at: now,
            };
            self.register_active(
                id,
                Arc::new(TransferMetrics::new(0)),
                cancel.clone(),
                record,
            );
        }
        QueuedFile {
            manager: self,
            id,
            settled: false,
            direction,
            local: local.to_owned(),
            remote: remote.clone(),
            cancel,
        }
    }

    pub async fn download_file(
        &self,
        session: &dyn ProtocolSession,
        remote: &RemotePath,
        local: &Path,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<TransferRecord> {
        self.queue_download(local, remote, cancel)
            .run(session, options, limiter)
            .await
    }

    pub fn queue_download(
        &self,
        local: &Path,
        remote: &RemotePath,
        cancel: CancellationToken,
    ) -> QueuedFile<'_> {
        self.queue_file(TransferDirection::Download, local, remote, cancel)
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_inner(
        &self,
        id: TransferId,
        session: &dyn ProtocolSession,
        remote: &RemotePath,
        local: &Path,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<TransferRecord> {
        let limiter = limiter.or_else(|| Some(self.down.clone() as Arc<dyn RateLimiter>));
        let verify = options
            .verify_checksum
            .or_else(|| self.limits().verify.then_some(ChecksumAlgo::Sha256));
        let _permit = Arc::clone(&self.concurrency)
            .acquire_owned()
            .await
            .map_err(|_| CoreError::Cancelled)?;
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let remote_entry = session.stat(remote).await?;
        let remote_size = remote_entry.metadata.size.unwrap_or(0);
        let metrics = Arc::new(TransferMetrics::new(remote_size));
        let now = Utc::now();

        let mut target_local = local.to_path_buf();
        let part_path = checked_part_path(&target_local)?;

        let mut offset = 0u64;
        let mut confirm_restart = false;
        if target_local.exists() {
            let local_meta = std::fs::metadata(&target_local)?;
            let local_size = local_meta.len();
            let local_mtime = local_meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            let remote_mtime = remote_entry.metadata.mtime.map(|dt| dt.timestamp());

            let resolution = self
                .resolve_policy(
                    options.conflict_policy,
                    ConflictContext {
                        local_path: target_local.clone(),
                        remote_path: remote.clone(),
                        local_size: Some(local_size),
                        remote_size: Some(remote_size),
                        local_mtime,
                        remote_mtime,
                    },
                )
                .await?;
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            match resolution {
                ConflictResolution::Skip => {
                    return Ok(self.finish_record(
                        id,
                        TransferDirection::Download,
                        TransferState::Completed,
                        target_local,
                        remote.clone(),
                        remote_size,
                        0,
                        None,
                        now,
                    ));
                }
                ConflictResolution::Cancel => return Err(CoreError::Cancelled),
                ConflictResolution::Rename => {
                    target_local = unique_local_path(&target_local);
                }
                ConflictResolution::Resume => {
                    confirm_restart = options.conflict_policy == ConflictPolicy::Ask;
                    if part_path.exists() {
                        // Two distinct local objects exist. A valid prefix in a
                        // staging file does not authorize replacing the final file.
                        if !confirm_restart {
                            offset = resume_offset(&part_path, remote_size)?;
                        }
                    } else if local_size < remote_size {
                        std::fs::copy(&target_local, &part_path)?;
                        offset = local_size;
                    }
                }
                ConflictResolution::Overwrite => {}
            }
        } else if matches!(
            options.conflict_policy,
            ConflictPolicy::Resume | ConflictPolicy::Ask
        ) && part_path.exists()
        {
            confirm_restart = options.conflict_policy == ConflictPolicy::Ask;
            offset = resume_offset(&part_path, remote_size)?;
        }

        let active_part = if target_local != local {
            checked_part_path(&target_local)?
        } else {
            part_path
        };

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let record = TransferRecord {
            id,
            bookmark_id: self.bookmark,
            direction: TransferDirection::Download,
            state: TransferState::Running,
            local_path: target_local.clone(),
            remote_path: remote.clone(),
            total_bytes: remote_size,
            transferred_bytes: 0,
            error: None,
            created_at: now,
            updated_at: now,
        };
        self.register_active(id, Arc::clone(&metrics), cancel.clone(), record);

        let result = async {
            if offset > 0
                && !prefix_matches(
                    session,
                    remote,
                    &active_part,
                    offset,
                    &cancel,
                    limiter.as_deref(),
                    Some(&remote_entry.metadata),
                )
                .await?
            {
                offset = 0;
            }
            if confirm_restart
                && offset == 0
                && (cancel.is_cancelled()
                    || !self
                        .interaction
                        .confirm_restart(&target_local, remote)
                        .await?
                    || cancel.is_cancelled())
            {
                return Err(CoreError::Cancelled);
            }
            let transferred = offset
                + session
                    .download_to_file_at(
                        remote,
                        &active_part,
                        offset,
                        metrics.clone(),
                        limiter,
                        cancel.clone(),
                        &remote_entry.metadata,
                    )
                    .await?;
            if transferred != remote_size || std::fs::metadata(&active_part)?.len() != remote_size {
                return Err(CoreError::Protocol(format!(
                    "incomplete download: expected {remote_size} bytes, transferred {transferred}"
                )));
            }
            if let Some(algo) = verify {
                let expected = session.checksum(remote, algo).await?;
                let actual = compute_local_checksum(&active_part, algo)?;
                if actual != expected {
                    return Err(CoreError::Protocol(format!(
                        "checksum mismatch ({algo:?}): expected {expected}, got {actual}"
                    )));
                }
            }
            if options.preserve_timestamps
                && let Some(mtime) = remote_entry.metadata.mtime
            {
                std::fs::File::options()
                    .write(true)
                    .open(&active_part)?
                    .set_modified(mtime.into())?;
            }
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            std::fs::rename(&active_part, &target_local)?;
            Ok(transferred)
        }
        .await;
        let transferred = self.track_result(id, &metrics, result)?;

        if options.preserve_permissions {
            #[cfg(unix)]
            if let Some(perms) = remote_entry.metadata.permissions {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &target_local,
                    std::fs::Permissions::from_mode(perms.mode_bits()),
                );
            }
        }

        let final_rec = self.finish_record(
            id,
            TransferDirection::Download,
            TransferState::Completed,
            target_local,
            remote.clone(),
            remote_size,
            transferred,
            None,
            now,
        );
        Ok(final_rec)
    }

    pub async fn upload_file(
        &self,
        session: &dyn ProtocolSession,
        local: &Path,
        remote: &RemotePath,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<TransferRecord> {
        self.queue_upload(local, remote, cancel)
            .run(session, options, limiter)
            .await
    }

    pub fn queue_upload(
        &self,
        local: &Path,
        remote: &RemotePath,
        cancel: CancellationToken,
    ) -> QueuedFile<'_> {
        self.queue_file(TransferDirection::Upload, local, remote, cancel)
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_inner(
        &self,
        id: TransferId,
        session: &dyn ProtocolSession,
        local: &Path,
        remote: &RemotePath,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<TransferRecord> {
        let limiter = limiter.or_else(|| Some(self.up.clone() as Arc<dyn RateLimiter>));
        let verify = options
            .verify_checksum
            .or_else(|| self.limits().verify.then_some(ChecksumAlgo::Sha256));
        let _permit = Arc::clone(&self.concurrency)
            .acquire_owned()
            .await
            .map_err(|_| CoreError::Cancelled)?;
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let local_meta = std::fs::metadata(local)?;
        let local_size = local_meta.len();
        let metrics = Arc::new(TransferMetrics::new(local_size));
        let now = Utc::now();

        let mut target_remote = remote.clone();
        let mut offset = 0u64;
        let mut confirm_restart = false;

        if session.exists(&target_remote).await? {
            let remote_entry = session.stat(&target_remote).await?;
            let remote_size = remote_entry.metadata.size.unwrap_or(0);
            let local_mtime = local_meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            let remote_mtime = remote_entry.metadata.mtime.map(|dt| dt.timestamp());

            let resolution = self
                .resolve_policy(
                    options.conflict_policy,
                    ConflictContext {
                        local_path: local.to_path_buf(),
                        remote_path: target_remote.clone(),
                        local_size: Some(local_size),
                        remote_size: Some(remote_size),
                        local_mtime,
                        remote_mtime,
                    },
                )
                .await?;
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            match resolution {
                ConflictResolution::Skip => {
                    return Ok(self.finish_record(
                        id,
                        TransferDirection::Upload,
                        TransferState::Completed,
                        local.to_path_buf(),
                        target_remote,
                        local_size,
                        0,
                        None,
                        now,
                    ));
                }
                ConflictResolution::Cancel => return Err(CoreError::Cancelled),
                ConflictResolution::Rename => {
                    target_remote = unique_remote_path(session, &target_remote).await?;
                }
                ConflictResolution::Resume => {
                    confirm_restart = options.conflict_policy == ConflictPolicy::Ask;
                    if remote_size < local_size
                        && session
                            .capabilities()
                            .contains(core_model::Capabilities::UPLOAD_RESUME)
                    {
                        offset = remote_size;
                    } else if remote_size == local_size && {
                        let algo = options.verify_checksum.unwrap_or(ChecksumAlgo::Sha256);
                        compute_local_checksum(local, algo)?
                            == session.checksum(&target_remote, algo).await?
                    } {
                        return Ok(self.finish_record(
                            id,
                            TransferDirection::Upload,
                            TransferState::Completed,
                            local.to_path_buf(),
                            target_remote,
                            local_size,
                            local_size,
                            None,
                            now,
                        ));
                    }
                }
                ConflictResolution::Overwrite => {}
            }
        }

        if let Some(parent) = target_remote.parent() {
            if !parent.is_root() && parent.as_str() != "." {
                session.mkdir_all(&parent, None).await?;
            }
        }

        let mode = if options.preserve_permissions {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Some(local_meta.permissions().mode() & 0o7777)
            }
            #[cfg(not(unix))]
            {
                None
            }
        } else {
            None
        };

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let record = TransferRecord {
            id,
            bookmark_id: self.bookmark,
            direction: TransferDirection::Upload,
            state: TransferState::Running,
            local_path: local.to_path_buf(),
            remote_path: target_remote.clone(),
            total_bytes: local_size,
            transferred_bytes: 0,
            error: None,
            created_at: now,
            updated_at: now,
        };
        self.register_active(id, Arc::clone(&metrics), cancel.clone(), record);

        let result = async {
            if offset > 0
                && !prefix_matches(
                    session,
                    &target_remote,
                    local,
                    offset,
                    &cancel,
                    limiter.as_deref(),
                    None,
                )
                .await?
            {
                offset = 0;
            }
            if confirm_restart
                && offset == 0
                && (cancel.is_cancelled()
                    || !self
                        .interaction
                        .confirm_restart(local, &target_remote)
                        .await?
                    || cancel.is_cancelled())
            {
                return Err(CoreError::Cancelled);
            }
            let expected = verify
                .map(|algo| compute_local_checksum(local, algo).map(|hash| (algo, hash)))
                .transpose()?;
            let transferred = offset
                + session
                    .upload_checked(
                        local,
                        &target_remote,
                        offset,
                        mode,
                        metrics.clone(),
                        limiter,
                        cancel,
                        expected,
                    )
                    .await?;
            if transferred != local_size {
                return Err(CoreError::Protocol(format!(
                    "incomplete upload: expected {local_size} bytes, transferred {transferred}"
                )));
            }
            Ok(transferred)
        }
        .await;
        let transferred = self.track_result(id, &metrics, result)?;

        if let Some(m) = mode {
            let _ = session.chmod(&target_remote, ChmodOptions::single(m)).await;
        }
        if options.preserve_timestamps {
            if let Ok(mtime) = local_meta.modified() {
                if let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH) {
                    let _ = session
                        .set_timestamps(&target_remote, None, Some(dur.as_secs() as i64))
                        .await;
                }
            }
        }

        Ok(self.finish_record(
            id,
            TransferDirection::Upload,
            TransferState::Completed,
            local.to_path_buf(),
            target_remote,
            local_size,
            transferred,
            None,
            now,
        ))
    }

    async fn resolve_policy(
        &self,
        policy: ConflictPolicy,
        ctx: ConflictContext,
    ) -> CoreResult<ConflictResolution> {
        match policy {
            ConflictPolicy::Overwrite => Ok(ConflictResolution::Overwrite),
            ConflictPolicy::Resume => Ok(ConflictResolution::Resume),
            ConflictPolicy::Skip => Ok(ConflictResolution::Skip),
            ConflictPolicy::Rename => Ok(ConflictResolution::Rename),
            ConflictPolicy::CompareSize => {
                if ctx.local_size == ctx.remote_size {
                    Ok(ConflictResolution::Skip)
                } else {
                    Ok(ConflictResolution::Overwrite)
                }
            }
            ConflictPolicy::CompareNewer => {
                // Skip if destination is at least as new as source; caller context handles direction.
                match (ctx.local_mtime, ctx.remote_mtime) {
                    (Some(l), Some(r)) if l == r && ctx.local_size == ctx.remote_size => {
                        Ok(ConflictResolution::Skip)
                    }
                    _ => Ok(ConflictResolution::Overwrite),
                }
            }
            ConflictPolicy::Ask => self.interaction.resolve_conflict(ctx).await,
        }
    }

    fn track_result(
        &self,
        id: TransferId,
        metrics: &TransferMetrics,
        result: CoreResult<u64>,
    ) -> CoreResult<u64> {
        result.inspect_err(|err| {
            let state = if matches!(err, CoreError::Cancelled) {
                TransferState::Cancelled
            } else {
                TransferState::Failed
            };
            self.update_active_state(
                id,
                state,
                metrics.snapshot().bytes_transferred,
                Some(err.to_string()),
            );
        })
    }

    fn register_active(
        &self,
        id: TransferId,
        metrics: Arc<TransferMetrics>,
        cancel: CancellationToken,
        record: TransferRecord,
    ) {
        if let Some(store) = &self.store {
            let _ = store.upsert_transfer(&record);
        }
        let item = Arc::new(ActiveTransfer {
            source: self.source.clone(),
            metrics,
            cancel,
            record: Mutex::new(record),
        });
        let mut guard = self.active.lock().expect("active mutex poisoned");
        guard.insert(id, item);
    }

    fn update_active_state(
        &self,
        id: TransferId,
        state: TransferState,
        transferred: u64,
        error: Option<String>,
    ) {
        let updated_rec = {
            let guard = self.active.lock().expect("active mutex poisoned");
            guard.get(&id).map(|item| {
                let mut rec = item.record.lock().expect("rec mutex poisoned");
                item.metrics.set_paused(false);
                item.metrics.set_bytes_transferred(transferred);
                rec.state = state;
                rec.transferred_bytes = transferred;
                if rec.direction.is_directory() && state == TransferState::Completed {
                    rec.total_bytes = transferred;
                    item.metrics.set_total_bytes(transferred);
                }
                rec.error = error;
                rec.updated_at = Utc::now();
                rec.clone()
            })
        };
        if let (Some(store), Some(rec)) = (&self.store, updated_rec) {
            let _ = store.upsert_transfer(&rec);
        }
        // Retain failures independently until the user dismisses or retries them.
        if matches!(state, TransferState::Completed | TransferState::Cancelled) {
            let mut finished = self.finished.lock().unwrap();
            finished.push_back(id);
            if finished.len() > RECENT_RESULTS
                && let Some(old) = finished.pop_front()
            {
                self.active.lock().unwrap().remove(&old);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_record(
        &self,
        id: TransferId,
        direction: TransferDirection,
        state: TransferState,
        local_path: PathBuf,
        remote_path: RemotePath,
        total_bytes: u64,
        transferred_bytes: u64,
        error: Option<String>,
        created_at: chrono::DateTime<Utc>,
    ) -> TransferRecord {
        let rec = TransferRecord {
            id,
            bookmark_id: self.bookmark,
            direction,
            state,
            local_path,
            remote_path,
            total_bytes,
            transferred_bytes,
            error: error.clone(),
            created_at,
            updated_at: Utc::now(),
        };
        if let Some(store) = &self.store {
            let _ = store.upsert_transfer(&rec);
        }
        self.update_active_state(id, state, transferred_bytes, error);
        rec
    }
}

// A partial file can contain holes from out-of-order writes, or belong
// to a different source. Length and a matching tail cannot establish identity.
async fn prefix_matches(
    session: &dyn ProtocolSession,
    remote: &RemotePath,
    local: &Path,
    len: u64,
    cancel: &CancellationToken,
    limiter: Option<&dyn RateLimiter>,
    metadata: Option<&core_model::FileMetadata>,
) -> CoreResult<bool> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(local).await?;
    let mut buf = vec![0; 1024 * 1024];
    let mut pos = 0;
    while pos < len {
        let n = (len - pos).min(buf.len() as u64) as usize;
        if let Some(limit) = limiter {
            limit.acquire(n, cancel).await?;
        }
        let bytes = tokio::select! {
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            result = session.read_range_at(remote, pos, n, metadata) => match result {
                Ok(bytes) => bytes,
                Err(CoreError::Unsupported(_)) => return Ok(false),
                Err(e) => return Err(e),
            },
        };
        file.read_exact(&mut buf[..n]).await?;
        if bytes.as_ref() != &buf[..n] {
            return Ok(false);
        }
        pos += n as u64;
    }
    Ok(true)
}

fn resume_offset(part: &Path, size: u64) -> CoreResult<u64> {
    let len = std::fs::metadata(part)?.len();
    Ok(if len < size { len } else { 0 })
}

pub fn part_file_path(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .map(|n| format!("{}.mysftp.part", n.to_string_lossy()))
        .unwrap_or_else(|| "download.mysftp.part".into());
    dest.with_file_name(name)
}

fn checked_part_path(dest: &Path) -> CoreResult<PathBuf> {
    let part = part_file_path(dest);
    if dest.is_symlink() || part.is_symlink() {
        return Err(CoreError::InvalidPath(dest.display().to_string()));
    }
    Ok(part)
}

fn unique_local_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    for i in 1..10000 {
        let candidate_name = match &ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = path.with_file_name(candidate_name);
        if !candidate.exists() && checked_part_path(&candidate).is_ok_and(|p| !p.exists()) {
            return candidate;
        }
    }
    path.with_file_name(format!("{stem}-{}", Uuid::new_v4()))
}

async fn unique_remote_path(
    session: &dyn ProtocolSession,
    path: &RemotePath,
) -> CoreResult<RemotePath> {
    let name = path.file_name().unwrap_or("file");
    let parent = path.parent().unwrap_or_else(RemotePath::root);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (name, None),
    };
    for i in 1..10000 {
        let candidate_name = match ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = parent.join(candidate_name);
        if !session.exists(&candidate).await? {
            return Ok(candidate);
        }
    }
    Ok(parent.join(format!("{stem}-{}", Uuid::new_v4())))
}

pub fn compute_local_checksum(path: &Path, algo: ChecksumAlgo) -> CoreResult<String> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    match algo {
        ChecksumAlgo::Sha256 => {
            let mut h = Sha256::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        ChecksumAlgo::Sha1 => {
            let mut h = Sha1::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        ChecksumAlgo::Md5 => {
            let mut h = Md5::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    use core_proto::NonInteractiveHandler;

    #[test]
    #[cfg(unix)]
    fn download_avoids_linked_targets_and_existing_partial_copies() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("example.txt");
        let dangling = dir.path().join("absent");
        std::os::unix::fs::symlink(&dangling, part_file_path(&dest)).unwrap();
        assert!(checked_part_path(&dest).is_err());
        let first = unique_local_path(&dest);
        std::fs::write(part_file_path(&first), b"unfinished").unwrap();
        let second = unique_local_path(&dest);
        assert_ne!(first, second);
        std::os::unix::fs::symlink(&dangling, &second).unwrap();
        assert!(checked_part_path(&second).is_err());
        assert_ne!(unique_local_path(&dest), second);
    }

    #[test]
    fn limits_apply_across_tabs_and_busy_reductions_are_atomic() {
        let handler = Arc::new(NonInteractiveHandler::default());
        let root = TransferManager::new(3, None, handler.clone());
        let tab = root.for_connection("tab", handler);
        let held = tab.concurrency.try_acquire_many(2).unwrap();
        let next = TransferLimits {
            concurrency: 1,
            upload_bps: 4096,
            download_bps: 8192,
            verify: true,
        };
        assert!(root.configure(next).is_err());
        assert_eq!(tab.up.bytes_per_sec(), None);
        drop(held);
        root.configure(next).unwrap();
        assert_eq!(tab.limits(), next);
        assert_eq!(tab.concurrency.available_permits(), 1);
        assert_eq!(tab.down.bytes_per_sec(), Some(8192));
        assert!(
            tab.configure(TransferLimits {
                concurrency: 0,
                ..next
            })
            .is_err()
        );
    }

    #[test]
    fn shared_activity_keeps_live_jobs_and_cancels_only_the_selected_transfer() {
        let handler = Arc::new(NonInteractiveHandler::default());
        let store = Arc::new(AppStore::open_in_memory().unwrap());
        let root = TransferManager::new(4, Some(store.clone()), handler.clone());
        let id = Uuid::new_v4();
        let a = root
            .for_connection("archive", handler.clone())
            .with_bookmark(Some(id));
        let b = root.for_connection("backup", handler);
        let register = |manager: &TransferManager| {
            let cancel = CancellationToken::new();
            let id = Uuid::new_v4();
            let now = Utc::now();
            manager.register_active(
                id,
                Arc::new(TransferMetrics::new(32)),
                cancel.clone(),
                TransferRecord {
                    id,
                    bookmark_id: manager.bookmark,
                    direction: TransferDirection::Download,
                    state: TransferState::Running,
                    remote_path: RemotePath::new("/data"),
                    local_path: PathBuf::from("data"),
                    total_bytes: 32,
                    transferred_bytes: 0,
                    error: None,
                    created_at: now,
                    updated_at: now,
                },
            );
            (id, cancel)
        };
        let (first, left) = register(&a);
        let (second, right) = register(&b);
        drop(a);
        assert_eq!(root.activity(0).len(), 2);
        assert_eq!(root.active_count(), 2);
        assert!(root.retire_interrupted(first).is_err());
        assert_eq!(
            store.get_transfer(first).unwrap().unwrap().bookmark_id,
            Some(id)
        );
        root.pause(first, true);
        assert_eq!(root.snapshot(first).unwrap().0, TransferState::Paused);
        assert_eq!(root.active_count(), 2);
        assert!(!root.snapshot(second).unwrap().1.paused);
        root.pause(first, false);
        assert!(root.cancel(first));
        assert!(left.is_cancelled());
        assert!(!right.is_cancelled());
        root.update_active_state(first, TransferState::Cancelled, 16, None);
        let rows = root.activity(1);
        assert_eq!(root.active_count(), 1);
        assert_eq!(rows[0].0.as_ref(), "backup");
        assert_eq!(rows[0].1.id, second);
        assert_eq!(rows[1].0.as_ref(), "archive");
        assert_eq!(rows[1].1.bookmark_id, Some(id));
        assert_eq!(rows[0].1.bookmark_id, None);
        assert_eq!(rows[1].2.bytes_transferred, 16);
        b.update_active_state(second, TransferState::Completed, 32, None);
        assert!(root.activity(0).is_empty());
        assert_eq!(root.active_count(), 0);
        assert_eq!(root.activity(1).len(), 1);
        root.retire_interrupted(first).unwrap();
        assert!(store.get_transfer(first).unwrap().is_none());
        assert!(root.snapshot(first).is_none());
    }
}
