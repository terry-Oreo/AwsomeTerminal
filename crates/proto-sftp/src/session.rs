use crate::error_map::map_sftp_error;
use crate::remote_ops::{
    attrs_to_metadata, build_entry, checksum_exec, chmod_sftp, compress_exec, file_type_to_kind,
    find_sftp_walk, mkdir_all_remote, quota_df_fallback, remove_recursive_sftp, server_copy_exec,
    stat_entry, uncompress_exec,
};
use crate::transfer_io::{TransferTuning, pipelined_download, pipelined_upload, read_remote_range};
use crate::transport::SshConnection;
use async_trait::async_trait;
use bytes::Bytes;
use core_model::{
    ArchiveFormat, Capabilities, ChecksumAlgo, CoreError, CoreResult, FileEntry, FileKind,
    QuotaInfo, RemotePath,
};
use core_proto::{
    ChmodOptions, CommandOutput, FindQuery, ListBatch, ProtocolSession, RateLimiter,
    TransferMetrics,
};
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::extensions;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy)]
struct ServerExtensions {
    posix_rename: bool,
    hardlink: bool,
    statvfs: bool,
    fsync: bool,
    expand_path: bool,
    limits: Limits,
}

/// Live SFTP session wrapping a shared `SshConnection` and a `RawSftpSession`.
pub struct SftpSessionHandle {
    conn: Option<Arc<SshConnection>>,
    serial: tokio::sync::Mutex<()>,
    raw: Arc<RawSftpSession>,
    exts: ServerExtensions,
    caps: Capabilities,
}

impl SftpSessionHandle {
    /// Opens an SFTP channel over `conn`, negotiates extensions, and queries server limits.
    pub async fn open(conn: Arc<SshConnection>) -> CoreResult<Self> {
        let (mut raw, version) = conn.open_sftp_raw().await?;
        let has_ext =
            |name: &str, ver: &str| version.extensions.get(name).is_some_and(|v| v == ver);

        let posix_rename = has_ext(extensions::POSIX_RENAME, "1");
        let hardlink = has_ext(extensions::HARDLINK, "1");
        let statvfs = has_ext(extensions::STATVFS, "2");
        let fsync = has_ext(extensions::FSYNC, "1");
        let expand_path = has_ext(extensions::EXPAND_PATH, "1");

        let limits = if has_ext(extensions::LIMITS, "1") {
            match raw.limits().await {
                Ok(ext) => {
                    let lim: Limits = ext.into();
                    raw.set_limits(lim);
                    lim
                }
                Err(_) => Limits::default(),
            }
        } else {
            Limits::default()
        };

        let mut caps = Capabilities::LIST
            | Capabilities::READ
            | Capabilities::WRITE
            | Capabilities::RESUME
            | Capabilities::UPLOAD_RESUME
            | Capabilities::POSIX_PERMS
            | Capabilities::CHOWN
            | Capabilities::TIMESTAMPS
            | Capabilities::SYMLINK
            | Capabilities::FIND
            | Capabilities::REMOTE_EXEC
            | Capabilities::SERVER_COPY
            | Capabilities::ARCHIVE
            | Capabilities::CHECKSUM
            | Capabilities::QUOTA;

        if posix_rename {
            caps |= Capabilities::POSIX_RENAME;
        }
        if hardlink {
            caps |= Capabilities::HARDLINK;
        }
        if fsync {
            caps |= Capabilities::FSYNC;
        }

        Ok(Self {
            conn: Some(conn),
            serial: Default::default(),
            raw: Arc::new(raw),
            exts: ServerExtensions {
                posix_rename,
                hardlink,
                statvfs,
                fsync,
                expand_path,
                limits,
            },
            caps,
        })
    }

    pub(crate) async fn stdio(cmd: tokio::process::Command) -> CoreResult<Self> {
        let raw = RawSftpSession::new(crate::transport::ProxyCommandStream::stdio(cmd)?);
        raw.set_timeout(60);
        raw.init().await.map_err(map_sftp_error)?;
        Ok(Self {
            conn: None,
            serial: Default::default(),
            raw: Arc::new(raw),
            exts: ServerExtensions {
                posix_rename: false,
                hardlink: false,
                statvfs: false,
                fsync: false,
                expand_path: false,
                limits: Limits::default(),
            },
            caps: Capabilities::LIST
                | Capabilities::READ
                | Capabilities::WRITE
                | Capabilities::FIND,
        })
    }

    pub fn connection(&self) -> CoreResult<&Arc<SshConnection>> {
        self.conn
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("SSH command channel unavailable".into()))
    }

    fn tuning(&self) -> TransferTuning {
        TransferTuning {
            pipeline_depth: self.conn.as_ref().map_or(1, |c| c.config.pipeline_depth),
            chunk_size: self.conn.as_ref().map_or(32768, |c| c.config.chunk_size),
            supports_fsync: self.exts.fsync,
            limits: self.exts.limits,
        }
    }

    pub(crate) async fn publish_replacement(
        &self,
        staged: &RemotePath,
        target: &RemotePath,
    ) -> CoreResult<()> {
        if self.exts.posix_rename {
            return self
                .raw
                .posix_rename(staged.as_str(), target.as_str())
                .await
                .map(|_| ())
                .map_err(map_sftp_error);
        }

        // SFTP v3 rename cannot replace a file. Retain a recoverable copy
        // through the entire non-atomic publication, including stdio backends.
        let backup = RemotePath::new(format!("{}.backup", staged.as_str()));
        self.rename(target, &backup).await.map_err(|e| {
            CoreError::Protocol(format!("Could not move {target} to backup {backup}: {e}"))
        })?;
        if let Err(error) = self.rename(staged, target).await {
            if !matches!(self.exists(target).await, Ok(false))
                || self.rename(&backup, target).await.is_err()
            {
                return Err(CoreError::Protocol(format!(
                    "Could not publish {target}. Check the original at {backup}: {error}"
                )));
            }
            return Err(error);
        }
        self.remove_file(&backup).await.map_err(|error| {
            CoreError::Protocol(format!(
                "Published {target}, but could not remove backup {backup}: {error}"
            ))
        })
    }

    /// Opens a dedicated multiplexed SFTP channel for bulk transfer when the server allows it,
    /// falling back to `self.raw` if channel opening fails.
    async fn open_transfer_channel(&self) -> (Arc<RawSftpSession>, bool) {
        let Some(conn) = &self.conn else {
            return (self.raw.clone(), false);
        };
        match conn.open_sftp_raw().await {
            Ok((raw, _)) => (Arc::new(raw), true),
            Err(_) => (Arc::clone(&self.raw), false),
        }
    }
}

#[async_trait]
impl ProtocolSession for SftpSessionHandle {
    fn capabilities(&self) -> Capabilities {
        self.caps
    }

    fn is_alive(&self) -> bool {
        self.conn.as_ref().is_none_or(|c| c.is_alive())
    }

    async fn home_dir(&self) -> CoreResult<RemotePath> {
        self.canonicalize(&RemotePath::new(".")).await
    }

    async fn canonicalize(&self, path: &RemotePath) -> CoreResult<RemotePath> {
        if self.exts.expand_path && path.as_str().starts_with('~') {
            let payload: Result<Vec<u8>, _> = russh_sftp::extensions::ExpandPathExtension {
                path: path.as_str().to_string(),
            }
            .try_into();
            if let Ok(bytes) = payload {
                if let Ok(russh_sftp::protocol::Packet::Name(name)) =
                    self.raw.extended(extensions::EXPAND_PATH, bytes).await
                {
                    if let Some(first) = name.files.first() {
                        return Ok(RemotePath::new(&first.filename));
                    }
                }
            }
        }

        let name = self
            .raw
            .realpath(path.as_str())
            .await
            .map_err(map_sftp_error)?;
        let first = name
            .files
            .first()
            .ok_or_else(|| CoreError::Protocol("realpath returned empty list".into()))?;
        Ok(RemotePath::new(&first.filename))
    }

    async fn list_stream(
        &self,
        path: &RemotePath,
        batch_size: usize,
    ) -> CoreResult<mpsc::Receiver<CoreResult<ListBatch>>> {
        let batch_size = batch_size.max(1);
        let handle = self
            .raw
            .opendir(path.as_str())
            .await
            .map_err(map_sftp_error)?
            .handle;

        let (tx, rx) = mpsc::channel(8);
        let raw = Arc::clone(&self.raw);
        let base_path = path.clone();
        let follow_links = self.conn.as_ref().is_some_and(|c| c.config.follow_symlinks);

        tokio::spawn(async move {
            let mut buf = Vec::with_capacity(batch_size);
            let mut err_to_send: Option<CoreError> = None;

            loop {
                match raw.readdir(handle.clone()).await {
                    Ok(name) => {
                        for f in name.files {
                            if f.filename == "." || f.filename == ".." {
                                continue;
                            }
                            let entry_path = base_path.join(&f.filename);
                            let kind = file_type_to_kind(f.attrs.file_type());
                            let (symlink_target, resolved_kind) = if kind == FileKind::Symlink {
                                let target =
                                    raw.readlink(entry_path.as_str()).await.ok().and_then(|n| {
                                        n.files.into_iter().next().map(|x| x.filename)
                                    });
                                let rkind = if follow_links {
                                    raw.stat(entry_path.as_str())
                                        .await
                                        .ok()
                                        .map(|a| file_type_to_kind(a.attrs.file_type()))
                                } else {
                                    None
                                };
                                (target, rkind)
                            } else {
                                (None, None)
                            };

                            buf.push(build_entry(
                                entry_path,
                                f.filename,
                                &f.attrs,
                                symlink_target,
                                resolved_kind,
                            ));
                            if buf.len() >= batch_size {
                                let batch =
                                    std::mem::replace(&mut buf, Vec::with_capacity(batch_size));
                                if tx.send(Ok(batch)).await.is_err() {
                                    let _ = raw.close(handle).await;
                                    return;
                                }
                            }
                        }
                    }
                    Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                    Err(e) => {
                        err_to_send = Some(map_sftp_error(e));
                        break;
                    }
                }
            }

            let _ = raw.close(handle).await;
            if !buf.is_empty() {
                let _ = tx.send(Ok(buf)).await;
            }
            if let Some(err) = err_to_send {
                let _ = tx.send(Err(err)).await;
            }
        });

        Ok(rx)
    }

    async fn stat(&self, path: &RemotePath) -> CoreResult<FileEntry> {
        stat_entry(&self.raw, path, true).await
    }

    async fn lstat(&self, path: &RemotePath) -> CoreResult<FileEntry> {
        stat_entry(&self.raw, path, false).await
    }

    async fn exists(&self, path: &RemotePath) -> CoreResult<bool> {
        match self.raw.lstat(path.as_str()).await {
            Ok(_) => Ok(true),
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(false),
            Err(e) => Err(map_sftp_error(e)),
        }
    }

    async fn touch(&self, path: &RemotePath) -> CoreResult<()> {
        let handle = self
            .raw
            .open(
                path.as_str(),
                OpenFlags::WRITE | OpenFlags::CREATE,
                FileAttributes::default(),
            )
            .await
            .map_err(map_sftp_error)?
            .handle;
        self.raw.close(handle).await.map_err(map_sftp_error)?;
        Ok(())
    }

    async fn mkdir(&self, path: &RemotePath, mode: Option<u32>) -> CoreResult<()> {
        let mut attrs = FileAttributes::default();
        if let Some(m) = mode {
            attrs.permissions = Some(m & 0o7777);
        }
        self.raw
            .mkdir(path.as_str(), attrs)
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn mkdir_all(&self, path: &RemotePath, mode: Option<u32>) -> CoreResult<()> {
        mkdir_all_remote(&self.raw, path, mode).await
    }

    async fn remove_file(&self, path: &RemotePath) -> CoreResult<()> {
        self.raw
            .remove(path.as_str())
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn remove_dir(&self, path: &RemotePath) -> CoreResult<()> {
        self.raw
            .rmdir(path.as_str())
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn remove_recursive(&self, path: &RemotePath) -> CoreResult<u64> {
        remove_recursive_sftp(&self.raw, path).await
    }

    async fn rename(&self, from: &RemotePath, to: &RemotePath) -> CoreResult<()> {
        if self.exts.posix_rename {
            match self.raw.posix_rename(from.as_str(), to.as_str()).await {
                Ok(_) => return Ok(()),
                Err(SftpError::Status(s)) if s.status_code == StatusCode::OpUnsupported => {}
                Err(e) => return Err(map_sftp_error(e)),
            }
        }
        self.raw
            .rename(from.as_str(), to.as_str())
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn symlink(&self, link_path: &RemotePath, target: &str) -> CoreResult<()> {
        self.raw
            .symlink(link_path.as_str(), target)
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn readlink(&self, path: &RemotePath) -> CoreResult<String> {
        let name = self
            .raw
            .readlink(path.as_str())
            .await
            .map_err(map_sftp_error)?;
        name.files
            .into_iter()
            .next()
            .map(|f| f.filename)
            .ok_or_else(|| CoreError::Protocol("readlink returned empty response".into()))
    }

    async fn hardlink(&self, existing: &RemotePath, new_link: &RemotePath) -> CoreResult<()> {
        if !self.exts.hardlink {
            return Err(CoreError::Unsupported(
                "server does not support hardlink@openssh.com".into(),
            ));
        }
        self.raw
            .hardlink(existing.as_str(), new_link.as_str())
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn chmod(&self, path: &RemotePath, opts: ChmodOptions) -> CoreResult<()> {
        chmod_sftp(&self.raw, path, opts).await
    }

    async fn chown(&self, path: &RemotePath, uid: Option<u32>, gid: Option<u32>) -> CoreResult<()> {
        let current = self
            .raw
            .lstat(path.as_str())
            .await
            .map_err(map_sftp_error)?;
        let target_uid = uid.or(current.attrs.uid);
        let target_gid = gid.or(current.attrs.gid);
        let attrs = FileAttributes {
            uid: target_uid,
            gid: target_gid,
            ..Default::default()
        };
        self.raw
            .setstat(path.as_str(), attrs)
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn set_timestamps(
        &self,
        path: &RemotePath,
        atime: Option<i64>,
        mtime: Option<i64>,
    ) -> CoreResult<()> {
        let current = self
            .raw
            .lstat(path.as_str())
            .await
            .map_err(map_sftp_error)?;
        let now_u32 = chrono::Utc::now().timestamp().max(0) as u32;
        let target_atime = atime
            .map(|v| v.max(0) as u32)
            .or(current.attrs.atime)
            .unwrap_or(now_u32);
        let target_mtime = mtime
            .map(|v| v.max(0) as u32)
            .or(current.attrs.mtime)
            .unwrap_or(now_u32);
        let attrs = FileAttributes {
            atime: Some(target_atime),
            mtime: Some(target_mtime),
            ..Default::default()
        };
        self.raw
            .setstat(path.as_str(), attrs)
            .await
            .map_err(map_sftp_error)?;
        Ok(())
    }

    async fn quota(&self, path: &RemotePath) -> CoreResult<Option<QuotaInfo>> {
        if self.exts.statvfs {
            if let Ok(vfs) = self.raw.statvfs(path.as_str()).await {
                let unit = if vfs.fragment_size > 0 {
                    vfs.fragment_size
                } else {
                    vfs.block_size
                };
                let total_bytes = vfs.blocks.saturating_mul(unit);
                let free_bytes = vfs.blocks_free.saturating_mul(unit);
                let available_bytes = vfs.blocks_avail.saturating_mul(unit);
                let used_bytes = total_bytes.saturating_sub(free_bytes);
                return Ok(Some(QuotaInfo {
                    total_bytes,
                    available_bytes,
                    used_bytes,
                    total_inodes: Some(vfs.inodes),
                    available_inodes: Some(vfs.inodes_avail),
                }));
            }
        }
        quota_df_fallback(self.connection()?, path).await
    }

    async fn read_range(&self, path: &RemotePath, offset: u64, len: usize) -> CoreResult<Bytes> {
        read_remote_range(&self.raw, path, offset, len).await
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
        let _guard = if self.conn.is_none() {
            Some(self.serial.lock().await)
        } else {
            None
        };
        let (chan, dedicated) = self.open_transfer_channel().await;
        let res = pipelined_download(
            chan.clone(),
            remote,
            local,
            offset,
            self.tuning(),
            metrics,
            limiter,
            cancel,
        )
        .await;
        if dedicated {
            let _ = chan.close_session();
        }
        res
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
        self.upload_checked(local, remote, offset, mode, metrics, limiter, cancel, None)
            .await
    }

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
        let _guard = if self.conn.is_none() {
            Some(self.serial.lock().await)
        } else {
            None
        };
        metrics.wait_ready(&cancel).await?;
        let source = local.metadata()?;
        let size = source.len();
        let planned = metrics.snapshot().total_bytes;
        if planned != 0 && planned != size {
            return Err(CoreError::Protocol(format!(
                "upload source size changed: {}",
                local.display()
            )));
        }
        if offset > size {
            return Err(CoreError::Protocol(
                "upload resume offset exceeds local size".into(),
            ));
        }
        let original = match self.lstat(remote).await {
            Ok(entry) if !entry.is_file() => {
                return Err(CoreError::InvalidPath(remote.to_string()));
            }
            Ok(entry) => Some(entry.metadata),
            Err(CoreError::NotFound(_)) if offset == 0 => None,
            Err(err) => return Err(err),
        };
        let dest = if original.is_some() {
            let parent = remote
                .parent()
                .ok_or_else(|| CoreError::InvalidPath(remote.to_string()))?;
            parent.join(format!(
                ".oreoterm-{}.part",
                core_model::TransferId::new_v4()
            ))
        } else {
            remote.clone()
        };
        let res = async {
            // Keep the verified prefix intact. Restricted SFTP accounts without
            // server-side copy restart from byte zero on the private staging path.
            let mut start = 0;
            if offset > 0 && remote.is_absolute() {
                if self.server_copy(remote, &dest, false).await.is_ok()
                    && self.lstat(&dest).await?.metadata.size == Some(offset)
                {
                    start = offset;
                } else if self.exists(&dest).await? {
                    self.remove_file(&dest).await?;
                }
            }
            let (chan, dedicated) = self.open_transfer_channel().await;
            let sent = pipelined_upload(
                chan.clone(),
                local,
                &dest,
                start,
                if original.is_some() {
                    Some(0o600)
                } else {
                    mode
                },
                self.tuning(),
                metrics,
                limiter,
                cancel.clone(),
            )
            .await;
            if dedicated {
                let _ = chan.close_session();
            }
            if start + sent? != size {
                return Err(CoreError::Protocol(format!(
                    "incomplete SFTP upload: {remote}"
                )));
            }
            self.verify_upload(&dest, expected).await?;
            if let Some(before) = &original {
                let staged = self.lstat(&dest).await?;
                if !staged.is_file() || staged.metadata.size != Some(size) {
                    return Err(CoreError::Protocol(format!(
                        "invalid staged upload: {dest}"
                    )));
                }
                if self.caps.contains(Capabilities::POSIX_PERMS)
                    && let Some(bits) = mode.or_else(|| before.permissions.map(|p| p.rwx_bits()))
                {
                    self.chmod(&dest, ChmodOptions::single(bits)).await?;
                }
                let current = self.lstat(remote).await?;
                if !current.is_file()
                    || current.metadata.size != before.size
                    || current.metadata.mtime != before.mtime
                {
                    return Err(CoreError::Protocol(format!(
                        "destination changed during upload: {remote}"
                    )));
                }
                let latest = local.metadata()?;
                if latest.len() != size || latest.modified().ok() != source.modified().ok() {
                    return Err(CoreError::Protocol(format!(
                        "source changed during upload: {}",
                        local.display()
                    )));
                }
                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                self.publish_replacement(&dest, remote).await?;
            }
            Ok(size - offset)
        }
        .await;
        if res.is_err() && original.is_some() {
            let _ = self.remove_file(&dest).await;
        }
        res
    }

    async fn server_copy(
        &self,
        src: &RemotePath,
        dst: &RemotePath,
        recursive: bool,
    ) -> CoreResult<()> {
        server_copy_exec(self.connection()?, src, dst, recursive).await
    }

    async fn compress(
        &self,
        sources: &[RemotePath],
        archive: &RemotePath,
        format: ArchiveFormat,
    ) -> CoreResult<()> {
        compress_exec(self.connection()?, sources, archive, format).await
    }

    async fn uncompress(&self, archive: &RemotePath, dest_dir: &RemotePath) -> CoreResult<()> {
        uncompress_exec(self.connection()?, archive, dest_dir).await
    }

    async fn checksum(&self, path: &RemotePath, algo: ChecksumAlgo) -> CoreResult<String> {
        if self.conn.is_none() && algo == ChecksumAlgo::Sha256 {
            use sha2::{Digest, Sha256};
            let mut digest = Sha256::new();
            let mut offset = 0;
            loop {
                let chunk = self.read_range(path, offset, 1024 * 1024).await?;
                if chunk.is_empty() {
                    break;
                }
                offset += chunk.len() as u64;
                digest.update(chunk);
            }
            return Ok(hex::encode(digest.finalize()));
        }
        checksum_exec(self.connection()?, path, algo).await
    }

    async fn find(&self, root: &RemotePath, query: &FindQuery) -> CoreResult<Vec<FileEntry>> {
        // Pure SFTP walk works universally (even on ForceCommand internal-sftp servers where exec is disabled)
        // and yields full FileEntry metadata directly.
        let _ = attrs_to_metadata; // ensure helper remains linked
        find_sftp_walk(
            &self.raw,
            root,
            query,
            self.conn.as_ref().is_some_and(|c| c.config.follow_symlinks),
        )
        .await
    }

    async fn exec_command(&self, cmd: &str) -> CoreResult<CommandOutput> {
        self.connection()?.exec_command(cmd).await
    }

    fn open_terminal_args(&self, path: &RemotePath) -> Vec<String> {
        let Some(conn) = &self.conn else {
            return vec![];
        };
        let mut args = conn.config.terminal_args.clone();
        let remote_cmd = format!("cd {} && exec $SHELL -l", path.shell_quote());
        args.push(remote_cmd);
        args
    }
}
