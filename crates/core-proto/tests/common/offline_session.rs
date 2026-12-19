#![allow(unused_variables)]
use async_trait::async_trait;
use bytes::Bytes;
use core_model::*;
use core_proto::*;
use std::{path::Path, sync::Arc};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
/// A fixed six-byte file. Writing "fail" or "failed" simulates a disconnect.
pub struct Fake;
fn entry(path: RemotePath, kind: FileKind) -> FileEntry {
    FileEntry {
        name: "report".into(),
        path,
        kind,
        resolved_kind: None,
        metadata: FileMetadata {
            size: Some(6),
            mtime: Some(std::time::SystemTime::UNIX_EPOCH.into()),
            ..Default::default()
        },
    }
}
#[async_trait]
impl ProtocolSession for Fake {
    fn capabilities(&self) -> Capabilities {
        unimplemented!()
    }
    fn is_alive(&self) -> bool {
        unimplemented!()
    }
    async fn home_dir(&self) -> CoreResult<RemotePath> {
        unimplemented!()
    }
    async fn canonicalize(&self, path: &RemotePath) -> CoreResult<RemotePath> {
        unimplemented!()
    }
    async fn list_stream(
        &self,
        path: &RemotePath,
        batch_size: usize,
    ) -> CoreResult<mpsc::Receiver<CoreResult<ListBatch>>> {
        let (tx, rx) = mpsc::channel(1);
        tx.send(Ok(vec![entry(
            if path.as_str() == "wrong" {
                RemotePath::new("/unrelated/report")
            } else if path.as_str() == "prefix" {
                RemotePath::new("/prefix/report")
            } else {
                path.join("report")
            },
            FileKind::File,
        )]))
        .await
        .unwrap();
        Ok(rx)
    }
    async fn stat(&self, path: &RemotePath) -> CoreResult<FileEntry> {
        Ok(entry(
            path.clone(),
            if path.file_name() != Some("report") {
                FileKind::Directory
            } else {
                FileKind::File
            },
        ))
    }
    async fn lstat(&self, path: &RemotePath) -> CoreResult<FileEntry> {
        self.stat(path).await
    }
    async fn exists(&self, path: &RemotePath) -> CoreResult<bool> {
        Ok(true)
    }
    async fn touch(&self, path: &RemotePath) -> CoreResult<()> {
        unimplemented!()
    }
    async fn mkdir(&self, path: &RemotePath, mode: Option<u32>) -> CoreResult<()> {
        unimplemented!()
    }
    async fn mkdir_all(&self, path: &RemotePath, mode: Option<u32>) -> CoreResult<()> {
        unimplemented!()
    }
    async fn remove_file(&self, path: &RemotePath) -> CoreResult<()> {
        unimplemented!()
    }
    async fn remove_dir(&self, path: &RemotePath) -> CoreResult<()> {
        unimplemented!()
    }
    async fn remove_recursive(&self, path: &RemotePath) -> CoreResult<u64> {
        unimplemented!()
    }
    async fn rename(&self, from: &RemotePath, to: &RemotePath) -> CoreResult<()> {
        unimplemented!()
    }
    async fn symlink(&self, link_path: &RemotePath, target: &str) -> CoreResult<()> {
        unimplemented!()
    }
    async fn readlink(&self, path: &RemotePath) -> CoreResult<String> {
        unimplemented!()
    }
    async fn hardlink(&self, existing: &RemotePath, new_link: &RemotePath) -> CoreResult<()> {
        unimplemented!()
    }
    async fn chmod(&self, path: &RemotePath, opts: ChmodOptions) -> CoreResult<()> {
        unimplemented!()
    }
    async fn chown(&self, path: &RemotePath, uid: Option<u32>, gid: Option<u32>) -> CoreResult<()> {
        unimplemented!()
    }
    async fn set_timestamps(
        &self,
        path: &RemotePath,
        atime: Option<i64>,
        mtime: Option<i64>,
    ) -> CoreResult<()> {
        unimplemented!()
    }
    async fn quota(&self, path: &RemotePath) -> CoreResult<Option<QuotaInfo>> {
        unimplemented!()
    }
    async fn read_range(&self, path: &RemotePath, offset: u64, len: usize) -> CoreResult<Bytes> {
        Ok(Bytes::copy_from_slice(&b"abcdef"[offset as usize..][..len]))
    }
    async fn download_to_file(
        &self,
        remote: &RemotePath,
        local: &Path,
        offset: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64> {
        use std::io::{Seek, Write};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(offset == 0)
            .open(local)?;
        f.seek(std::io::SeekFrom::Start(offset))?;
        f.write_all(&b"abcdef"[offset as usize..])?;
        Ok(6 - offset)
    }
    async fn upload_from_file(
        &self,
        local: &Path,
        remote: &RemotePath,
        offset: u64,
        mode: Option<u32>,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64> {
        if matches!(std::fs::read(local)?.as_slice(), b"fail" | b"failed") {
            return Err(CoreError::Disconnected("offline".into()));
        }
        Ok(std::fs::metadata(local)?.len() - offset)
    }
    async fn server_copy(
        &self,
        src: &RemotePath,
        dst: &RemotePath,
        recursive: bool,
    ) -> CoreResult<()> {
        unimplemented!()
    }
    async fn compress(
        &self,
        sources: &[RemotePath],
        archive: &RemotePath,
        format: ArchiveFormat,
    ) -> CoreResult<()> {
        unimplemented!()
    }
    async fn uncompress(&self, archive: &RemotePath, dest_dir: &RemotePath) -> CoreResult<()> {
        unimplemented!()
    }
    async fn checksum(&self, path: &RemotePath, algo: ChecksumAlgo) -> CoreResult<String> {
        Err(CoreError::Unsupported("test error".to_string()))
    }
    async fn find(&self, root: &RemotePath, query: &FindQuery) -> CoreResult<Vec<FileEntry>> {
        unimplemented!()
    }
    async fn exec_command(&self, cmd: &str) -> CoreResult<CommandOutput> {
        unimplemented!()
    }
    fn open_terminal_args(&self, path: &RemotePath) -> Vec<String> {
        unimplemented!()
    }
}
