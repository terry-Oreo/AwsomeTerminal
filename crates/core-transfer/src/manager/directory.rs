use super::*;
use futures::{StreamExt, stream::FuturesUnordered};
use tokio::sync::mpsc;

impl QueuedFile<'_> {
    pub(super) async fn run_directory(
        &self,
        session: &dyn ProtocolSession,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
    ) -> CoreResult<TransferRecord> {
        self.manager
            .update_active_state(self.id, TransferState::Running, 0, None);
        // Only the selected root is durable. A retry walks it again, including
        // subtrees that had not yet been enumerated when the app exited.
        let mut children = self
            .manager
            .for_connection(&self.manager.source, self.manager.interaction.clone());
        children.store = None;
        let progress = self
            .manager
            .active
            .lock()
            .unwrap()
            .get(&self.id)
            .ok_or(CoreError::Cancelled)?
            .metrics
            .clone();
        children.folder_progress = Some(progress.clone());
        if self.direction.is_download() {
            children
                .download_dir(
                    session,
                    &self.remote,
                    &self.local,
                    options,
                    limiter,
                    self.cancel.clone(),
                )
                .await?;
        } else {
            children
                .upload_dir(
                    session,
                    &self.local,
                    &self.remote,
                    options,
                    limiter,
                    self.cancel.clone(),
                )
                .await?;
        }
        let bytes = progress.snapshot().bytes_transferred;
        Ok(self.manager.finish_record(
            self.id,
            self.direction,
            TransferState::Completed,
            self.local.clone(),
            self.remote.clone(),
            bytes,
            bytes,
            None,
            Utc::now(),
        ))
    }
}

impl TransferManager {
    pub fn queue_download_dir(
        &self,
        local: &Path,
        remote: &RemotePath,
        cancel: CancellationToken,
    ) -> QueuedFile<'_> {
        self.queue_file(TransferDirection::DownloadDirectory, local, remote, cancel)
    }

    pub fn queue_upload_dir(
        &self,
        local: &Path,
        remote: &RemotePath,
        cancel: CancellationToken,
    ) -> QueuedFile<'_> {
        self.queue_file(TransferDirection::UploadDirectory, local, remote, cancel)
    }

    /// Poll a bounded number of jobs in the caller's conflict decision scope.
    /// After Cancel, drain already-started jobs before releasing path reservations.
    pub async fn run_batch<T>(
        &self,
        jobs: Vec<impl Future<Output = CoreResult<T>>>,
    ) -> (Vec<T>, Option<CoreError>) {
        let mut pending = jobs.into_iter();
        let mut active = FuturesUnordered::new();
        active.extend(pending.by_ref().take(self.limits().concurrency));
        let mut done = Vec::new();
        let mut error = None;
        while let Some(result) = active.next().await {
            match result {
                Ok(value) => done.push(value),
                Err(err) if !matches!(error, Some(CoreError::Cancelled)) => error = Some(err),
                Err(_) => {}
            }
            if !matches!(error, Some(CoreError::Cancelled))
                && let Some(job) = pending.next()
            {
                active.push(job);
            }
        }
        (done, error)
    }

    async fn run_children(
        &self,
        mut rx: mpsc::Receiver<QueuedFile<'_>>,
        session: &dyn ProtocolSession,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
    ) -> CoreResult<Vec<TransferRecord>> {
        let limit = self.limits().concurrency;
        let mut jobs = FuturesUnordered::new();
        let mut records = Vec::new();
        let mut error = None;
        let mut scanning = true;
        while scanning || !jobs.is_empty() {
            tokio::select! {
                next = rx.recv(), if scanning && jobs.len() < limit => match next {
                    Some(job) => {
                        let limit = limiter.clone();
                        jobs.push(async move { job.run_file(session, options, limit).await });
                    }
                    None => scanning = false,
                },
                Some(result) = jobs.next(), if !jobs.is_empty() => match result {
                    Ok(record) => {
                        // The GUI retains one folder summary. Only direct API
                        // callers request a complete list of file results.
                        if let Some(progress) = &self.folder_progress {
                            progress.add_bytes(record.transferred_bytes);
                            progress.inc_files_completed();
                        } else {
                            records.push(record);
                        }
                    },
                    Err(e) if error.is_none() => {
                        // Stop feeding new jobs after a failure. Already-open files
                        // must settle (and clean up their staging paths) first.
                        error = Some(e);
                        scanning = false;
                        rx.close();
                    }
                    Err(_) => {}
                }
            }
        }
        error.map_or(Ok(records), Err)
    }

    pub async fn download_dir(
        &self,
        session: &dyn ProtocolSession,
        remote_dir: &RemotePath,
        local_dir: &Path,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<Vec<TransferRecord>> {
        if local_dir.is_symlink() {
            return Err(CoreError::InvalidPath(local_dir.display().to_string()));
        }
        tokio::fs::create_dir_all(local_dir).await?;
        let (tx, rx) = mpsc::channel(self.limits().concurrency);
        let scan = async move {
            let mut stack = vec![(remote_dir.clone(), local_dir.to_path_buf())];
            while let Some((r_dir, l_dir)) = stack.pop() {
                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let mut names = std::collections::HashSet::new();
                let mut entries = session.list_stream(&r_dir, 128).await?;
                while let Some(batch) = tokio::select! {
                    _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                    result = entries.recv() => result,
                } {
                    for entry in batch? {
                        if Path::new(&entry.name).file_name().and_then(|n| n.to_str())
                            != Some(&entry.name)
                            || !names.insert(entry.name.to_lowercase())
                            || !names.insert(format!("{}.mysftp.part", entry.name.to_lowercase()))
                        {
                            return Err(CoreError::InvalidPath(entry.name));
                        }
                        let child = l_dir.join(&entry.name);
                        if child.is_symlink() || part_file_path(&child).is_symlink() {
                            return Err(CoreError::InvalidPath(child.display().to_string()));
                        }
                        if entry.is_dir_or_link_to_dir() {
                            tokio::fs::create_dir_all(&child).await?;
                            stack.push((entry.path, child));
                        } else if matches!(entry.kind, FileKind::File | FileKind::Symlink) {
                            tx.send(self.queue_download(&child, &entry.path, cancel.clone()))
                                .await
                                .map_err(|_| CoreError::Cancelled)?;
                        }
                    }
                }
            }
            Ok(())
        };
        let (scan, files) = tokio::join!(scan, self.run_children(rx, session, options, limiter));
        let files = files?;
        scan?;
        Ok(files)
    }

    pub async fn upload_dir(
        &self,
        session: &dyn ProtocolSession,
        local_dir: &Path,
        remote_dir: &RemotePath,
        options: &TransferOptions,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<Vec<TransferRecord>> {
        if local_dir.is_symlink() || !local_dir.is_dir() {
            return Err(CoreError::InvalidPath(local_dir.display().to_string()));
        }
        session.mkdir_all(remote_dir, None).await?;
        let (tx, rx) = mpsc::channel(self.limits().concurrency);
        let scan = async move {
            let mut stack = vec![(local_dir.to_path_buf(), remote_dir.clone())];
            while let Some((l_dir, r_dir)) = stack.pop() {
                let mut entries = tokio::fs::read_dir(&l_dir).await?;
                while let Some(item) = entries.next_entry().await? {
                    if cancel.is_cancelled() {
                        return Err(CoreError::Cancelled);
                    }
                    let name = item
                        .file_name()
                        .into_string()
                        .map_err(|_| CoreError::InvalidPath(item.path().display().to_string()))?;
                    let l_path = item.path();
                    let r_path = r_dir.join(name);
                    let ft = item.file_type().await?;
                    if ft.is_dir() {
                        session.mkdir_all(&r_path, None).await?;
                        stack.push((l_path, r_path));
                    } else if ft.is_file() {
                        tx.send(self.queue_upload(&l_path, &r_path, cancel.clone()))
                            .await
                            .map_err(|_| CoreError::Cancelled)?;
                    }
                }
            }
            Ok(())
        };
        let (scan, files) = tokio::join!(scan, self.run_children(rx, session, options, limiter));
        let files = files?;
        scan?;
        Ok(files)
    }
}
