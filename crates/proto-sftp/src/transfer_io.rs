use crate::error_map::map_sftp_error;
use bytes::{Bytes, BytesMut};
use core_model::{CoreError, CoreResult, RemotePath};
use core_proto::{RateLimiter, TransferMetrics};
use futures::stream::{FuturesUnordered, StreamExt};
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy)]
pub struct TransferTuning {
    pub pipeline_depth: usize,
    pub chunk_size: usize,
    pub supports_fsync: bool,
    pub limits: Limits,
}

impl TransferTuning {
    pub fn effective_read_chunk(&self) -> usize {
        let mut cap = self.chunk_size.clamp(4096, 256 * 1024);
        if let Some(r) = self.limits.read_len {
            cap = cap.min(r as usize);
        }
        if let Some(p) = self.limits.packet_len {
            if p > 512 {
                cap = cap.min((p - 256) as usize);
            }
        }
        cap.max(1024)
    }

    pub fn effective_write_chunk(&self) -> usize {
        let mut cap = self.chunk_size.clamp(4096, 256 * 1024);
        if let Some(w) = self.limits.write_len {
            cap = cap.min(w as usize);
        }
        if let Some(p) = self.limits.packet_len {
            if p > 512 {
                cap = cap.min((p - 256) as usize);
            }
        }
        cap.max(1024)
    }
}

/// Reads an arbitrary byte range `[offset, offset + len)` from a remote file (for preview / QuickLook).
pub async fn read_remote_range(
    raw: &RawSftpSession,
    remote: &RemotePath,
    offset: u64,
    len: usize,
) -> CoreResult<Bytes> {
    if len == 0 {
        return Ok(Bytes::new());
    }
    let handle = raw
        .open(remote.as_str(), OpenFlags::READ, FileAttributes::default())
        .await
        .map_err(map_sftp_error)?
        .handle;

    let mut out = BytesMut::with_capacity(len);
    let mut pos = offset;
    let mut remaining = len;

    let res: CoreResult<()> = async {
        while remaining > 0 {
            let ask = remaining.min(64 * 1024) as u32;
            match raw.read(handle.clone(), pos, ask).await {
                Ok(data) => {
                    if data.data.is_empty() {
                        break;
                    }
                    let got = data.data.len();
                    out.extend_from_slice(&data.data);
                    pos += got as u64;
                    remaining = remaining.saturating_sub(got);
                }
                Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                Err(e) => return Err(map_sftp_error(e)),
            }
        }
        Ok(())
    }
    .await;

    let _ = raw.close(handle).await;
    res?;
    Ok(out.freeze())
}

/// Pipelined SFTP download handling short reads, in-place offset resume, throttling, and cancellation.
#[allow(clippy::too_many_arguments)]
pub async fn pipelined_download(
    raw: Arc<RawSftpSession>,
    remote: &RemotePath,
    local: &Path,
    offset: u64,
    tuning: TransferTuning,
    metrics: Arc<TransferMetrics>,
    limiter: Option<Arc<dyn RateLimiter>>,
    cancel: CancellationToken,
) -> CoreResult<u64> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    if let Some(parent) = local.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    let handle = raw
        .open(remote.as_str(), OpenFlags::READ, FileAttributes::default())
        .await
        .map_err(map_sftp_error)?
        .handle;

    let result = pipelined_download_inner(
        raw.clone(),
        handle.clone(),
        local,
        offset,
        tuning,
        metrics,
        limiter,
        cancel,
    )
    .await;

    let _ = raw.close(handle).await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn pipelined_download_inner(
    raw: Arc<RawSftpSession>,
    handle: russh_sftp::protocol::SftpHandle,
    local: &Path,
    offset: u64,
    tuning: TransferTuning,
    metrics: Arc<TransferMetrics>,
    limiter: Option<Arc<dyn RateLimiter>>,
    cancel: CancellationToken,
) -> CoreResult<u64> {
    let attrs = raw
        .fstat(handle.clone())
        .await
        .map_err(map_sftp_error)?
        .attrs;
    let total_size = attrs.size;
    if let Some(sz) = total_size {
        metrics.set_total_bytes(sz);
    }
    metrics.set_bytes_transferred(offset);

    let local_file = Arc::new(
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(offset == 0)
            .open(local)?,
    );

    if let Some(sz) = total_size {
        if offset >= sz {
            return Ok(0);
        }
    }

    let chunk_size = tuning.effective_read_chunk();
    let depth = tuning.pipeline_depth.max(1);

    let mut queue: VecDeque<(u64, u32)> = VecDeque::new();
    let mut next_offset = offset;
    let mut eof_seen = false;
    let mut downloaded: u64 = 0;

    if let Some(sz) = total_size {
        while next_offset < sz {
            let len = ((sz - next_offset) as usize).min(chunk_size) as u32;
            queue.push_back((next_offset, len));
            next_offset += u64::from(len);
        }
    }

    let mut in_flight = FuturesUnordered::new();

    loop {
        while in_flight.len() < depth {
            metrics.wait_ready(&cancel).await?;
            let next_req = if let Some(item) = queue.pop_front() {
                Some(item)
            } else if total_size.is_none() && !eof_seen {
                let req = (next_offset, chunk_size as u32);
                next_offset += chunk_size as u64;
                Some(req)
            } else {
                None
            };

            let Some((req_off, req_len)) = next_req else {
                break;
            };

            if let Some(lim) = &limiter {
                lim.acquire(req_len as usize, &cancel).await?;
            }

            let raw_c = Arc::clone(&raw);
            let handle_c = handle.clone();
            in_flight.push(async move {
                let res = raw_c.read(handle_c, req_off, req_len).await;
                (req_off, req_len, res)
            });
        }

        if in_flight.is_empty() {
            break;
        }

        let (req_off, req_len, res) = tokio::select! {
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            item = in_flight.next() => match item {
                Some(v) => v,
                None => break,
            }
        };

        match res {
            Ok(data) => {
                if data.data.is_empty() {
                    eof_seen = true;
                    continue;
                }
                let got = data.data.len();
                let bytes = data.data;
                let file_c = Arc::clone(&local_file);
                tokio::task::spawn_blocking(move || write_all_at(&file_c, &bytes, req_off))
                    .await
                    .map_err(|e| CoreError::Other(format!("join write: {e}")))??;

                downloaded += got as u64;
                metrics.add_bytes(got as u64);

                // Handle short reads before EOF by re-queuing the exact unread tail!
                if got < req_len as usize {
                    let tail_off = req_off + got as u64;
                    let tail_len = req_len - got as u32;
                    queue.push_front((tail_off, tail_len));
                }
            }
            Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => {
                eof_seen = true;
            }
            Err(e) => return Err(map_sftp_error(e)),
        }
    }

    let file_c = Arc::clone(&local_file);
    tokio::task::spawn_blocking(move || file_c.sync_data())
        .await
        .map_err(|e| CoreError::Other(format!("join sync: {e}")))??;

    Ok(downloaded)
}

/// Pipelined SFTP upload supporting offset resume without truncation, throttling, and fsync.
#[allow(clippy::too_many_arguments)]
pub async fn pipelined_upload(
    raw: Arc<RawSftpSession>,
    local: &Path,
    remote: &RemotePath,
    offset: u64,
    mode: Option<u32>,
    tuning: TransferTuning,
    metrics: Arc<TransferMetrics>,
    limiter: Option<Arc<dyn RateLimiter>>,
    cancel: CancellationToken,
) -> CoreResult<u64> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let mut local_file = std::fs::File::open(local)?;
    let local_size = local_file.metadata()?.len();
    if offset > local_size {
        return Err(CoreError::Protocol(format!(
            "upload resume offset {offset} exceeds local file size {local_size}"
        )));
    }
    local_file.seek(SeekFrom::Start(offset))?;

    metrics.set_total_bytes(local_size);
    metrics.set_bytes_transferred(offset);

    // New uploads and staging files must never truncate a concurrently created file.
    let flags = if offset == 0 {
        OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE
    } else {
        OpenFlags::WRITE
    };

    let mut attrs = FileAttributes::default();
    if let Some(m) = mode {
        attrs.permissions = Some(m & 0o7777);
    }

    let handle = raw
        .open(remote.as_str(), flags, attrs)
        .await
        .map_err(map_sftp_error)?
        .handle;

    let res = pipelined_upload_inner(
        raw.clone(),
        handle.clone(),
        local_file,
        local_size,
        offset,
        tuning,
        metrics,
        limiter,
        cancel,
    )
    .await;

    let sync_res = if res.is_ok() && tuning.supports_fsync {
        raw.fsync(handle.clone())
            .await
            .map(|_| ())
            .map_err(map_sftp_error)
    } else {
        Ok(())
    };
    let close_res = raw.close(handle).await;

    let uploaded = res?;
    sync_res?;
    close_res.map_err(map_sftp_error)?;
    Ok(uploaded)
}

#[allow(clippy::too_many_arguments)]
async fn pipelined_upload_inner(
    raw: Arc<RawSftpSession>,
    handle: russh_sftp::protocol::SftpHandle,
    mut local_file: std::fs::File,
    local_size: u64,
    offset: u64,
    tuning: TransferTuning,
    metrics: Arc<TransferMetrics>,
    limiter: Option<Arc<dyn RateLimiter>>,
    cancel: CancellationToken,
) -> CoreResult<u64> {
    if offset >= local_size {
        return Ok(0);
    }

    let chunk_size = tuning.effective_write_chunk();
    let depth = tuning.pipeline_depth.max(1);
    let mut cur_off = offset;
    let mut uploaded: u64 = 0;
    let mut in_flight = FuturesUnordered::new();
    let mut eof = false;

    loop {
        while !eof && in_flight.len() < depth {
            metrics.wait_ready(&cancel).await?;
            let mut buf = vec![0u8; chunk_size];
            let n = local_file.read(&mut buf)?;
            if n == 0 {
                eof = true;
                break;
            }
            buf.truncate(n);

            if let Some(lim) = &limiter {
                lim.acquire(n, &cancel).await?;
            }

            let write_off = cur_off;
            cur_off += n as u64;
            let raw_c = Arc::clone(&raw);
            let handle_c = handle.clone();
            in_flight.push(async move {
                let res = raw_c.write(handle_c, write_off, buf).await;
                (n as u64, res)
            });
        }

        if in_flight.is_empty() {
            break;
        }

        let (n, res) = tokio::select! {
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            item = in_flight.next() => match item {
                Some(v) => v,
                None => break,
            }
        };

        res.map_err(map_sftp_error)?;
        uploaded += n;
        metrics.add_bytes(n);
    }

    Ok(uploaded)
}

#[cfg(unix)]
fn write_all_at(file: &std::fs::File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let written = file.write_at(buf, offset)?;
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole buffer",
            ));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

#[cfg(not(unix))]
fn write_all_at(file: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = file;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(buf)
}
