#![allow(dead_code)]

use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{Certificate, PrivateKey, PublicKey};
use russh::server::{Auth, Config, Handler, Msg, Response, Server, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use russh_sftp::extensions::{
    self, ExpandPathExtension, FsyncExtension, HardlinkExtension, LimitsExtension,
    PosixRenameExtension, Statvfs, StatvfsExtension,
};
use russh_sftp::protocol::{
    Attrs, Data, ExtendedReply, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle,
    SftpString, Status, StatusCode, Version,
};
use russh_sftp::server::{Handler as SftpHandler, StatusReply};
use russh_sftp::{de, ser};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::OpenOptions;
#[cfg(unix)]
use std::fs::Permissions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use tempfile::TempDir;
use tokio::net::TcpListener;

#[derive(Clone)]
pub struct MockServerConfig {
    pub username: String,
    pub password: Option<String>,
    pub authorized_keys: Vec<PublicKey>,
    pub mfa_code: Option<String>,
    pub require_pubkey_and_mfa: bool,
    pub simulate_short_reads: bool,
    pub max_sessions_per_conn: Option<usize>,
    pub allow_exec: bool,
    pub host_seed: [u8; 32],
}

impl Default for MockServerConfig {
    fn default() -> Self {
        Self {
            username: "tester".to_string(),
            password: Some("secret123".to_string()),
            authorized_keys: Vec::new(),
            mfa_code: None,
            require_pubkey_and_mfa: false,
            simulate_short_reads: false,
            max_sessions_per_conn: None,
            allow_exec: true,
            host_seed: [7u8; 32],
        }
    }
}

pub struct RunningMockServer {
    pub addr: SocketAddr,
    pub root_dir: TempDir,
    pub host_public_key: PublicKey,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl RunningMockServer {
    pub async fn start(cfg: MockServerConfig) -> Self {
        let root_dir = TempDir::new().expect("create temp root");
        let host_key = PrivateKey::from(Ed25519Keypair::from_seed(&cfg.host_seed));
        let host_public_key = host_key.public_key().clone();

        let mut methods = MethodSet::empty();
        if !cfg.authorized_keys.is_empty() {
            methods.push(MethodKind::PublicKey);
        }
        if cfg.mfa_code.is_some() {
            methods.push(MethodKind::KeyboardInteractive);
        }
        if cfg.password.is_some() {
            methods.push(MethodKind::Password);
        }

        let mut server_cfg = Config::default();
        server_cfg.keys.push(host_key);
        server_cfg.methods = methods;
        server_cfg.auth_rejection_time = std::time::Duration::from_millis(5);
        server_cfg.auth_rejection_time_initial = Some(std::time::Duration::from_millis(5));
        server_cfg.nodelay = true;
        let server_cfg = Arc::new(server_cfg);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let root_path = std::fs::canonicalize(root_dir.path())
            .unwrap_or_else(|_| root_dir.path().to_path_buf());
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let mut srv = MockSshServer { cfg, root_path };
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, peer)) = accepted else { break; };
                        let _ = stream.set_nodelay(true);
                        let handler = srv.new_client(Some(peer));
                        let cfg_c = Arc::clone(&server_cfg);
                        tokio::spawn(async move {
                            let _ = russh::server::run_stream(cfg_c, stream, handler).await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            root_dir,
            host_public_key,
            shutdown: Some(tx),
        }
    }

    pub fn host(&self) -> String {
        self.addr.ip().to_string()
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn root(&self) -> &Path {
        self.root_dir.path()
    }
}

impl Drop for RunningMockServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

pub fn generate_test_ed25519_key(seed_byte: u8) -> PrivateKey {
    PrivateKey::from(Ed25519Keypair::from_seed(&[seed_byte; 32]))
}

struct MockSshServer {
    cfg: MockServerConfig,
    root_path: PathBuf,
}

impl Server for MockSshServer {
    type Handler = MockSshHandler;

    fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
        MockSshHandler {
            cfg: self.cfg.clone(),
            root_path: self.root_path.clone(),
            channels: HashMap::new(),
            session_count: 0,
            pubkey_passed: false,
        }
    }
}

struct MockSshHandler {
    cfg: MockServerConfig,
    root_path: PathBuf,
    channels: HashMap<ChannelId, Channel<Msg>>,
    session_count: usize,
    pubkey_passed: bool,
}

impl Handler for MockSshHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == self.cfg.username && self.cfg.password.as_deref() == Some(password) {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if user == self.cfg.username && self.cfg.authorized_keys.iter().any(|k| k == key.public_key)
        {
            self.pubkey_passed = true;
            if self.cfg.require_pubkey_and_mfa {
                return Ok(Auth::Reject {
                    proceed_with_methods: Some(MethodSet::from(
                        &[MethodKind::KeyboardInteractive][..],
                    )),
                    partial_success: true,
                });
            }
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_openssh_certificate(
        &mut self,
        user: &str,
        certificate: &Certificate,
    ) -> Result<Auth, Self::Error> {
        let key = PublicKey::new(certificate.public_key().clone(), "");
        if user == self.cfg.username && self.cfg.authorized_keys.iter().any(|k| k == &key) {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        if user != self.cfg.username {
            return Ok(Auth::reject());
        }
        let Some(expected) = &self.cfg.mfa_code else {
            return Ok(Auth::reject());
        };
        if self.cfg.require_pubkey_and_mfa && !self.pubkey_passed {
            return Ok(Auth::reject());
        }
        match response {
            None => Ok(Auth::Partial {
                name: Cow::Borrowed("2FA Verification"),
                instructions: Cow::Borrowed("Enter OTP code"),
                prompts: Cow::Owned(vec![(Cow::Borrowed("Verification code: "), true)]),
            }),
            Some(mut resp) => {
                let ans = resp.next().unwrap_or_default();
                if ans.as_ref() == expected.as_bytes() {
                    Ok(Auth::Accept)
                } else {
                    Ok(Auth::reject())
                }
            }
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some(max) = self.cfg.max_sessions_per_conn {
            if self.session_count >= max {
                reply
                    .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                    .await;
                return Ok(());
            }
        }
        self.session_count += 1;
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let addr = format!("{host_to_connect}:{port_to_connect}");
        match tokio::net::TcpStream::connect(&addr).await {
            Ok(mut upstream) => {
                reply.accept().await;
                let mut stream = channel.into_stream();
                tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
                });
            }
            Err(_) => {
                reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name == "sftp" {
            if let Some(channel) = self.channels.remove(&channel_id) {
                session.channel_success(channel_id)?;
                let handler =
                    MockSftpHandler::new(self.root_path.clone(), self.cfg.simulate_short_reads);
                russh_sftp::server::run(channel.into_stream(), handler).await;
                return Ok(());
            }
        }
        session.channel_failure(channel_id)?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel_id: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.cfg.allow_exec {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        let cmd = String::from_utf8_lossy(data).into_owned();
        let _ = self.channels.remove(&channel_id);
        session.channel_success(channel_id)?;
        let handle = session.handle();
        let cwd = self.root_path.clone();

        tokio::spawn(async move {
            #[cfg(unix)]
            let output = tokio::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&cmd)
                .current_dir(&cwd)
                .output()
                .await;

            #[cfg(windows)]
            let output = mock_exec(&cwd, &cmd);

            match output {
                Ok(out) => {
                    if !out.stdout.is_empty() {
                        let _ = handle.data(channel_id, out.stdout).await;
                    }
                    if !out.stderr.is_empty() {
                        let _ = handle.extended_data(channel_id, 1, out.stderr).await;
                    }
                    let code = out.status.code().unwrap_or(1) as u32;
                    let _ = handle.exit_status_request(channel_id, code).await;
                }
                Err(e) => {
                    let _ = handle
                        .extended_data(channel_id, 1, e.to_string().into_bytes())
                        .await;
                    let _ = handle.exit_status_request(channel_id, 127).await;
                }
            }
            let _ = handle.eof(channel_id).await;
            let _ = handle.close(channel_id).await;
        });

        Ok(())
    }
}

/// Windows CI has no POSIX shell. Emulate the two command replies used by
/// the portable integration tests using the actual server-side file bytes.
#[cfg(windows)]
fn mock_exec(root: &Path, cmd: &str) -> std::io::Result<std::process::Output> {
    use russh::keys::ssh_key::sha2::{Digest, Sha256};
    use std::os::windows::process::ExitStatusExt;

    let answer = if let Some((_, suffix)) = cmd.split_once("then sha256sum '") {
        let (name, _) = suffix
            .split_once("'; else")
            .ok_or(std::io::ErrorKind::InvalidInput)?;
        let path = root.join(name.trim_start_matches('/'));
        if !path.starts_with(root) || name.split('/').any(|part| part == "..") {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        Sha256::digest(std::fs::read(path)?)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    } else if cmd == "echo mysftp_ok" {
        "mysftp_ok\n".to_owned()
    } else {
        return Err(std::io::ErrorKind::Unsupported.into());
    };
    Ok(std::process::Output {
        status: std::process::ExitStatus::from_raw(0),
        stdout: answer.into_bytes(),
        stderr: Vec::new(),
    })
}

enum OpenResource {
    File(std::fs::File, PathBuf),
    Dir(Vec<(String, FileAttributes)>, usize),
}

struct MockSftpHandler {
    root: PathBuf,
    next_id: u64,
    handles: HashMap<SftpHandle, OpenResource>,
    simulate_short_reads: bool,
}

impl MockSftpHandler {
    fn new(root: PathBuf, simulate_short_reads: bool) -> Self {
        Self {
            root,
            next_id: 1,
            handles: HashMap::new(),
            simulate_short_reads,
        }
    }

    fn resolve(&self, raw: &str) -> PathBuf {
        let p = Path::new(raw);
        if raw.starts_with('/') || p.is_absolute() {
            if p.starts_with(&self.root) {
                return p.to_path_buf();
            }
            // Virtual "/" rooted inside temp root unless path starts with real temp root
            let stripped = raw.trim_start_matches('/');
            if stripped.is_empty() {
                self.root.clone()
            } else {
                self.root.join(stripped)
            }
        } else if raw == "." || raw.is_empty() {
            self.root.clone()
        } else {
            self.root.join(raw)
        }
    }

    fn remote_path(&self, local: &Path) -> String {
        #[cfg(windows)]
        {
            // Keep a POSIX namespace on the wire, including Windows drives.
            let rel = local.strip_prefix(&self.root).unwrap();
            format!("/{}", rel.to_string_lossy().replace('\\', "/"))
        }
        #[cfg(unix)]
        local.to_string_lossy().into_owned()
    }

    fn alloc_handle(&mut self) -> SftpHandle {
        let id = self.next_id;
        self.next_id += 1;
        format!("h{id}").into()
    }
}

impl SftpHandler for MockSftpHandler {
    type Error = StatusReply;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported.into()
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut ver = Version::new();
        ver.extensions
            .insert(extensions::POSIX_RENAME.into(), "1".into());
        ver.extensions
            .insert(extensions::HARDLINK.into(), "1".into());
        ver.extensions.insert(extensions::FSYNC.into(), "1".into());
        ver.extensions
            .insert(extensions::STATVFS.into(), "2".into());
        ver.extensions.insert(extensions::LIMITS.into(), "1".into());
        ver.extensions
            .insert(extensions::EXPAND_PATH.into(), "1".into());
        Ok(ver)
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        pflags: OpenFlags,
        attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.resolve(&filename);
        let mut opts = OpenOptions::new();
        opts.read(pflags.contains(OpenFlags::READ));
        opts.write(pflags.contains(OpenFlags::WRITE) || pflags.contains(OpenFlags::APPEND));
        opts.create(pflags.contains(OpenFlags::CREATE));
        opts.truncate(pflags.contains(OpenFlags::TRUNCATE));
        opts.append(pflags.contains(OpenFlags::APPEND));
        if pflags.contains(OpenFlags::EXCLUDE) {
            opts.create_new(true);
        }

        let file = opts.open(&path).map_err(io_to_status)?;
        #[cfg(unix)]
        if let Some(perm) = attrs.permissions {
            let _ = std::fs::set_permissions(&path, Permissions::from_mode(perm & 0o7777));
        }
        #[cfg(windows)]
        let _ = attrs;

        let h = self.alloc_handle();
        self.handles
            .insert(h.clone(), OpenResource::File(file, path));
        Ok(Handle { id, handle: h })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.handles
            .remove(&handle)
            .ok_or_else(|| StatusCode::Failure.with_message("invalid handle"))?;
        Ok(ok_status(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let OpenResource::File(file, _) = self
            .handles
            .get_mut(&handle)
            .ok_or_else(|| StatusCode::Failure.with_message("invalid handle"))?
        else {
            return Err(StatusCode::Failure.into());
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_to_status)?;
        let cap = if self.simulate_short_reads && len > 4096 {
            (len / 2).max(1024) as usize
        } else {
            len as usize
        };
        let mut buf = vec![0u8; cap];
        let n = file.read(&mut buf).map_err(io_to_status)?;
        if n == 0 {
            return Err(StatusCode::Eof.into());
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let OpenResource::File(file, _) = self
            .handles
            .get_mut(&handle)
            .ok_or_else(|| StatusCode::Failure.with_message("invalid handle"))?
        else {
            return Err(StatusCode::Failure.into());
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_to_status)?;
        file.write_all(&data).map_err(io_to_status)?;
        Ok(ok_status(id))
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let p = self.resolve(&path);
        let meta = std::fs::symlink_metadata(&p).map_err(io_to_status)?;
        Ok(Attrs {
            id,
            attrs: metadata_to_attrs(&meta),
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let p = self.resolve(&path);
        let meta = std::fs::metadata(&p).map_err(io_to_status)?;
        Ok(Attrs {
            id,
            attrs: metadata_to_attrs(&meta),
        })
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        let OpenResource::File(file, _) = self
            .handles
            .get(&handle)
            .ok_or_else(|| StatusCode::Failure.with_message("invalid handle"))?
        else {
            return Err(StatusCode::Failure.into());
        };
        let meta = file.metadata().map_err(io_to_status)?;
        Ok(Attrs {
            id,
            attrs: metadata_to_attrs(&meta),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: SftpString,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let p = self.resolve(&path);
        apply_attrs(&p, &attrs)?;
        Ok(ok_status(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: SftpHandle,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let path = match self.handles.get(&handle) {
            Some(OpenResource::File(_, p)) => p.clone(),
            _ => return Err(StatusCode::Failure.into()),
        };
        apply_attrs(&path, &attrs)?;
        Ok(ok_status(id))
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        let p = self.resolve(&path);
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&p).map_err(io_to_status)? {
            let entry = entry.map_err(io_to_status)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = std::fs::symlink_metadata(entry.path()).map_err(io_to_status)?;
            entries.push((name, metadata_to_attrs(&meta)));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let h = self.alloc_handle();
        self.handles
            .insert(h.clone(), OpenResource::Dir(entries, 0));
        Ok(Handle { id, handle: h })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let OpenResource::Dir(entries, pos) = self
            .handles
            .get_mut(&handle)
            .ok_or_else(|| StatusCode::Failure.with_message("invalid handle"))?
        else {
            return Err(StatusCode::Failure.into());
        };
        if *pos >= entries.len() {
            return Err(StatusCode::Eof.into());
        }
        let end = (*pos + 8).min(entries.len());
        let files = entries[*pos..end]
            .iter()
            .map(|(name, attrs)| File {
                filename: name.clone(),
                longname: name.clone(),
                attrs: attrs.clone(),
            })
            .collect();
        *pos = end;
        Ok(Name { id, files })
    }

    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, Self::Error> {
        let p = self.resolve(&filename);
        std::fs::remove_file(&p).map_err(io_to_status)?;
        Ok(ok_status(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let p = self.resolve(&path);
        std::fs::create_dir(&p).map_err(io_to_status)?;
        #[cfg(unix)]
        if let Some(perm) = attrs.permissions {
            let _ = std::fs::set_permissions(&p, Permissions::from_mode(perm & 0o7777));
        }
        #[cfg(windows)]
        let _ = attrs;
        Ok(ok_status(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        let p = self.resolve(&path);
        std::fs::remove_dir(&p).map_err(io_to_status)?;
        Ok(ok_status(id))
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        let p = self.resolve(&path);
        let canonical = std::fs::canonicalize(&p).unwrap_or(p);
        let s = self.remote_path(&canonical);
        Ok(Name {
            id,
            files: vec![File::dummy(s)],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: SftpString,
        newpath: SftpString,
    ) -> Result<Status, Self::Error> {
        let old = self.resolve(&oldpath);
        let new = self.resolve(&newpath);
        if new.exists() {
            return Err(StatusCode::Failure.with_message("destination already exists"));
        }
        std::fs::rename(old, new).map_err(io_to_status)?;
        Ok(ok_status(id))
    }

    async fn readlink(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        let p = self.resolve(&path);
        let target = std::fs::read_link(p).map_err(io_to_status)?;
        Ok(Name {
            id,
            files: vec![File::dummy(target.to_string_lossy().into_owned())],
        })
    }

    #[cfg(unix)]
    async fn symlink(
        &mut self,
        id: u32,
        linkpath: SftpString,
        targetpath: SftpString,
    ) -> Result<Status, Self::Error> {
        let link = self.resolve(&linkpath);
        std::os::unix::fs::symlink(targetpath, link).map_err(io_to_status)?;
        Ok(ok_status(id))
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        let mut bytes = data.into();
        match request.as_str() {
            extensions::LIMITS => {
                let lim = LimitsExtension {
                    max_packet_len: 262144,
                    max_read_len: 65536,
                    max_write_len: 65536,
                    max_open_handles: 64,
                };
                let encoded =
                    ser::to_bytes(&lim).map_err(|_| StatusReply::new(StatusCode::Failure))?;
                Ok(Packet::ExtendedReply(ExtendedReply {
                    id,
                    data: encoded.to_vec(),
                }))
            }
            extensions::POSIX_RENAME => {
                let ext: PosixRenameExtension = de::from_bytes(&mut bytes)
                    .map_err(|_| StatusReply::new(StatusCode::BadMessage))?;
                let old = self.resolve(&ext.oldpath);
                let new = self.resolve(&ext.newpath);
                std::fs::rename(old, new).map_err(io_to_status)?;
                Ok(Packet::Status(ok_status(id)))
            }
            extensions::HARDLINK => {
                let ext: HardlinkExtension = de::from_bytes(&mut bytes)
                    .map_err(|_| StatusReply::new(StatusCode::BadMessage))?;
                let old = self.resolve(&ext.oldpath);
                let new = self.resolve(&ext.newpath);
                std::fs::hard_link(old, new).map_err(io_to_status)?;
                Ok(Packet::Status(ok_status(id)))
            }
            extensions::FSYNC => {
                let ext: FsyncExtension = de::from_bytes(&mut bytes)
                    .map_err(|_| StatusReply::new(StatusCode::BadMessage))?;
                if let Some(OpenResource::File(file, _)) = self.handles.get(&ext.handle) {
                    file.sync_all().map_err(io_to_status)?;
                }
                Ok(Packet::Status(ok_status(id)))
            }
            extensions::STATVFS => {
                let _ext: StatvfsExtension = de::from_bytes(&mut bytes)
                    .map_err(|_| StatusReply::new(StatusCode::BadMessage))?;
                let vfs = Statvfs {
                    block_size: 4096,
                    fragment_size: 4096,
                    blocks: 1_000_000,
                    blocks_free: 600_000,
                    blocks_avail: 550_000,
                    inodes: 500_000,
                    inodes_free: 450_000,
                    inodes_avail: 450_000,
                    fs_id: 1,
                    flags: 0,
                    name_max: 255,
                };
                let encoded =
                    ser::to_bytes(&vfs).map_err(|_| StatusReply::new(StatusCode::Failure))?;
                Ok(Packet::ExtendedReply(ExtendedReply {
                    id,
                    data: encoded.to_vec(),
                }))
            }
            extensions::EXPAND_PATH => {
                let ext: ExpandPathExtension = de::from_bytes(&mut bytes)
                    .map_err(|_| StatusReply::new(StatusCode::BadMessage))?;
                let expanded = if ext.path == "~" || ext.path.starts_with("~/") {
                    let rest = ext.path.trim_start_matches('~').trim_start_matches('/');
                    if rest.is_empty() {
                        self.root.clone()
                    } else {
                        self.root.join(rest)
                    }
                } else {
                    self.resolve(&ext.path)
                };
                Ok(Packet::Name(Name {
                    id,
                    files: vec![File::dummy(self.remote_path(&expanded))],
                }))
            }
            _ => Err(StatusCode::OpUnsupported.into()),
        }
    }
}

fn ok_status(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn io_to_status(err: std::io::Error) -> StatusReply {
    let code = match err.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    };
    code.with_message(err.to_string())
}

fn metadata_to_attrs(meta: &std::fs::Metadata) -> FileAttributes {
    let mut attrs = FileAttributes::from(meta);
    #[cfg(unix)]
    {
        attrs.permissions = Some(meta.mode());
        attrs.uid = Some(meta.uid());
        attrs.gid = Some(meta.gid());
    }
    attrs.size = Some(meta.len());
    attrs.mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as u32);
    attrs.atime = meta
        .accessed()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as u32);
    attrs
}

fn apply_attrs(path: &Path, attrs: &FileAttributes) -> Result<(), StatusReply> {
    #[cfg(unix)]
    if let Some(perm) = attrs.permissions {
        std::fs::set_permissions(path, Permissions::from_mode(perm & 0o7777))
            .map_err(io_to_status)?;
    }
    if attrs.atime.is_some() || attrs.mtime.is_some() {
        let f = OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(io_to_status)?;
        let mut times = std::fs::FileTimes::new();
        if let Some(a) = attrs.atime {
            times = times.set_accessed(UNIX_EPOCH + std::time::Duration::from_secs(u64::from(a)));
        }
        if let Some(m) = attrs.mtime {
            times = times.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(u64::from(m)));
        }
        f.set_times(times).map_err(io_to_status)?;
    }
    Ok(())
}
