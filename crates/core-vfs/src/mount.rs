use crate::fs::SftpNfsVfs;
use crate::metrics::{VfsActivityLog, VfsEvent, VfsMetrics, VfsMetricsSnapshot};
use core_model::{CoreError, CoreResult, RemotePath};
use core_proto::ProtocolSession;
use nfsserve::tcp::{NFSTcp, NFSTcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uuid::Uuid;

/// Active on-demand lazy NFSv3 folder mount backed by SFTP.
pub struct LazyFolderMount {
    pub id: Uuid,
    pub label: String,
    pub remote_root: RemotePath,
    pub mount_point: PathBuf,
    pub cache_dir: PathBuf,
    pub port: u16,
    vfs: SftpNfsVfs,
    cancel: CancellationToken,
    detached: bool,
}

impl LazyFolderMount {
    pub fn mount_point(&self) -> &Path {
        &self.mount_point
    }

    pub fn remote_root(&self) -> &RemotePath {
        &self.remote_root
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn metrics(&self) -> &Arc<VfsMetrics> {
        self.vfs.metrics()
    }

    pub fn metrics_snapshot(&self) -> VfsMetricsSnapshot {
        self.vfs.metrics().snapshot()
    }

    pub fn recent_events(&self) -> Vec<VfsActivityLog> {
        self.vfs.metrics().recent_events()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<VfsEvent> {
        self.vfs.metrics().subscribe()
    }

    pub async fn flush_all(&self) -> CoreResult<usize> {
        self.vfs.flush_all().await
    }

    /// Flushes all pending dirty writes to SFTP, unmounts the local directory, and stops the NFS server.
    pub async fn unmount(mut self) -> CoreResult<()> {
        self.try_unmount().await
    }

    /// Retain the handle after failure so the caller can retry the pending flush.
    pub async fn try_unmount(&mut self) -> CoreResult<()> {
        self.finish_unmount().await.map_err(|err| {
            if let Err(e) = self.vfs.save_recovery_index() {
                warn!("could not index retained cache: {e}");
            }
            CoreError::Other(format!(
                "{err}. Local cache retained at {}",
                self.cache_dir.display()
            ))
        })
    }

    async fn finish_unmount(&mut self) -> CoreResult<()> {
        if !self.detached {
            self.vfs.flush_all().await?;
            let output = tokio::process::Command::new("/sbin/umount")
                .arg(&self.mount_point)
                .output()
                .await?;
            if !output.status.success() {
                return Err(CoreError::Other(format!(
                    "unmount {} failed: {}",
                    self.mount_point.display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
            self.detached = true;
            self.cancel.cancel();
        }
        // umount may have delivered the kernel's last buffered writes.
        self.vfs.flush_all().await?;
        self.vfs.metrics().emit(VfsEvent::Unmounted {
            remote_root: self.remote_root.clone(),
        });
        let _ = std::fs::remove_dir(&self.mount_point);
        std::fs::remove_dir_all(&self.cache_dir)?;
        Ok(())
    }
}

impl Drop for LazyFolderMount {
    fn drop(&mut self) {
        // Drop cannot await an upload. Never discard unconfirmed writes here.
        if !self.detached {
            let _ = Command::new("/sbin/umount").arg(&self.mount_point).status();
            self.cancel.cancel();
            let _ = std::fs::remove_dir(&self.mount_point);
            let _ = self.vfs.save_recovery_index();
            warn!(
                "mount dropped without confirmed flush; cache retained at {}",
                self.cache_dir.display()
            );
        }
    }
}

/// Mounts a remote SFTP folder locally on macOS via user-space loopback NFSv3.
/// Zero file contents are downloaded during mount or directory listing; files hydrate on first read.
pub async fn mount_remote_folder(
    session: Arc<dyn ProtocolSession>,
    remote_root: RemotePath,
    label: impl Into<String>,
    mount_parent: Option<PathBuf>,
) -> CoreResult<LazyFolderMount> {
    if !cfg!(target_os = "macos") {
        return Err(CoreError::Unsupported(
            "Lazy NFS folder mounts require macOS. Open an individual file instead.".into(),
        ));
    }
    let id = Uuid::new_v4();
    let short_id = &id.to_string()[..8];
    let label = label.into();
    let safe_label: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    let base_dir = mount_parent.unwrap_or_else(|| {
        dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("MySftp")
    });
    let mount_point = base_dir
        .join("mounts")
        .join(format!("{safe_label}_{short_id}"));
    let cache_dir = base_dir
        .join("vfs_cache")
        .join(format!("{safe_label}_{short_id}"));

    std::fs::create_dir_all(&mount_point)?;
    std::fs::create_dir_all(&cache_dir)?;

    let vfs = SftpNfsVfs::new(session, remote_root.clone(), cache_dir.clone())?;
    let listener = NFSTcpListener::bind("127.0.0.1:0", vfs.clone())
        .await
        .map_err(|e| CoreError::Other(format!("bind local NFSv3 listener: {e}")))?;
    let port = listener.get_listen_port();

    let cancel = CancellationToken::new();
    let cancel_child = cancel.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = cancel_child.cancelled() => {}
            res = listener.handle_forever() => {
                if let Err(e) = res {
                    warn!("NFSv3 server loop exited: {e}");
                }
            }
        }
    });

    if let Err(err) = mount_nfs_loopback(port, &mount_point).await {
        cancel.cancel();
        let _ = std::fs::remove_dir(&mount_point);
        let _ = std::fs::remove_dir_all(&cache_dir);
        return Err(err);
    }

    vfs.metrics().emit(VfsEvent::Mounted {
        remote_root: remote_root.clone(),
        mount_point: mount_point.to_string_lossy().into_owned(),
    });
    info!(
        "mounted lazy SFTP folder {remote_root} at {} (port {port})",
        mount_point.display()
    );

    Ok(LazyFolderMount {
        id,
        label,
        remote_root,
        mount_point,
        cache_dir,
        port,
        vfs,
        cancel,
        detached: false,
    })
}

async fn mount_nfs_loopback(port: u16, mount_point: &Path) -> CoreResult<()> {
    let opts = format!(
        "nolocks,vers=3,tcp,rsize=131072,wsize=131072,actimeo=3,soft,intr,port={port},mountport={port}"
    );
    let fut = tokio::process::Command::new("/sbin/mount_nfs")
        .arg("-o")
        .arg(&opts)
        .arg("127.0.0.1:/")
        .arg(mount_point)
        .output();

    let output = tokio::time::timeout(std::time::Duration::from_secs(15), fut)
        .await
        .map_err(|_| CoreError::Timeout(format!("/sbin/mount_nfs timed out on port {port}")))?
        .map_err(|e| CoreError::Other(format!("spawn /sbin/mount_nfs: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CoreError::Other(format!(
            "/sbin/mount_nfs failed ({}) — cmd: `/sbin/mount_nfs -o {opts} 127.0.0.1:/ {}`: {stderr}",
            output.status,
            mount_point.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../core-proto/tests/common/offline_session.rs"]
mod offline_session;

#[cfg(test)]
mod tests {
    use super::*;
    use nfsserve::vfs::NFSFileSystem;

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn unsupported_mount_does_not_start_a_server_or_create_a_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let result = mount_remote_folder(
            Arc::new(offline_session::Fake),
            RemotePath::root(),
            "test",
            Some(tmp.path().into()),
        )
        .await;
        assert!(matches!(result, Err(CoreError::Unsupported(_))));
        assert!(std::fs::read_dir(tmp.path()).unwrap().next().is_none());
    }

    #[tokio::test]
    async fn failed_final_flush_keeps_cache_until_retry_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let root = RemotePath::root();
        let cache_dir = tmp.path().join("cache");
        let vfs = SftpNfsVfs::new(
            Arc::new(offline_session::Fake),
            root.clone(),
            cache_dir.clone(),
        )
        .unwrap();
        let id = vfs
            .lookup(vfs.root_dir(), &b"report"[..].into())
            .await
            .unwrap();
        vfs.write(id, 0, b"failed").await.unwrap();
        // Simulate pending writes delivered during umount, without requiring a kernel mount.
        let mut mount = LazyFolderMount {
            id: Uuid::new_v4(),
            label: "test".into(),
            remote_root: root,
            mount_point: tmp.path().join("mount"),
            cache_dir: cache_dir.clone(),
            port: 0,
            vfs,
            cancel: CancellationToken::new(),
            detached: true,
        };
        let err = mount.try_unmount().await.unwrap_err();
        assert!(err.to_string().contains(&cache_dir.display().to_string()));
        let index = std::fs::read_to_string(cache_dir.join("RECOVERY.txt")).unwrap();
        assert!(index.contains("/report"));
        let blob = cache_dir.join(format!("inode_{id}.blob"));
        assert_eq!(std::fs::read(&blob).unwrap(), b"failed");
        std::fs::write(blob, b"online").unwrap();
        mount.try_unmount().await.unwrap();
        assert_eq!(mount.metrics_snapshot().bytes_uploaded, 6);
        assert!(!cache_dir.exists());
    }
}
