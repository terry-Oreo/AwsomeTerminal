//! One bounded request at a time. Only the GPUI task may resolve a session
//! or enqueue PTY input. A timed-out request must not run later on the UI.
use super::{MAX_REPLY, MAX_REQUEST, Reply, SOCKET, Tool};
#[cfg(unix)]
use std::os::unix::fs::FileTypeExt;
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::Duration,
};
#[cfg(unix)]
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};
use tokio::{
    runtime::{Builder, Runtime},
    sync::{mpsc, oneshot},
};
use tokio_util::sync::CancellationToken;

pub(super) struct Request {
    pub tool: Tool,
    pub reply: oneshot::Sender<Reply>,
    pub finished: CancellationToken,
}

pub(super) async fn invoke(
    tx: &mpsc::Sender<Request>,
    tool: Tool,
    finished: &CancellationToken,
) -> Reply {
    let (reply, rx) = oneshot::channel();
    tx.send(Request {
        tool,
        reply,
        finished: finished.clone(),
    })
    .await
    .map_err(|_| "Workspace closed")?;
    rx.await.map_err(|_| "Workspace closed")?
}

pub(super) struct Server {
    pub(super) activity: super::Activity,
    path: PathBuf,
    runtime: Option<Runtime>,
    _lock: File,
}

impl Server {
    pub fn bind(dir: &Path) -> io::Result<(Self, mpsc::Receiver<Request>)> {
        // Serialize startup and stale-socket cleanup across app instances.
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("mcp.lock"))?;
        lock.try_lock()
            .map_err(|_| io::Error::from(io::ErrorKind::AddrInUse))?;
        let path = dir.join(SOCKET);
        #[cfg(unix)]
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        {
            fs::remove_file(&path)?;
        }
        #[cfg(windows)]
        if let Ok(meta) = path.symlink_metadata() {
            use std::os::windows::fs::MetadataExt;
            // AF_UNIX sockets are reparse points. Never remove an ordinary file.
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !meta.is_symlink() {
                fs::remove_file(&path)?;
            }
        }
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let (tx, rx) = mpsc::channel(1);
        #[cfg(unix)]
        let listener = {
            let _guard = runtime.enter();
            UnixListener::bind(&path)?
        };
        #[cfg(unix)]
        runtime.spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let _ = tokio::time::timeout(Duration::from_secs(3), serve(socket, &tx)).await;
            }
        });
        #[cfg(windows)]
        windows::listen(&runtime, &path, tx)?;
        Ok((
            Self {
                activity: Default::default(),
                path,
                runtime: Some(runtime),
                _lock: lock,
            },
            rx,
        ))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.runtime.take());
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
async fn serve(socket: UnixStream, tx: &mpsc::Sender<Request>) -> io::Result<()> {
    let mut bytes = Vec::new();
    let mut reader = socket.take(MAX_REQUEST + 1);
    reader.read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > MAX_REQUEST {
        return Ok(());
    }
    let finished = CancellationToken::new();
    let _end = finished.drop_guard_ref();
    let response = response(&bytes, tx, &finished).await?;
    reader.into_inner().write_all(&response).await
}

async fn response(
    bytes: &[u8],
    tx: &mpsc::Sender<Request>,
    finished: &CancellationToken,
) -> io::Result<Vec<u8>> {
    let tool: Tool = serde_json::from_slice(bytes)?;
    let result = match tool.validate() {
        Ok(()) => invoke(tx, tool, finished).await,
        Err(message) => Err(message),
    };
    let mut response = serde_json::to_vec(&result)?;
    if response.len() as u64 > MAX_REPLY {
        response = serde_json::to_vec(&Reply::Err("Response too large".into()))?;
    }
    Ok(response)
}

// Tokio has no AF_UNIX support on Windows. Keep both accept and I/O
// nonblocking so disabling MCP can cancel an idle client immediately.
#[cfg(windows)]
mod windows {
    use super::*;
    use std::io::{Read, Write};
    use tokio::time::{sleep, timeout};
    use uds_windows::{UnixListener, UnixStream};

    pub(super) fn listen(
        runtime: &Runtime,
        path: &Path,
        tx: mpsc::Sender<Request>,
    ) -> io::Result<()> {
        let listener = UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        runtime.spawn(async move {
            loop {
                match listener.accept() {
                    Ok((socket, _)) => {
                        let _ = timeout(Duration::from_secs(3), serve(socket, &tx)).await;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        sleep(Duration::from_millis(40)).await
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(())
    }

    async fn retry<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        loop {
            match operation() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    sleep(Duration::from_millis(5)).await
                }
                result => return result,
            }
        }
    }

    async fn serve(mut socket: UnixStream, tx: &mpsc::Sender<Request>) -> io::Result<()> {
        socket.set_nonblocking(true)?;
        let mut bytes = Vec::new();
        let mut reader = (&mut socket).take(MAX_REQUEST + 1);
        retry(|| reader.read_to_end(&mut bytes)).await?;
        if bytes.len() as u64 > MAX_REQUEST {
            return Ok(());
        }
        let finished = CancellationToken::new();
        let _end = finished.drop_guard_ref();
        let result = response(&bytes, tx, &finished).await?;
        let mut rest = result.as_slice();
        while !rest.is_empty() {
            let n = retry(|| socket.write(rest)).await?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            rest = &rest[n..];
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn assert_finished(finished: CancellationToken) {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !finished.is_cancelled() {
        assert!(
            std::time::Instant::now() < deadline,
            "response never finished"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(all(test, windows))]
#[test]
fn windows_stdio_uses_a_private_single_instance_socket() {
    // Windows AF_UNIX accepts at most 107 bytes, even when TEMP is longer.
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join(SOCKET);
    let (server, mut requests) = Server::bind(dir.path()).unwrap();
    assert!(Server::bind(dir.path()).is_err());
    let task = std::thread::spawn(move || super::exchange(&path, Tool::ListSessions {}));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let finished = loop {
        if let Ok(req) = requests.try_recv() {
            assert!(matches!(req.tool, Tool::ListSessions {}));
            assert!(!req.finished.is_cancelled());
            req.reply
                .send(Ok(serde_json::json!({"sessions":[]})))
                .unwrap();
            break req.finished;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(task.join().unwrap().is_ok());
    assert_finished(finished);
    drop(server);
    assert!(Server::bind(dir.path()).is_ok());
}
