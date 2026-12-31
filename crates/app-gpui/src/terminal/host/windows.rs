//! A ConPTY host uses the same attach, replay and control protocol as macOS.
use super::*;
use crate::terminal::askpass::Broker;
use polling::{Event, Events, PollMode, Poller};
use std::{
    os::windows::io::{AsRawSocket, BorrowedSocket, RawSocket},
    sync::Arc,
};
use tty::{EventedPty, EventedReadWrite};
use uds_windows::UnixListener;

// Alacritty reserves keys 1 and 2 for its child and I/O completions.
const ACCEPT: usize = 3;
const CLIENT: usize = 4;
const ASKPASS: usize = 5;

impl AsRawSocket for Broker {
    fn as_raw_socket(&self) -> RawSocket {
        self.listener.as_raw_socket()
    }
}

struct Watched<T: AsRawSocket> {
    socket: T,
    poller: Arc<Poller>,
    event: Event,
}

impl<T: AsRawSocket> Watched<T> {
    fn new(socket: T, key: usize, poller: &Arc<Poller>) -> io::Result<Self> {
        let event = Event::readable(key);
        // The wrapper owns this socket until Drop has unregistered it.
        unsafe { poller.add(&socket, event)? };
        Ok(Self {
            socket,
            poller: poller.clone(),
            event,
        })
    }

    fn borrowed(&self) -> BorrowedSocket<'_> {
        // uds_windows::UnixListener only implements AsRawSocket.
        unsafe { BorrowedSocket::borrow_raw(self.socket.as_raw_socket()) }
    }

    fn rearm(&self) -> io::Result<()> {
        self.poller.modify(self.borrowed(), self.event)
    }
}

impl<T: AsRawSocket> Drop for Watched<T> {
    fn drop(&mut self) {
        let _ = self.poller.delete(self.borrowed());
    }
}

pub fn main(id: Uuid) -> io::Result<()> {
    let mut opts: Launch = serde_json::from_reader(io::stdin().lock())?;
    let path = socket(id)?;
    let mut broker = None;
    if std::path::Path::new(&opts.program)
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("ssh.exe"))
    {
        broker = Broker::prepare(&mut opts, path.with_extension("ask"))?;
        opts.args.insert(0, "-oExitOnForwardFailure=yes".into());
    }
    let mut pty = open_pty(opts)?;
    let listener = UnixListener::bind(&path)?;
    println!("ready");
    let result = serve_session(&mut pty, listener, broker);
    let _ = fs::remove_file(path);
    result
}

fn open_pty(opts: Launch) -> io::Result<tty::Pty> {
    // Alacritty quotes argv[1..] but copies the program verbatim into the
    // CreateProcessW command line. Quote the executable separately.
    if opts.program.contains(['"', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid program",
        ));
    }
    tty::new(
        &tty::Options {
            shell: Some(tty::Shell::new(format!("\"{}\"", opts.program), opts.args)),
            working_directory: opts.cwd,
            env: opts.env,
            escape_args: true,
            ..Default::default()
        },
        DEFAULT_SIZE,
        0,
    )
}

fn serve_session(
    pty: &mut tty::Pty,
    listener: UnixListener,
    broker: Option<Broker>,
) -> io::Result<()> {
    let poller = Arc::new(Poller::new()?);
    let listener = Watched::new(listener, ACCEPT, &poller)?;
    let mut broker = broker
        .map(|b| Watched::new(b, ASKPASS, &poller))
        .transpose()?;
    let mut events = Events::new();
    let mut client: Option<Watched<Stream>> = None;
    let mut history = Some(VecDeque::with_capacity(REPLAY));
    let mut pending = VecDeque::<u8>::new();
    let mut keep = false;
    let started = Instant::now();
    let mut detached = started;
    let mut drain_until: Option<Instant> = None;
    let mut buf = [0u8; CHUNK];
    // No source outlives its PTY. Always unregister before returning.
    unsafe { pty.register(&poller, Event::readable(0), PollMode::Oneshot)? };
    let result = (|| -> io::Result<()> {
        loop {
            events.clear();
            let timeout = match drain_until {
                Some(end) => Some(end.saturating_duration_since(Instant::now())),
                None => (client.is_none() || broker.is_some()).then_some(Duration::from_secs(1)),
            };
            poller.wait(&mut events, timeout)?;
            if client.is_none()
                && detached.elapsed() > if keep { IDLE } else { Duration::from_secs(10) }
            {
                return Ok(());
            }
            if started.elapsed() > Duration::from_secs(90) {
                broker = None;
            }
            for event in events.iter() {
                match event.key {
                    ACCEPT => {
                        let (mut stream, _) = listener.socket.accept()?;
                        listener.rearm()?;
                        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
                        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
                        if client.is_some() {
                            let _ = stream.write_all(&[0]);
                        } else if stream
                            .write_all(&[1])
                            .and_then(|_| write_replay(&mut stream, history.as_ref()))
                            .is_ok()
                        {
                            client = Some(Watched::new(stream, CLIENT, &poller)?);
                        }
                    }
                    CLIENT => {
                        let Some(c) = client.as_mut() else { continue };
                        match read_client_msg(&mut c.socket) {
                            Err(_) if keep => {
                                client = None;
                                detached = Instant::now();
                                continue;
                            }
                            Err(_) | Ok(ClientMsg::Close) => return Ok(()),
                            Ok(ClientMsg::Input(bytes)) => pending.extend(bytes),
                            Ok(ClientMsg::Edit(_edit, fallback)) => pending.extend(fallback),
                            Ok(ClientMsg::Resize(size)) => {
                                if (1..=32767).contains(&size.num_lines)
                                    && (1..=32767).contains(&size.num_cols)
                                {
                                    pty.on_resize(size);
                                }
                            }
                            Ok(ClientMsg::Keep(value)) => {
                                keep = value;
                                if keep {
                                    history.get_or_insert_with(|| VecDeque::with_capacity(REPLAY));
                                } else {
                                    history = None;
                                }
                            }
                        }
                        if pending.len() < REPLAY {
                            c.rearm()?;
                        }
                    }
                    ASKPASS => {
                        if let Some(b) = broker.as_ref() {
                            if pty
                                .child_watcher()
                                .pid()
                                .is_some_and(|pid| b.socket.respond(pid.get()).unwrap_or(false))
                            {
                                broker = None;
                            } else {
                                b.rearm()?;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let paused = pending.len() >= REPLAY;
            while !pending.is_empty() {
                let n = pty.writer().write(pending.as_slices().0)?;
                if n == 0 {
                    break;
                }
                pending.drain(..n);
            }
            if paused
                && pending.len() < REPLAY
                && let Some(c) = &client
            {
                c.rearm()?;
            }
            // A zero-length Alacritty read means "would block" on Windows.
            // Bound each pass so a noisy program cannot starve client input.
            for _ in 0..16 {
                let n = pty.reader().read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if let Some(history) = &mut history {
                    history.drain(..(history.len() + n).saturating_sub(REPLAY));
                    history.extend(&buf[..n]);
                }
                if let Some(c) = client.as_mut()
                    && c.socket.write_all(&buf[..n]).is_err()
                {
                    client = None;
                    detached = Instant::now();
                    if !keep {
                        return Ok(());
                    }
                }
            }
            // ConPTY renders asynchronously. The process exit event can arrive
            // before the final screen update, especially for short SSH commands.
            if drain_until.is_none() && pty.next_child_event().is_some() {
                drain_until = Some(Instant::now() + Duration::from_millis(200));
            }
            if drain_until.is_some_and(|end| Instant::now() >= end) {
                return Ok(());
            }
            let interest = if pending.is_empty() {
                Event::readable(0)
            } else {
                Event::all(0)
            };
            pty.reregister(&poller, interest, PollMode::Oneshot)?;
        }
    })();
    pty.deregister(&poller)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(stream: &mut Stream, text: &str) {
        let mut output = Vec::new();
        let mut buf = [0u8; CHUNK];
        while output.len() < REPLAY {
            let n = stream.read(&mut buf).unwrap_or_default();
            if n == 0 {
                break;
            }
            output.extend_from_slice(&buf[..n]);
            if output
                .windows(text.len())
                .any(|window| window == text.as_bytes())
            {
                return;
            }
        }
        panic!(
            "ConPTY did not emit {text}: {:?}",
            String::from_utf8_lossy(&output)
        );
    }

    fn send(stream: &mut Stream, command: &str) {
        let mut frame = vec![1];
        frame.extend((command.len() as u16).to_be_bytes());
        frame.extend(command.as_bytes());
        stream.write_all(&frame).unwrap();
    }

    #[test]
    fn powershell_conpty_handles_resize_disconnect_and_replay() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("terminal");
        let listener = UnixListener::bind(&path).unwrap();
        let mut opts = crate::terminal::shell::launch(None, Some(dir.path().to_owned())).unwrap();
        opts.args.insert(0, "-NoProfile".into());
        opts.args.last_mut().unwrap().insert_str(
            0,
            "Remove-Module PSReadLine -ErrorAction SilentlyContinue\n",
        );
        let mut pty = open_pty(opts).unwrap();
        let host = std::thread::spawn(move || serve_session(&mut pty, listener, None).unwrap());
        let connect = || {
            let mut stream = Stream::connect(&path).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            let mut response = [0];
            stream.read_exact(&mut response).unwrap();
            (response[0], stream)
        };
        let (status, mut client) = connect();
        assert_eq!(status, 1);
        assert_eq!(connect().0, 0);
        let mut history = Vec::new();
        read_replay(&mut client, &mut [0; CHUNK], |b| {
            history.extend_from_slice(b)
        })
        .unwrap();
        client
            .write_all(&[3, 2, 0, 25, 0, 85, 0, 9, 0, 21])
            .unwrap();
        if !String::from_utf8_lossy(&history).contains("OreoTerm/ps/") {
            wait_for(&mut client, "OreoTerm/ps/");
        }
        send(
            &mut client,
            "[Console]::WriteLine(('win'+'pty:{0}x{1}' -f [Console]::WindowWidth, [Console]::WindowHeight))\r",
        );
        wait_for(&mut client, "winpty:85x25");
        drop(client);
        let mut resumed = (0..40)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(25));
                let (status, stream) = connect();
                (status == 1).then_some(stream)
            })
            .expect("failed to reattach ConPTY");
        history.clear();
        read_replay(&mut resumed, &mut [0; CHUNK], |b| {
            history.extend_from_slice(b)
        })
        .unwrap();
        assert!(String::from_utf8_lossy(&history).contains("winpty:85x25"));
        send(&mut resumed, "[Console]::WriteLine('re'+'attached')\r");
        wait_for(&mut resumed, "reattached");
        resumed.write_all(&[0]).unwrap();
        host.join().unwrap();
    }
}
