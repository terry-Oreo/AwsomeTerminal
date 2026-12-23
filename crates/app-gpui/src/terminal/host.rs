//! One PTY per helper process. Only the current user's private socket directory
//! is used. Neither the byte replay buffer nor shell commands are saved to disk.
use crate::i18n::tr;
use alacritty_terminal::{
    event::{OnResize, WindowSize},
    tty,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, Read, Write},
    os::fd::AsRawFd,
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub struct Launch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) login: Option<super::askpass::Login>,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: std::collections::HashMap<String, String>,
}

pub const DEFAULT_SIZE: WindowSize = WindowSize {
    num_lines: 30,
    num_cols: 100,
    cell_width: 9,
    cell_height: 21,
};
const REPLAY: usize = 2 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(24 * 60 * 60);

pub(super) fn private_dir() -> io::Result<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let dir = PathBuf::from(format!("/private/tmp/mysftp-pty-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "PTY directory is not private",
        ));
    }
    Ok(dir)
}

pub(super) fn socket(id: Uuid) -> io::Result<PathBuf> {
    Ok(private_dir()?.join(id.to_string()))
}

pub fn attach(id: Uuid) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(socket(id)?)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut ok = [0];
    stream.read_exact(&mut ok)?;
    if ok != [1] {
        return Err(io::Error::other(tr("会话已在其他窗口打开")));
    }
    stream.set_read_timeout(None)?;
    Ok(stream)
}

pub fn launch(opts: &Launch) -> io::Result<(Uuid, UnixStream)> {
    let id = Uuid::new_v4();
    let mut child = Command::new(std::env::current_exe()?)
        .args(["--pty-host", &id.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    serde_json::to_writer(child.stdin.take().unwrap(), opts)?;
    let mut line = String::new();
    io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    if line.trim() != "ready" {
        return Err(io::Error::other(tf!(
            "PTY 启动失败 {line}",
            "Could not start PTY {line}"
        )));
    }
    Ok((id, attach(id)?))
}

pub fn main(id: Uuid) -> io::Result<()> {
    let mut opts: Launch = serde_json::from_reader(io::stdin().lock())?;
    let path = socket(id)?;
    let control = path.with_extension("ssh");
    let control_path = control.to_string_lossy().into_owned();
    let mut broker = None;
    let ssh = opts.program == "/usr/bin/ssh";
    if ssh {
        broker = super::askpass::Broker::prepare(&mut opts, path.with_extension("ask"))?;
        opts.args.splice(
            0..0,
            [
                // App-launched forwards belong to this PTY. Report bind failures
                // in the terminal and never leave a forked master after tab close.
                "-oExitOnForwardFailure=yes".into(),
                "-oForkAfterAuthentication=no".into(),
                "-oControlMaster=yes".into(),
                "-oControlPersist=no".into(),
                "-S".into(),
                control_path,
            ],
        );
    } else {
        opts.env.insert("OREOTERM_CONTROL".into(), control_path);
    }
    let mut pty = tty::new(
        &tty::Options {
            shell: Some(tty::Shell::new(opts.program, opts.args)),
            working_directory: opts.cwd,
            env: opts.env,
            ..Default::default()
        },
        DEFAULT_SIZE,
        0,
    )?;
    let listener = UnixListener::bind(&path)?;
    println!("ready");
    let result = serve_session(&mut pty, &listener, broker);
    let _ = fs::remove_file(path);
    if ssh {
        finish_ssh(&pty);
    }
    let _ = fs::remove_file(control);
    result
}

// Pty::drop sends HUP and then waits without draining the master. OpenSSH
// may still be flushing terminal output while it restores the tty on exit.
fn finish_ssh(pty: &tty::Pty) {
    let pid = pty.child().id();
    let mut master = pty.file();
    let mut buf = [0u8; 8192];
    let start = Instant::now();
    // This helper owns a single child. WNOWAIT keeps its PID reserved until
    // Pty::drop reaps it. Never signal a process group or a detached session.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGHUP);
    }
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if rc < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if unsafe { info.si_pid() } != 0 {
            return;
        }
        if start.elapsed() >= Duration::from_secs(2) {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
            return;
        }
        if !matches!(master.read(&mut buf), Ok(n) if n > 0) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn watch(fd: i32, events: i16) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}
enum ClientMsg {
    Close,
    Input(Vec<u8>),
    Edit(Vec<u8>, Vec<u8>),
    Resize(WindowSize),
    Keep(bool),
}

fn read_client_msg(c: &mut impl Read) -> io::Result<ClientMsg> {
    let mut kind = [0];
    c.read_exact(&mut kind)?;
    match kind[0] {
        0 => Ok(ClientMsg::Close),
        5 => {
            let mut sizes = [0; 4];
            c.read_exact(&mut sizes)?;
            let [a, b, c1, d] = sizes;
            let mut edit = vec![0; u16::from_be_bytes([a, b]) as usize];
            let mut fallback = vec![0; u16::from_be_bytes([c1, d]) as usize];
            c.read_exact(&mut edit)?;
            c.read_exact(&mut fallback)?;
            Ok(ClientMsg::Edit(edit, fallback))
        }
        1 => {
            let mut n = [0; 2];
            c.read_exact(&mut n)?;
            let n = u16::from_be_bytes(n) as usize;
            let mut bytes = vec![0; n];
            c.read_exact(&mut bytes)?;
            Ok(ClientMsg::Input(bytes))
        }
        2 => {
            let mut bytes = [0; 8];
            c.read_exact(&mut bytes)?;
            let [num_lines, num_cols, cell_width, cell_height] =
                [0, 2, 4, 6].map(|i| u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            Ok(ClientMsg::Resize(WindowSize {
                num_lines,
                num_cols,
                cell_width,
                cell_height,
            }))
        }
        3 => Ok(ClientMsg::Keep(true)),
        4 => Ok(ClientMsg::Keep(false)),
        _ => Ok(ClientMsg::Close),
    }
}

#[cfg(test)]
pub(super) fn serve(pty: &mut tty::Pty, listener: &UnixListener) -> io::Result<()> {
    serve_session(pty, listener, None)
}

fn serve_session(
    pty: &mut tty::Pty,
    listener: &UnixListener,
    mut broker: Option<super::askpass::Broker>,
) -> io::Result<()> {
    let started = Instant::now();
    let mut client: Option<UnixStream> = None;
    // Buffer early shell output until the first client receives it and sends
    // its restore preference. Live scrollback belongs to the terminal grid.
    let mut history = Some(VecDeque::with_capacity(REPLAY));
    let mut pending = VecDeque::<u8>::new();
    let mut keep = false;
    let mut detached = Instant::now();
    let mut buf = [0u8; 32768];
    loop {
        let mut fds = [
            watch(listener.as_raw_fd(), libc::POLLIN),
            watch(
                pty.file().as_raw_fd(),
                libc::POLLIN | if pending.is_empty() { 0 } else { libc::POLLOUT },
            ),
            watch(client.as_ref().map_or(-1, AsRawFd::as_raw_fd), libc::POLLIN),
            watch(
                broker.as_ref().map_or(-1, |b| b.listener.as_raw_fd()),
                libc::POLLIN,
            ),
        ];
        // All descriptors remain open throughout poll. The helper has one thread.
        let result = unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as _,
                if client.is_some() && broker.is_none() {
                    -1
                } else {
                    1000
                },
            )
        };
        if result < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if client.is_none()
            && detached.elapsed() > if keep { IDLE } else { Duration::from_secs(10) }
        {
            break;
        }
        if let Some(server) = &broker
            && (started.elapsed() > Duration::from_secs(90)
                || (fds[3].revents != 0 && server.respond(pty.child().id()).unwrap_or(false)))
        {
            broker = None;
        }
        if fds[2].revents != 0 {
            let c = client.as_mut().unwrap();
            match read_client_msg(c) {
                Err(_) => {
                    client = None;
                    detached = Instant::now();
                    if !keep {
                        break;
                    }
                }
                Ok(ClientMsg::Close) => break,
                Ok(ClientMsg::Input(bytes)) => pending.extend(bytes),
                Ok(ClientMsg::Edit(edit, fallback)) => {
                    // A foreground job or canonical-mode read owns the tty now.
                    // Never send it synthesized line editor operations.
                    let fd = pty.file().as_raw_fd();
                    let mut attrs = std::mem::MaybeUninit::uninit();
                    let editing = unsafe {
                        libc::tcgetpgrp(fd) == pty.child().id() as libc::pid_t
                            && libc::tcgetattr(fd, attrs.as_mut_ptr()) == 0
                            && attrs.assume_init().c_lflag & (libc::ICANON | libc::ECHO) == 0
                    };
                    pending.extend(if editing { edit } else { fallback });
                }
                Ok(ClientMsg::Resize(size)) => pty.on_resize(size),
                Ok(ClientMsg::Keep(value)) => {
                    keep = value;
                    if keep {
                        history.get_or_insert_with(|| VecDeque::with_capacity(REPLAY));
                    } else {
                        history = None;
                    }
                }
            }
        }
        if fds[0].revents != 0 {
            let (mut c, _) = listener.accept()?;
            c.set_read_timeout(Some(Duration::from_secs(3)))?;
            c.set_write_timeout(Some(Duration::from_secs(5)))?;
            if client.is_some() {
                let _ = c.write_all(&[0]);
                continue;
            }
            let data = history
                .as_mut()
                .map(VecDeque::make_contiguous)
                .unwrap_or_default();
            if c.write_all(&[1])
                .and_then(|_| c.write_all(&(data.len() as u32).to_be_bytes()))
                .and_then(|_| c.write_all(data))
                .is_ok()
            {
                client = Some(c);
            }
        }
        if fds[1].revents & libc::POLLOUT != 0 {
            match pty.file().write(pending.as_slices().0) {
                Ok(n) => {
                    pending.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        if fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            let n = match pty.file().read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(_) => break,
            };
            if let Some(history) = &mut history {
                history.drain(..(history.len() + n).saturating_sub(REPLAY));
                history.extend(&buf[..n]);
            }
            if let Some(c) = client.as_mut()
                && c.write_all(&buf[..n]).is_err()
            {
                client = None;
                detached = Instant::now();
                if !keep {
                    break;
                }
            }
        }
    }
    Ok(())
}

pub fn read_replay(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    stream.read_exact(&mut len)?;
    let mut data = vec![0; (u32::from_be_bytes(len) as usize).min(REPLAY)];
    stream.read_exact(&mut data)?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_messages_decode_and_reject_truncated_frames() {
        let mut cursor = io::Cursor::new(vec![0u8]);
        assert!(matches!(read_client_msg(&mut cursor), Ok(ClientMsg::Close)));

        let mut input = vec![1u8, 0, 3];
        input.extend_from_slice(b"abc");
        let mut cursor = io::Cursor::new(input);
        match read_client_msg(&mut cursor).unwrap() {
            ClientMsg::Input(b) => assert_eq!(b, b"abc"),
            _ => panic!("expected input"),
        }

        let mut resize = vec![2u8];
        for n in [40u16, 120, 9, 22] {
            resize.extend(n.to_be_bytes());
        }
        let mut cursor = io::Cursor::new(resize);
        match read_client_msg(&mut cursor).unwrap() {
            ClientMsg::Resize(sz) => {
                assert_eq!(
                    (sz.num_lines, sz.num_cols, sz.cell_width, sz.cell_height),
                    (40, 120, 9, 22)
                );
            }
            _ => panic!("expected resize"),
        }

        assert!(matches!(
            read_client_msg(&mut io::Cursor::new([3u8])),
            Ok(ClientMsg::Keep(true))
        ));
        assert!(matches!(
            read_client_msg(&mut io::Cursor::new([4u8])),
            Ok(ClientMsg::Keep(false))
        ));
        assert!(read_client_msg(&mut io::Cursor::new([1u8, 0, 5, b'a'])).is_err());
        assert!(read_client_msg(&mut io::Cursor::new([2u8, 0, 10])).is_err());
        assert!(read_client_msg(&mut io::Cursor::new([])).is_err());
    }
}
