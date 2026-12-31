use crate::auth::{AuthCredentials, authenticate_handle};
use crate::error_map::{map_russh_error, map_sftp_error};
use crate::known_hosts::KnownHostsVerifier;
use crate::ssh_config::ResolvedSftpConfig;
use core_model::{CoreError, CoreResult};
use core_proto::{CommandOutput, InteractionHandler};
use russh::client::{Config, Handle, Handler, connect_stream};
use russh::keys::PublicKeyOrCertificate;
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::RawSftpSession;
use russh_sftp::extensions;
use russh_sftp::protocol::Version;
use std::borrow::Cow;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Error wrapper satisfying `russh::client::Handler::Error: From<russh::Error>` while
/// keeping `core-model` decoupled from `russh`.
#[derive(Debug)]
pub struct SshHandlerError(pub CoreError);

impl From<russh::Error> for SshHandlerError {
    fn from(value: russh::Error) -> Self {
        Self(map_russh_error(value))
    }
}

impl From<CoreError> for SshHandlerError {
    fn from(value: CoreError) -> Self {
        Self(value)
    }
}

impl From<SshHandlerError> for CoreError {
    fn from(value: SshHandlerError) -> Self {
        value.0
    }
}

/// `russh::client::Handler` delegating server host key verification to `KnownHostsVerifier`.
pub struct SshClientHandler {
    verifier: KnownHostsVerifier,
}

impl Handler for SshClientHandler {
    type Error = SshHandlerError;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        self.verifier
            .verify(server_public_key)
            .await
            .map_err(SshHandlerError)
    }
}

/// Async stream bridging a spawned `ProxyCommand` child's stdin/stdout.
pub struct ProxyCommandStream {
    stdin: ChildStdin,
    stdout: ChildStdout,
    child: Child,
}

impl ProxyCommandStream {
    pub(crate) fn stdio(mut cmd: Command) -> CoreResult<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        Ok(Self {
            stdin: child.stdin.take().expect("piped stdin"),
            stdout: child.stdout.take().expect("piped stdout"),
            child,
        })
    }
}

impl AsyncRead for ProxyCommandStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProxyCommandStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

impl Drop for ProxyCommandStream {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Authenticated SSH transport connection capable of multiplexing SFTP & exec channels.
pub struct SshConnection {
    handle: Arc<Handle<SshClientHandler>>,
    pub config: ResolvedSftpConfig,
    /// Keeps intermediate `ProxyJump` connections alive for the lifetime of this connection.
    _jump_chain: Vec<SshConnection>,
}

impl SshConnection {
    /// Connects and authenticates over direct TCP, `ProxyCommand`, or multi-hop `ProxyJump`.
    pub async fn connect(
        cfg: ResolvedSftpConfig,
        creds: &AuthCredentials,
        interaction: Arc<dyn InteractionHandler>,
    ) -> CoreResult<Self> {
        let mut jump_chain: Vec<SshConnection> = Vec::new();

        // 1. Establish hop-by-hop ProxyJump chain if configured.
        // A target password must never be tried against an intermediate host.
        let hop_creds = AuthCredentials::default();
        for hop_cfg in cfg.jump_chain()? {
            let next = if let Some(prev) = jump_chain.last() {
                let channel = prev
                    .handle
                    .channel_open_direct_tcpip(
                        &hop_cfg.hostname,
                        hop_cfg.port as u32,
                        "127.0.0.1",
                        0,
                    )
                    .await
                    .map_err(map_russh_error)?;
                connect_over_stream(
                    hop_cfg,
                    channel.into_stream(),
                    &hop_creds,
                    &interaction,
                    Vec::new(),
                )
                .await?
            } else {
                connect_direct_or_proxy_cmd(hop_cfg, &hop_creds, &interaction).await?
            };
            jump_chain.push(next);
        }

        // 2. Connect to the target host (through last jump hop, ProxyCommand, or direct TCP).
        if let Some(last_hop) = jump_chain.last() {
            let channel = last_hop
                .handle
                .channel_open_direct_tcpip(&cfg.hostname, cfg.port as u32, "127.0.0.1", 0)
                .await
                .map_err(map_russh_error)?;
            connect_over_stream(cfg, channel.into_stream(), creds, &interaction, jump_chain).await
        } else {
            connect_direct_or_proxy_cmd(cfg, creds, &interaction).await
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.handle.is_closed()
    }

    /// Opens a fresh SFTP subsystem channel and completes `SSH_FXP_INIT` + `limits@openssh.com`.
    pub async fn open_sftp_raw(&self) -> CoreResult<(RawSftpSession, Version)> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(map_russh_error)?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(map_russh_error)?;

        let mut raw = RawSftpSession::new(channel.into_stream());
        let timeout_secs = self.config.connect_timeout.as_secs().max(15);
        raw.set_timeout(timeout_secs);

        let version = raw.init().await.map_err(map_sftp_error)?;
        if version
            .extensions
            .get(extensions::LIMITS)
            .is_some_and(|v| v == "1")
        {
            if let Ok(ext) = raw.limits().await {
                raw.set_limits(ext.into());
            }
        }
        Ok((raw, version))
    }

    /// Executes a non-interactive shell command over an SSH exec channel.
    pub async fn exec_command(&self, command: &str) -> CoreResult<CommandOutput> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(map_russh_error)?;
        channel.exec(true, command).await.map_err(map_russh_error)?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = None;

        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, ext } if ext == 1 => {
                    stderr.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    exit_code = Some(exit_status);
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }

        Ok(CommandOutput {
            exit_code,
            stdout,
            stderr,
        })
    }

    pub async fn disconnect(&self) -> CoreResult<()> {
        self.handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await
            .map_err(map_russh_error)
    }
}

async fn connect_direct_or_proxy_cmd(
    cfg: ResolvedSftpConfig,
    creds: &AuthCredentials,
    interaction: &Arc<dyn InteractionHandler>,
) -> CoreResult<SshConnection> {
    if let Some(cmd_tpl) = cfg.proxy_command.clone() {
        let mut child = proxy_command(&cmd_tpl, &cfg.hostname, cfg.port, &cfg.username)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| CoreError::Config(format!("spawn ProxyCommand: {e}")))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::Config("ProxyCommand missing stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::Config("ProxyCommand missing stdout".into()))?;

        let stream = ProxyCommandStream {
            stdin,
            stdout,
            child,
        };
        connect_over_stream(cfg, stream, creds, interaction, Vec::new()).await
    } else {
        let addr = format!("{}:{}", cfg.hostname, cfg.port);
        let tcp = tokio::time::timeout(
            cfg.connect_timeout,
            TcpStream::connect((cfg.hostname.as_str(), cfg.port)),
        )
        .await
        .map_err(|_| CoreError::Timeout(format!("TCP connect to {addr} timed out")))?
        .map_err(|e| CoreError::Disconnected(format!("TCP connect to {addr}: {e}")))?;
        let _ = tcp.set_nodelay(true);
        connect_over_stream(cfg, tcp, creds, interaction, Vec::new()).await
    }
}

async fn connect_over_stream<S>(
    cfg: ResolvedSftpConfig,
    stream: S,
    creds: &AuthCredentials,
    interaction: &Arc<dyn InteractionHandler>,
    jump_chain: Vec<SshConnection>,
) -> CoreResult<SshConnection>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut russh_cfg = Config {
        nodelay: true,
        window_size: 4 * 1024 * 1024,
        maximum_packet_size: 32768,
        keepalive_interval: cfg.keepalive_interval,
        keepalive_max: cfg.keepalive_max,
        inactivity_timeout: Some(cfg.connect_timeout.max(std::time::Duration::from_secs(120))),
        ..Default::default()
    };

    if cfg.compression {
        russh_cfg.preferred.compression = Cow::Borrowed(&[
            russh::compression::ZLIB_LEGACY,
            russh::compression::ZLIB,
            russh::compression::NONE,
        ]);
    }

    let verifier = KnownHostsVerifier {
        host: cfg.hostname.clone(),
        port: cfg.port,
        known_hosts_path: cfg.known_hosts_path.clone(),
        interaction: Arc::clone(interaction),
    };
    let handler = SshClientHandler { verifier };

    let mut handle = tokio::time::timeout(
        cfg.connect_timeout,
        connect_stream(Arc::new(russh_cfg), stream, handler),
    )
    .await
    .map_err(|_| {
        CoreError::Timeout(format!(
            "SSH handshake with {}:{} timed out",
            cfg.hostname, cfg.port
        ))
    })?
    .map_err(CoreError::from)?;

    authenticate_handle(&mut handle, &cfg, creds, interaction).await?;

    Ok(SshConnection {
        handle: Arc::new(handle),
        config: cfg,
        _jump_chain: jump_chain,
    })
}

#[cfg(not(windows))]
fn proxy_command(template: &str, host: &str, port: u16, user: &str) -> CoreResult<Command> {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(expand_proxy_command(template, host, port, user));
    Ok(cmd)
}

#[cfg(windows)]
fn proxy_command(template: &str, host: &str, port: u16, user: &str) -> CoreResult<Command> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    // Split first so substitutions stay in a single argument, even when they
    // contain whitespace. Spawn the proxy executable directly without cmd.exe.
    let template = template.trim();
    if template.is_empty() || template.contains('\0') {
        return Err(CoreError::Config("invalid ProxyCommand".into()));
    }
    let wide: Vec<_> = template.encode_utf16().chain([0]).collect();
    let mut argc = 0;
    // SAFETY: input is NUL-terminated. The API allocates argc pointers and
    // their NUL-terminated strings in one block released with LocalFree.
    let args = unsafe {
        let argv = CommandLineToArgvW(wide.as_ptr(), &mut argc);
        if argv.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let args: Vec<_> = std::slice::from_raw_parts(argv, argc as usize)
            .iter()
            .map(|&ptr| {
                let mut len = 0;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
            })
            .collect();
        LocalFree(argv.cast());
        args
    };
    let Some((program, args)) = args.split_first().filter(|(s, _)| !s.is_empty()) else {
        return Err(CoreError::Config("missing ProxyCommand program".into()));
    };
    let mut cmd = Command::new(program);
    cmd.creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args(
            args.iter()
                .map(|arg| expand_proxy_command(arg, host, port, user)),
        );
    Ok(cmd)
}

#[cfg(windows)]
#[test]
fn windows_proxy_uses_native_quoting_and_keeps_substitutions_in_one_argument() {
    let command = proxy_command(
        r#""C:\Program Files\proxy.exe" -W "%h:%p" %r"#,
        "host",
        22,
        "test user & other",
    )
    .unwrap();
    let cmd = command.as_std();
    assert_eq!(cmd.get_program(), r"C:\Program Files\proxy.exe");
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        ["-W", "host:22", "test user & other"]
    );
    assert!(proxy_command("", "host", 22, "user").is_err());
}

fn expand_proxy_command(template: &str, host: &str, port: u16, user: &str) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('h') => out.push_str(host),
                Some('p') => out.push_str(&port.to_string()),
                Some('r') => out.push_str(user),
                Some('%') => out.push('%'),
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
