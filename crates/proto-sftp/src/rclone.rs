//! A single rclone process serves a named remote through private stdio, with no
//! listening socket, shell command line, SSH login or virtual write-back cache.
pub mod ftp;
use super::SftpSessionHandle;
use core_model::{CoreError, CoreResult};
use std::path::{Path, PathBuf};
use tokio::process::Command;

const EMPTY_CONFIG: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

fn helper(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    cmd.kill_on_drop(true);
    cmd
}

pub fn remote_name(name: &str) -> CoreResult<String> {
    if name.is_empty()
        || (cfg!(windows) && name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic())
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
            if cfg!(windows) {
                return Some(exe.with_file_name("rclone.exe"));
            }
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
        Some(Path::new(EMPTY_CONFIG)),
    )
    .await
}

async fn start(bin: &Path, target: &str, config: Option<&Path>) -> CoreResult<SftpSessionHandle> {
    SftpSessionHandle::stdio(command(bin, target, config)).await
}

fn command(bin: &Path, target: &str, config: Option<&Path>) -> Command {
    let mut cmd = helper(bin);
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
    cmd
}

#[test]
fn reject_flags_inline_credentials_and_local_paths() {
    assert_eq!(remote_name("Cloud 1").unwrap(), "Cloud 1:");
    #[cfg(windows)]
    assert!(remote_name("C").is_err());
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
    // stdio backends lack POSIX rename. Exercise backup and publication.
    assert!(
        session
            .publish_replacement(&RemotePath::new("/missing.part"), &path)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(root.join("测试 file.txt")).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    std::fs::write(&src, b"updated").unwrap();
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
    assert_eq!(
        std::fs::read(root.join("测试 file.txt")).unwrap(),
        b"updated"
    );
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    std::fs::write(&src, &bytes).unwrap();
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
    loopback_roundtrip(None).await;
}

#[tokio::test]
#[ignore = "requires rclone and loopback sockets"]
async fn ftp_via_stdio_roundtrip() {
    loopback_roundtrip(Some(core_model::ProtocolKind::Ftp)).await;
}

#[tokio::test]
#[ignore = "requires rclone, OpenSSL, pyftpdlib with pyOpenSSL and loopback sockets"]
async fn explicit_ftps_via_stdio_roundtrip() {
    loopback_roundtrip(Some(core_model::ProtocolKind::Ftps)).await;
}

#[tokio::test]
#[ignore = "requires rclone, OpenSSL, pyftpdlib with pyOpenSSL and loopback sockets"]
async fn implicit_ftps_via_stdio_roundtrip() {
    loopback_roundtrip(Some(core_model::ProtocolKind::FtpsImplicit)).await;
}

#[cfg(test)]
async fn loopback_roundtrip(ftp_mode: Option<core_model::ProtocolKind>) {
    use core_model::ProtocolKind;
    let protocol = if ftp_mode.is_some() { "ftp" } else { "webdav" };
    let tls = matches!(
        ftp_mode,
        Some(ProtocolKind::Ftps | ProtocolKind::FtpsImplicit)
    );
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
    let bin = executable().unwrap();
    let mut serve = helper(&bin);
    serve.args([
        "serve",
        protocol,
        "--config",
        EMPTY_CONFIG,
        "--addr",
        &addr.to_string(),
    ]);
    let fixture = "OreoTerm-loopback-only";
    let mut profile = core_model::SftpProfile::new("127.0.0.1");
    profile.port = Some(addr.port());
    profile.username = Some("test".into());
    profile.protocol = ftp_mode.unwrap_or_default();
    let mut client = if protocol == "ftp" {
        serve.args([
            "--user",
            "test",
            "--pass",
            fixture,
            "--public-ip",
            "127.0.0.1",
        ]);
        let client = ftp::client(&bin, &profile, fixture).await.unwrap();
        assert!(
            !client
                .as_std()
                .get_args()
                .any(|s| s.to_string_lossy().contains(fixture))
        );
        client
    } else {
        std::fs::write(
            &cfg,
            format!("[trial]\ntype = webdav\nurl = http://{addr}/\nvendor = other\n"),
        )
        .unwrap();
        command(&bin, "trial:", Some(&cfg))
    };
    if tls {
        let cert = tmp.path().join("localhost.pem");
        let key = tmp.path().join("localhost.key");
        let config = tmp.path().join("openssl.cnf");
        std::fs::write(&config, "[req]\ndistinguished_name = dn\nx509_extensions = ext\n[dn]\n[ext]\nsubjectAltName=IP:127.0.0.1\nbasicConstraints=critical,CA:TRUE\n").unwrap();
        let issued = Command::new("/usr/bin/openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-config",
            ])
            .arg(config)
            .arg("-keyout")
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .output()
            .await
            .unwrap();
        assert!(
            issued.status.success(),
            "{}",
            String::from_utf8_lossy(&issued.stderr)
        );
        let python = std::env::var_os("OREOTERM_TEST_PYTHON").unwrap_or_else(|| "python3".into());
        serve = Command::new(python);
        // With implicit TLS even the 220 greeting must follow the handshake.
        serve
            .arg("-c")
            .arg(
                r#"
import sys
from pyftpdlib.authorizers import DummyAuthorizer
from pyftpdlib.handlers import TLS_FTPHandler
from pyftpdlib.servers import FTPServer

class Implicit(TLS_FTPHandler):
    def handle(self):
        self.secure_connection(self.ssl_context)
    def handle_ssl_established(self):
        super().handle()

mode, port, cert, key, password, root = sys.argv[1:]
handler = Implicit if mode == "ftps-implicit" else TLS_FTPHandler
handler.certfile, handler.keyfile = cert, key
handler.tls_control_required = handler.tls_data_required = True
handler.authorizer = DummyAuthorizer()
handler.authorizer.add_user("test", password, root, perm="elradfmwMT")
FTPServer(("127.0.0.1", int(port)), handler).serve_forever()
"#,
            )
            .arg(profile.protocol.scheme())
            .arg(addr.port().to_string())
            .arg(&cert)
            .arg(&key)
            .arg(fixture);
        // Trust this fixture only in the test client. Keep certificate verification enabled.
        client.env("RCLONE_CA_CERT", &cert);
        client
            .env("RCLONE_CONTIMEOUT", "3s")
            .env("RCLONE_TIMEOUT", "5s")
            .env("RCLONE_LOW_LEVEL_RETRIES", "1");
    }
    let mut server = serve.arg(&root).kill_on_drop(true).spawn().unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        while tokio::net::TcpStream::connect(addr).await.is_err() {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    if protocol == "ftp" {
        let mut required = profile.clone();
        if !tls {
            required.protocol = ProtocolKind::Ftps;
        }
        let attempt = ftp::client(&bin, &required, fixture).await.unwrap();
        // Neither a plain server nor a self-signed certificate is acceptable.
        let rejected = tokio::time::timeout(Duration::from_secs(15), async {
            let session = SftpSessionHandle::stdio(attempt).await?;
            session.list(&RemotePath::root()).await
        })
        .await
        .unwrap();
        assert!(
            rejected.is_err(),
            "FTPS must not downgrade or skip certificate checks"
        );
    }
    let session = SftpSessionHandle::stdio(client).await.unwrap();
    let path = RemotePath::new("/trial 文件.txt");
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
    assert!(
        session
            .list(&RemotePath::root())
            .await
            .unwrap()
            .iter()
            .any(|f| f.path == path)
    );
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
    drop(session);
    if tls {
        // Let pyftpdlib release its multiprocessing semaphores before exit.
        let pid = server.id().unwrap();
        Command::new("/bin/kill")
            .args(["-INT", &pid.to_string()])
            .status()
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), server.wait())
            .await
            .unwrap()
            .unwrap();
    } else {
        server.kill().await.unwrap();
    }
}
