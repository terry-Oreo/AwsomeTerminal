//! A single rclone process serves a named remote through private stdio, with no
//! listening socket, shell command line, SSH login or virtual write-back cache.
use super::SftpSessionHandle;
use core_model::{CoreError, CoreResult};
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub fn remote_name(name: &str) -> CoreResult<String> {
    if name.is_empty()
        || name.starts_with('-')
        || name.trim() != name
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c))
    {
        return Err(CoreError::InvalidPath("rclone://remote-name".into()));
    }
    Ok(format!("{name}:"))
}

fn executable() -> CoreResult<PathBuf> {
    std::env::var_os("OREOTERM_RCLONE")
        .map(PathBuf::from)
        .into_iter()
        .chain(std::env::current_exe().ok().and_then(|exe| {
            let contents = exe.parent()?.parent()?;
            (contents.file_name()? == "Contents").then(|| contents.join("Helpers/rclone"))
        }))
        .chain(["/opt/homebrew/bin/rclone", "/usr/local/bin/rclone"].map(PathBuf::from))
        .find(|p| p.is_absolute() && p.is_file())
        .ok_or_else(|| CoreError::Config("Install rclone or set OREOTERM_RCLONE".into()))
}

pub async fn connect(name: &str) -> CoreResult<SftpSessionHandle> {
    let target = remote_name(name)?;
    start(&executable()?, &target, None).await
}

pub async fn mounted(path: &Path) -> CoreResult<SftpSessionHandle> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(CoreError::InvalidPath(path.display().to_string()));
    }
    start(
        &executable()?,
        path.to_str()
            .ok_or_else(|| CoreError::InvalidPath(path.display().to_string()))?,
        Some(Path::new("/dev/null")),
    )
    .await
}

async fn start(bin: &Path, target: &str, config: Option<&Path>) -> CoreResult<SftpSessionHandle> {
    let mut cmd = Command::new(bin);
    cmd.args([
        "serve",
        "sftp",
        "--stdio",
        "--vfs-cache-mode",
        "off",
        "--transfers",
        "1",
        "--dir-cache-time",
        "1s",
        "--ask-password=false",
        "--rc=false",
        "--log-level",
        "ERROR",
    ]);
    if let Some(config) = config {
        cmd.arg("--config").arg(config);
    }
    cmd.arg("--").arg(target);
    SftpSessionHandle::stdio(cmd).await
}

#[test]
fn reject_flags_inline_credentials_and_local_paths() {
    assert_eq!(remote_name("Cloud 1").unwrap(), "Cloud 1:");
    for bad in [
        "--config",
        ":smb,host=bad:",
        "a:b",
        "/tmp",
        "host@domain",
        "",
        "a\nb",
    ] {
        assert!(remote_name(bad).is_err());
    }
}

#[tokio::test]
#[ignore = "requires OREOTERM_RCLONE pointing to an rclone binary"]
async fn roundtrip_through_private_stdio() {
    use core_model::{Capabilities, RemotePath};
    use core_proto::{ProtocolSession, TransferMetrics};
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let cfg = tmp.path().join("work.conf");
    std::fs::write(
        &cfg,
        format!("[work]\ntype = alias\nremote = {}\n", root.display()),
    )
    .unwrap();
    let bin = executable().unwrap();
    let session = start(&bin, &remote_name("work").unwrap(), Some(&cfg))
        .await
        .unwrap();
    assert!(!session.capabilities().contains(Capabilities::REMOTE_EXEC));
    let src = tmp.path().join("input");
    let bytes = vec![0x5a; 512 * 1024 + 17];
    std::fs::write(&src, &bytes).unwrap();
    let path = RemotePath::new("/测试 file.txt");
    session
        .upload_from_file(
            &src,
            &path,
            0,
            None,
            Arc::new(TransferMetrics::default()),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(root.join("测试 file.txt")).unwrap(), bytes);
    let local = mounted(&root).await.unwrap();
    assert_eq!(local.list(&RemotePath::root()).await.unwrap()[0].path, path);
    let dst = tmp.path().join("output");
    local
        .download_to_file(
            &path,
            &dst,
            0,
            Arc::new(TransferMetrics::default()),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(dst).unwrap(), bytes);
}

#[tokio::test]
#[ignore = "requires rclone and loopback sockets"]
async fn webdav_via_stdio_roundtrip() {
    use core_model::RemotePath;
    use core_proto::{ProtocolSession, TransferMetrics};
    use std::{sync::Arc, time::Duration};
    use tokio_util::sync::CancellationToken;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("share");
    std::fs::create_dir(&root).unwrap();
    let addr = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let cfg = tmp.path().join("test.conf");
    std::fs::write(
        &cfg,
        format!("[localdav]\ntype = webdav\nurl = http://{addr}/\nvendor = other\n"),
    )
    .unwrap();
    let bin = executable().unwrap();
    let mut server = Command::new(&bin)
        .args([
            "serve",
            "webdav",
            "--config",
            "/dev/null",
            "--addr",
            &addr.to_string(),
        ])
        .arg(&root)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        while tokio::net::TcpStream::connect(addr).await.is_err() {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    let session = start(&bin, "localdav:", Some(&cfg)).await.unwrap();
    let path = RemotePath::new("/trial.txt");
    let src = tmp.path().join("input");
    let data = vec![77; 131077];
    std::fs::write(&src, &data).unwrap();
    session
        .upload_from_file(
            &src,
            &path,
            0,
            None,
            Arc::new(TransferMetrics::default()),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let dst = tmp.path().join("output");
    session
        .download_to_file(
            &path,
            &dst,
            0,
            Arc::new(TransferMetrics::default()),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(dst).unwrap(), data);
    server.kill().await.unwrap();
}
