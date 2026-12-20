//! One bounded request at a time. Only the GPUI task may resolve a grant
//! or enqueue PTY input. A timed-out request must not run later on the UI.
use super::{MAX_REPLY, MAX_REQUEST, Reply, SOCKET, Tool};
use std::{
    fs::{self, File},
    io,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    runtime::{Builder, Runtime},
    sync::{mpsc, oneshot},
};

pub(super) struct Request {
    pub tool: Tool,
    pub reply: oneshot::Sender<Reply>,
}

pub(super) async fn invoke(tx: &mpsc::Sender<Request>, tool: Tool) -> Reply {
    let (reply, rx) = oneshot::channel();
    tx.send(Request { tool, reply })
        .await
        .map_err(|_| "Workspace closed")?;
    rx.await.map_err(|_| "Workspace closed")?
}

pub(super) struct Server {
    pub(super) activity: super::Activity,
    path: PathBuf,
    _runtime: Runtime,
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
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        {
            fs::remove_file(&path)?;
        }
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let listener = {
            let _guard = runtime.enter();
            UnixListener::bind(&path)?
        };
        let (tx, rx) = mpsc::channel(1);
        runtime.spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let _ = tokio::time::timeout(Duration::from_secs(3), serve(socket, &tx)).await;
            }
        });
        Ok((
            Self {
                activity: Default::default(),
                path,
                _runtime: runtime,
                _lock: lock,
            },
            rx,
        ))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

async fn serve(socket: UnixStream, tx: &mpsc::Sender<Request>) -> io::Result<()> {
    let mut bytes = Vec::new();
    let mut reader = socket.take(MAX_REQUEST + 1);
    reader.read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > MAX_REQUEST {
        return Ok(());
    }
    let tool: Tool = serde_json::from_slice(&bytes)?;
    let result = match tool.validate() {
        Ok(()) => invoke(tx, tool).await,
        Err(message) => Err(message),
    };
    let mut response = serde_json::to_vec(&result)?;
    if response.len() as u64 > MAX_REPLY {
        response = serde_json::to_vec(&Reply::Err("Response too large".into()))?;
    }
    reader.into_inner().write_all(&response).await
}
