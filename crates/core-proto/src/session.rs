use crate::limiter::RateLimiter;
use crate::metrics::TransferMetrics;
use async_trait::async_trait;
use bytes::Bytes;
use core_model::{
    ArchiveFormat, Capabilities, ChecksumAlgo, CoreResult, FileEntry, FileKind, QuotaInfo,
    RemotePath,
};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub type ListBatch = Vec<FileEntry>;

/// Search predicate for `ProtocolSession::find`.
#[derive(Debug, Clone, Default)]
pub struct FindQuery {
    pub name_glob: Option<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub kind: Option<FileKind>,
    pub max_depth: Option<usize>,
}

/// Output captured from executing a command on the remote host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Options for POSIX `chmod`, including Cyberduck's recursive dirs/files filtering.
#[derive(Debug, Clone, Copy)]
pub struct ChmodOptions {
    pub mode: u32,
    pub recursive: bool,
    pub dirs_only: bool,
    pub files_only: bool,
}

impl ChmodOptions {
    pub fn single(mode: u32) -> Self {
        Self {
            mode,
            recursive: false,
            dirs_only: false,
            files_only: false,
        }
    }
}

/// Unified asynchronous session trait implemented by protocol engines (SFTP first, S3/WebDAV/FTPS later).
#[async_trait]
pub trait ProtocolSession: Send + Sync {
    fn capabilities(&self) -> Capabilities;

    fn is_alive(&self) -> bool;

    /// Temporary download access. The returned URL is sensitive and must not be logged.
    fn download_link(&self, _path: &RemotePath, _seconds: u32) -> CoreResult<String> {
        Err(core_model::CoreError::Unsupported(
            "signed download links".into(),
        ))
    }

    async fn home_dir(&self) -> CoreResult<RemotePath>;

    async fn canonicalize(&self, path: &RemotePath) -> CoreResult<RemotePath>;

    async fn list_stream(
        &self,
        path: &RemotePath,
        batch_size: usize,
    ) -> CoreResult<mpsc::Receiver<CoreResult<ListBatch>>>;

    async fn list(&self, path: &RemotePath) -> CoreResult<Vec<FileEntry>> {
        let mut rx = self.list_stream(path, 256).await?;
        let mut all = Vec::new();
        while let Some(batch) = rx.recv().await {
            all.extend(batch?);
        }
        Ok(all)
    }

    /// Follows symlinks.
    async fn stat(&self, path: &RemotePath) -> CoreResult<FileEntry>;

    /// Does not follow symlinks.
    async fn lstat(&self, path: &RemotePath) -> CoreResult<FileEntry>;

    async fn exists(&self, path: &RemotePath) -> CoreResult<bool>;

    async fn touch(&self, path: &RemotePath) -> CoreResult<()>;

    async fn mkdir(&self, path: &RemotePath, mode: Option<u32>) -> CoreResult<()>;

    async fn mkdir_all(&self, path: &RemotePath, mode: Option<u32>) -> CoreResult<()>;

    async fn remove_file(&self, path: &RemotePath) -> CoreResult<()>;

    async fn remove_dir(&self, path: &RemotePath) -> CoreResult<()>;

    async fn remove_recursive(&self, path: &RemotePath) -> CoreResult<u64>;

    /// Remove a listed directory without falling back to a same-named object.
    async fn remove_dir_recursive(&self, path: &RemotePath) -> CoreResult<u64> {
        self.remove_recursive(path).await
    }

    async fn rename(&self, from: &RemotePath, to: &RemotePath) -> CoreResult<()>;

    async fn symlink(&self, link_path: &RemotePath, target: &str) -> CoreResult<()>;

    async fn readlink(&self, path: &RemotePath) -> CoreResult<String>;

    async fn hardlink(&self, existing: &RemotePath, new_link: &RemotePath) -> CoreResult<()>;

    async fn chmod(&self, path: &RemotePath, opts: ChmodOptions) -> CoreResult<()>;

    async fn chown(&self, path: &RemotePath, uid: Option<u32>, gid: Option<u32>) -> CoreResult<()>;

    async fn set_timestamps(
        &self,
        path: &RemotePath,
        atime: Option<i64>,
        mtime: Option<i64>,
    ) -> CoreResult<()>;

    async fn quota(&self, path: &RemotePath) -> CoreResult<Option<QuotaInfo>>;

    async fn read_range(&self, path: &RemotePath, offset: u64, len: usize) -> CoreResult<Bytes>;

    /// Read a resume prefix from the same revision as the initial stat.
    /// File servers without revision support retain byte comparison.
    async fn read_range_at(
        &self,
        path: &RemotePath,
        offset: u64,
        len: usize,
        _metadata: Option<&core_model::FileMetadata>,
    ) -> CoreResult<Bytes> {
        self.read_range(path, offset, len).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_to_file(
        &self,
        remote: &RemotePath,
        local: &Path,
        offset: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64>;

    /// Continue from the same stat snapshot used to validate the partial file.
    #[allow(clippy::too_many_arguments)]
    async fn download_to_file_at(
        &self,
        remote: &RemotePath,
        local: &Path,
        offset: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
        _metadata: &core_model::FileMetadata,
    ) -> CoreResult<u64> {
        self.download_to_file(remote, local, offset, metrics, limiter, cancel)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_from_file(
        &self,
        local: &Path,
        remote: &RemotePath,
        offset: u64,
        mode: Option<u32>,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64>;

    /// Protocols with a staged replacement must verify the staging file before publishing.
    #[allow(clippy::too_many_arguments)]
    async fn upload_checked(
        &self,
        local: &Path,
        remote: &RemotePath,
        offset: u64,
        mode: Option<u32>,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
        expected: Option<(ChecksumAlgo, String)>,
    ) -> CoreResult<u64> {
        let sent = self
            .upload_from_file(local, remote, offset, mode, metrics, limiter, cancel)
            .await?;
        self.verify_upload(remote, expected).await?;
        Ok(sent)
    }

    async fn verify_upload(
        &self,
        path: &RemotePath,
        expected: Option<(ChecksumAlgo, String)>,
    ) -> CoreResult<()> {
        if let Some((algo, expected)) = expected {
            let actual = self.checksum(path, algo).await?;
            if actual != expected {
                return Err(core_model::CoreError::Protocol(format!(
                    "upload checksum mismatch ({algo:?}): expected {expected}, got {actual}"
                )));
            }
        }
        Ok(())
    }

    async fn server_copy(
        &self,
        src: &RemotePath,
        dst: &RemotePath,
        recursive: bool,
    ) -> CoreResult<()>;

    async fn compress(
        &self,
        sources: &[RemotePath],
        archive: &RemotePath,
        format: ArchiveFormat,
    ) -> CoreResult<()>;

    async fn uncompress(&self, archive: &RemotePath, dest_dir: &RemotePath) -> CoreResult<()>;

    async fn checksum(&self, path: &RemotePath, algo: ChecksumAlgo) -> CoreResult<String>;

    async fn find(&self, root: &RemotePath, query: &FindQuery) -> CoreResult<Vec<FileEntry>>;

    async fn exec_command(&self, cmd: &str) -> CoreResult<CommandOutput>;

    fn open_terminal_args(&self, path: &RemotePath) -> Vec<String>;
}
