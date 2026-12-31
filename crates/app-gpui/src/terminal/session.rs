use super::host::{self, Launch, Stream};
use super::line_edit::Editor;
use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point},
    sync::FairMutex,
    term::{Config, TermMode},
    vte::ansi::Processor,
};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    io::{Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Clone)]
pub struct Listener {
    send: mpsc::UnboundedSender<SessionEvent>,
    replaying: Arc<AtomicBool>,
    editor: Arc<Editor>,
    pending: Arc<std::sync::Mutex<Vec<Event>>>,
}

/// A shell marker carries its absolute row, independent of when the UI drains it.
pub(super) type SessionEvent = (Event, Option<i64>);
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::Title(title) = &event
            && self.editor.marker(title)
        {
            return;
        }
        #[cfg(windows)]
        if let Event::Title(title) = &event
            && let Some(markers) = super::shell::prompt_markers(title)
        {
            self.pending
                .lock()
                .unwrap()
                .extend(markers.map(Event::Title));
            return;
        }
        if let Event::Title(title) = &event
            && (title.starts_with("OreoTerm/") || title.starts_with("MySftp/"))
        {
            self.pending.lock().unwrap().push(event);
            return;
        }
        if self.replaying.load(Ordering::Relaxed)
            && !matches!(event, Event::Title(_) | Event::ResetTitle)
        {
            return;
        }
        // Clipboard access is exclusively initiated by the user.
        if matches!(
            event,
            Event::Wakeup
                | Event::Exit
                | Event::ChildExit(_)
                | Event::Title(_)
                | Event::ResetTitle
                | Event::PtyWrite(_)
                | Event::TextAreaSizeRequest(_)
                | Event::ColorRequest(..)
        ) {
            let _ = self.send.send((event, None));
        }
    }
}

#[derive(Clone, Copy)]
pub struct GridSize(pub WindowSize);
impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.0.num_lines as usize
    }
    fn columns(&self) -> usize {
        self.0.num_cols as usize
    }
}

pub struct Session {
    pub(super) editor: Arc<Editor>,
    pub term: Arc<FairMutex<Term<Listener>>>,
    tx: std::sync::mpsc::Sender<Vec<u8>>,
    pub id: Uuid,
    pub size: WindowSize,
    pub(super) scrolled: Arc<AtomicI64>,
    applied_scroll: i64,
}

fn line_fingerprint(term: &Term<Listener>, line: Line) -> u64 {
    let mut hasher = DefaultHasher::new();
    let cols = term.columns().min(48);
    let grid = term.grid();
    for c in 0..cols {
        grid[Point::new(line, Column(c))].c.hash(&mut hasher);
    }
    hasher.finish()
}

fn advance_and_track_scroll(
    parser: &mut Processor,
    term: &mut Term<Listener>,
    bytes: &[u8],
    scrolled: &AtomicI64,
    listener: &Listener,
) {
    // set_options re-emits the last title outside parsing. It is not a new hook.
    listener.pending.lock().unwrap().clear();
    for chunk in bytes.split_inclusive(|b| *b == 7) {
        advance_chunk(parser, term, chunk, scrolled);
        if chunk.last() == Some(&7) {
            listener.editor.after_bell(term);
        }
        let row = scrolled.load(Ordering::Relaxed) + i64::from(term.grid().cursor.point.line.0);
        for event in listener.pending.lock().unwrap().drain(..) {
            // zsh and fish preexec hooks can run just after the input newline.
            let at_start = term.grid().cursor.point.column.0 == 0;
            let command = matches!(&event, Event::Title(t) if t.starts_with("OreoTerm/cmd/") || t.starts_with("MySftp/cmd/"));
            let marker = row - i64::from(at_start && command && row > 0);
            let _ = listener.send.send((event, Some(marker)));
        }
    }
}

fn advance_chunk(
    parser: &mut Processor,
    term: &mut Term<Listener>,
    bytes: &[u8],
    scrolled: &AtomicI64,
) {
    let track = !term.mode().contains(TermMode::ALT_SCREEN);
    let before_hist = if track { term.grid().history_size() } else { 0 };
    let before_fp = if track {
        Some(line_fingerprint(term, Line(0)))
    } else {
        None
    };
    parser.advance(term, bytes);
    if !track || term.mode().contains(TermMode::ALT_SCREEN) {
        return;
    }
    let after_hist = term.grid().history_size();
    if after_hist > before_hist {
        scrolled.fetch_add((after_hist - before_hist) as i64, Ordering::Relaxed);
    } else if before_hist > 0
        && let Some(fp) = before_fp
        && line_fingerprint(term, Line(0)) != fp
    {
        let limit = after_hist.min(256) as i32;
        for delta in 1..=limit {
            if line_fingerprint(term, Line(-delta)) == fp {
                scrolled.fetch_add(delta as i64, Ordering::Relaxed);
                break;
            }
        }
    }
}

fn terminal_config(scrollback: usize) -> Config {
    let mut config = Config {
        scrolling_history: scrollback.clamp(1_000, 200_000),
        ..Default::default()
    };
    // The UI preference gates blinking separately. An explicit DECSCUSR or
    // DEC mode 12 can still request a steady cursor until the program resets it.
    config.default_cursor_style.blinking = true;
    config
}

impl Session {
    pub fn start(
        launch: Launch,
        restore: Option<Uuid>,
        keep: bool,
        scrollback: usize,
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<SessionEvent>)> {
        let (id, stream) = if let Some(id) = restore {
            (id, host::attach(id)?)
        } else {
            host::launch(&launch)?
        };
        let token = launch
            .env
            .get("OREOTERM_EDIT_TOKEN")
            .cloned()
            .filter(|_| restore.is_none());
        Self::connect_editor(id, stream, keep, scrollback, token)
    }

    #[cfg(test)]
    pub(super) fn connect(
        id: Uuid,
        stream: Stream,
        keep: bool,
        scrollback: usize,
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<SessionEvent>)> {
        Self::connect_editor(id, stream, keep, scrollback, None)
    }

    pub(super) fn connect_editor(
        id: Uuid,
        mut stream: Stream,
        keep: bool,
        scrollback: usize,
        token: Option<String>,
    ) -> std::io::Result<(Self, mpsc::UnboundedReceiver<SessionEvent>)> {
        let editor = Arc::new(Editor::new(token));
        let size = host::DEFAULT_SIZE;
        let (send, rx) = mpsc::unbounded_channel();
        let replaying = Arc::new(AtomicBool::new(true));
        let scrolled = Arc::new(AtomicI64::new(0));
        let listener = Listener {
            send: send.clone(),
            replaying: replaying.clone(),
            editor: editor.clone(),
            pending: Default::default(),
        };
        let config = terminal_config(scrollback);
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &GridSize(size),
            listener.clone(),
        )));
        let (tx, messages) = std::sync::mpsc::channel::<Vec<u8>>();
        let mut writer = stream.try_clone()?;
        let grid = term.clone();
        let scroll_counter = scrolled.clone();
        std::thread::spawn(move || {
            for message in messages {
                if writer.write_all(&message).is_err() {
                    break;
                }
            }
            let _ = writer.shutdown(std::net::Shutdown::Write);
        });
        std::thread::spawn(move || {
            let mut parser: Processor = Processor::new();
            // Reuse one buffer and parser across the replay/live boundary, even
            // when it splits a UTF-8 character or a terminal escape sequence.
            let mut buf = [0; host::CHUNK];
            let mut advance = |bytes: &[u8]| {
                advance_and_track_scroll(
                    &mut parser,
                    &mut grid.lock(),
                    bytes,
                    &scroll_counter,
                    &listener,
                );
            };
            if host::read_replay(&mut stream, &mut buf, &mut advance).is_err() {
                let _ = send.send((Event::Exit, None));
                return;
            }
            replaying.store(false, Ordering::Relaxed);
            let _ = send.send((Event::Wakeup, None));
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                advance(&buf[..n]);
                if send.send((Event::Wakeup, None)).is_err() {
                    break;
                }
            }
            let _ = send.send((Event::Exit, None));
        });
        let session = Self {
            editor,
            term,
            tx,
            size,
            id,
            scrolled,
            applied_scroll: 0,
        };
        session.persist(keep);
        Ok((session, rx))
    }

    pub fn scrolled(&self) -> i32 {
        (self.scrolled.load(Ordering::Relaxed) - self.applied_scroll) as i32
    }

    pub(super) fn title_position(&mut self, marker: Option<i64>) -> (i32, i32, i32) {
        let term = self.term.lock();
        let current = self.scrolled.load(Ordering::Relaxed);
        let delta = current - self.applied_scroll;
        self.applied_scroll = current;
        let row = marker.map_or(term.grid().cursor.point.line.0, |r| (r - current) as i32);
        (row, term.topmost_line().0, delta as i32)
    }

    pub fn set_scrollback(&self, lines: usize) {
        self.term.lock().set_options(terminal_config(lines));
    }

    pub fn persist(&self, keep: bool) {
        let _ = self.tx.send(vec![if keep { 3 } else { 4 }]);
    }
    pub fn close(&self) {
        let _ = self.tx.send(vec![0]);
    }
    pub fn resize(&mut self, size: WindowSize) {
        if (
            self.size.num_cols,
            self.size.num_lines,
            self.size.cell_width,
            self.size.cell_height,
        ) == (
            size.num_cols,
            size.num_lines,
            size.cell_width,
            size.cell_height,
        ) {
            return;
        }
        self.size = size;
        {
            let mut term = self.term.lock();
            term.resize(GridSize(size));
            self.editor.resized(&term);
        }
        let mut msg = vec![2];
        for n in [
            size.num_lines,
            size.num_cols,
            size.cell_width,
            size.cell_height,
        ] {
            msg.extend(n.to_be_bytes())
        }
        let _ = self.tx.send(msg);
    }

    pub fn send(&self, text: String) {
        self.send_bytes(text.as_bytes());
    }
    pub fn send_bytes(&self, text: &[u8]) {
        let _ = self.try_send_bytes(text);
    }

    pub(super) fn try_send_bytes(&self, text: &[u8]) -> std::io::Result<()> {
        self.editor.reset();
        self.write_input(text)
    }

    fn write_input(&self, text: &[u8]) -> std::io::Result<()> {
        for chunk in text.chunks(u16::MAX as usize) {
            let mut msg = vec![1];
            msg.extend((chunk.len() as u16).to_be_bytes());
            msg.extend(chunk);
            self.tx
                .send(msg)
                .map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        }
        Ok(())
    }

    pub fn input(&self, text: String) {
        self.typed(&text, &text);
    }

    pub(super) fn arrow(&self, right: bool, cmd: bool, alt: bool, shift: bool) -> bool {
        let mut term = self.term.lock();
        let Some(edit) = self.editor.arrow(&mut term, right, cmd, alt, shift) else {
            return false;
        };
        if !edit.is_empty() {
            let key = if right { "right" } else { "left" };
            let fallback = if cmd {
                None
            } else {
                special_key(
                    key,
                    false,
                    shift,
                    alt,
                    term.mode().contains(TermMode::APP_CURSOR),
                )
            };
            self.guarded(&edit, fallback.as_deref().unwrap_or_default());
        }
        true
    }

    fn guarded(&self, edit: &str, fallback: &str) {
        let mut msg = vec![5];
        msg.extend((edit.len() as u16).to_be_bytes());
        msg.extend((fallback.len() as u16).to_be_bytes());
        msg.extend(edit.as_bytes());
        msg.extend(fallback.as_bytes());
        let _ = self.tx.send(msg);
    }

    fn typed(&self, text: &str, wire: &str) {
        let mut term = self.term.lock();
        let edit = self.editor.input(&term, text, wire);
        term.selection = None;
        if term.grid().display_offset() > 0 {
            term.scroll_display(Scroll::Bottom);
        }
        drop(term);
        if let Some(bytes) = edit {
            self.guarded(&bytes, wire);
        } else {
            let _ = self.write_input(wire.as_bytes());
        }
    }

    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.typed(text, &paste_text(text, bracketed));
    }
}

fn paste_text(text: &str, bracketed: bool) -> String {
    let text = text.replace(['\x1b', '\x03'], "").replace("\r\n", "\n");
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text.replace('\n', "\r")
    }
}

pub fn special_key(
    key: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    app_cursor: bool,
) -> Option<String> {
    let cursor = match key {
        "up" => "A",
        "down" => "B",
        "right" => "C",
        "left" => "D",
        "home" => "H",
        "end" => "F",
        _ => "",
    };
    if !cursor.is_empty() {
        let modifier = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
        return Some(if modifier > 1 {
            format!("\x1b[1;{modifier}{cursor}")
        } else if app_cursor {
            format!("\x1bO{cursor}")
        } else {
            format!("\x1b[{cursor}")
        });
    }
    if ctrl {
        let byte = match key {
            "space" | "@" => 0,
            "?" => 127,
            _ if key.len() == 1
                && (b'@'..=b'_').contains(&key.as_bytes()[0].to_ascii_uppercase()) =>
            {
                key.as_bytes()[0] & 31
            }
            _ => return None,
        };
        return Some((byte as char).to_string());
    }
    Some(
        match key {
            "enter" => "\r",
            "escape" => "\x1b",
            "tab" if shift => "\x1b[Z",
            "tab" => "\t",
            "backspace" if alt => "\x1b\x7f",
            "backspace" => "\x7f",
            "delete" => "\x1b[3~",
            "insert" => "\x1b[2~",
            "pageup" => "\x1b[5~",
            "pagedown" => "\x1b[6~",
            "f1" => "\x1bOP",
            "f2" => "\x1bOQ",
            "f3" => "\x1bOR",
            "f4" => "\x1bOS",
            "f5" => "\x1b[15~",
            "f6" => "\x1b[17~",
            "f7" => "\x1b[18~",
            "f8" => "\x1b[19~",
            "f9" => "\x1b[20~",
            "f10" => "\x1b[21~",
            "f11" => "\x1b[23~",
            "f12" => "\x1b[24~",
            _ => return None,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_markers_keep_output_rows_across_reads_and_replay() {
        use super::super::shell::{ShellEvent, ShellState};
        let prompt = "\x1b]2;OreoTerm/0/2f\x07";
        let command = "\x1b]2;OreoTerm/cmd/6c73\x07";
        let output = "result\r\n".repeat(36);
        for (bash, replay, fragmented) in [
            (false, true, false),
            (false, false, true),
            (true, false, false),
        ] {
            let text = if bash {
                format!("{prompt}$ ls\r\n{output}\x1b]2;OreoTerm/cmd-post/6c73\x07{prompt}$ ")
            } else {
                format!("{prompt}$ ls\r\n{command}{output}{prompt}$ ")
            };
            let (client, mut peer) = crate::terminal::host::stream_pair();
            let replay_len = if replay { text.len() as u32 } else { 0 };
            peer.write_all(&replay_len.to_be_bytes()).unwrap();
            let (mut session, mut rx) =
                Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
            let mut events = Vec::new();
            if fragmented {
                assert!(matches!(rx.blocking_recv(), Some((Event::Wakeup, _))));
                for chunk in text.as_bytes().chunks(11) {
                    peer.write_all(chunk).unwrap();
                    while let Some((event, position)) = rx.blocking_recv() {
                        if matches!(event, Event::Wakeup) {
                            break;
                        }
                        events.push((event, position));
                    }
                }
            } else {
                peer.write_all(text.as_bytes()).unwrap();
            }
            peer.shutdown(std::net::Shutdown::Write).unwrap();
            while let Some((event, position)) = rx.blocking_recv() {
                if matches!(event, Event::Exit) {
                    break;
                }
                events.push((event, position));
            }
            // Deliberately drain hooks only after the cursor has moved and scrolled.
            let mut shell = ShellState::default();
            for (event, position) in events {
                if let Event::Title(title) = event {
                    let (row, top, delta) = session.title_position(position);
                    shell.shift_lines(delta, top);
                    match shell.observe(&title) {
                        Some(ShellEvent::Cmd(cmd, post)) => shell.mark_command(row, cmd, post),
                        Some(ShellEvent::Prompt { status, cwd }) => {
                            shell.mark_prompt(row, status, cwd)
                        }
                        _ => {}
                    }
                }
            }
            let term = session.term.lock();
            let bottom = term.bottommost_line().0;
            assert_eq!(
                shell.output_range(bottom, bottom),
                Some((bottom - 36, bottom - 1))
            );
            assert_eq!(shell.records.commands, ["ls"]);
        }
    }

    #[test]
    fn replay_keeps_partial_utf8_and_only_replies_to_live_queries() {
        let (client, mut peer) = crate::terminal::host::stream_pair();
        let (session, mut events) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
        let mut bytes = vec![0; host::CHUNK - 1];
        bytes.extend_from_slice("界\x1b[6n\r\n\x1b[".as_bytes());
        peer.write_all(&(bytes.len() as u32).to_be_bytes()).unwrap();
        peer.write_all(&bytes).unwrap();
        peer.write_all(b"6n").unwrap();
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        let mut replies = Vec::new();
        let mut live = false;
        while let Some((event, _)) = events.blocking_recv() {
            match event {
                Event::Wakeup => live = true,
                Event::PtyWrite(reply) => {
                    assert!(live);
                    replies.push(reply);
                }
                Event::Exit => break,
                _ => {}
            }
        }
        assert_eq!(replies, ["\x1b[2;1R"]);
        assert_eq!(session.term.lock().grid()[Line(0)][Column(0)].c, '界');
    }

    #[test]
    fn terminal_keys_and_paste() {
        assert_eq!(special_key("c", true, false, false, false).unwrap(), "\x03");
        assert_eq!(
            special_key("up", false, false, false, true).unwrap(),
            "\x1bOA"
        );
        assert_eq!(paste_text("a\r\nb\x1b", true), "\x1b[200~a\nb\x1b[201~");
        assert_eq!(paste_text("a\nb", false), "a\rb");
    }

    #[test]
    fn unintegrated_ssh_uses_completed_echo_and_skips_passwords() {
        use super::super::{Pane, restore::Remote};
        let (client, mut peer) = crate::terminal::host::stream_pair();
        peer.write_all(&0u32.to_be_bytes()).unwrap();
        let (session, mut rx) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
        let mut pane = Pane {
            event_owner: Default::default(),
            id: 1,
            session,
            mcp_id: uuid::Uuid::new_v4(),
            shell: Default::default(),
            remote: Some(Remote::from_profile(&core_model::SftpProfile::new("demo"))),
            inferred_remote: None,
            profile_route: Default::default(),
            title: String::new(),
            exited: false,
            bounds: Default::default(),
            cursor: Default::default(),
            wheel: 0.,
            mouse_down: None,
        };
        assert!(matches!(rx.blocking_recv(), Some((Event::Wakeup, _))));
        let mut echo = |bytes: &[u8]| {
            peer.write_all(bytes).unwrap();
            assert!(matches!(rx.blocking_recv(), Some((Event::Wakeup, _))));
        };
        echo(b"Password: ");
        pane.record_paste("secret");
        pane.begin_submission();
        echo(b"\r\nuser@demo:~$ ");
        pane.finish_submission();
        assert!(pane.shell.records.commands.is_empty());
        assert!(pane.shell.records.pastes.is_empty());
        pane.record_paste("echo hello");
        echo(b"echo he");
        pane.begin_submission();
        echo(b"llo\r\nhello\r\nuser@demo:~$ ");
        pane.finish_submission();
        assert_eq!(pane.shell.records.commands, ["echo hello"]);
        assert_eq!(pane.shell.records.pastes, ["echo hello"]);
        echo(b"\x1b[?1049h$ ");
        pane.record_paste("editor data");
        assert_eq!(pane.shell.records.pastes, ["echo hello"]);
    }

    #[cfg(unix)]
    #[test]
    fn interactive_pty_resize_color_and_unicode() {
        let id = Uuid::new_v4();
        let listener = std::os::unix::net::UnixListener::bind(host::socket(id).unwrap()).unwrap();
        std::thread::spawn(move || {
            use alacritty_terminal::tty;
            let mut pty = tty::new(
                &tty::Options {
                    shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-i".into()])),
                    ..Default::default()
                },
                host::DEFAULT_SIZE,
                0,
            )
            .unwrap();
            host::serve(&mut pty, &listener).unwrap();
            let _ = std::fs::remove_file(host::socket(id).unwrap());
        });
        let (mut session, _rx) =
            Session::connect(id, host::attach(id).unwrap(), true, 10_000).unwrap();
        session.resize(WindowSize {
            num_cols: 85,
            num_lines: 25,
            ..session.size
        });
        session.input("stty size; printf '\\033[31m终端%s\\033[0m\\n' OK\r".into());
        for _ in 0..150 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            let term = session.term.lock();
            let text: String = term
                .renderable_content()
                .display_iter
                .map(|i| i.c)
                .collect();
            if text.contains("25 85")
                && text.contains("OK")
                && term.renderable_content().display_iter.any(|i| {
                    i.c == '终'
                        && i.fg
                            == alacritty_terminal::vte::ansi::Color::Named(
                                alacritty_terminal::vte::ansi::NamedColor::Red,
                            )
                })
            {
                drop(term);
                drop(session);
                std::thread::sleep(std::time::Duration::from_millis(100));
                let (resumed, _events) =
                    Session::connect(id, host::attach(id).unwrap(), false, 10_000).unwrap();
                resumed.input("printf 'reattach%s\\n' ed\r".into());
                for _ in 0..100 {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    let text: String = resumed
                        .term
                        .lock()
                        .renderable_content()
                        .display_iter
                        .map(|i| i.c)
                        .collect();
                    if text.contains("reattached") && text.contains("终") {
                        resumed.close();
                        return;
                    }
                }
                panic!("session did not reattach");
            }
        }
        panic!("shell did not emit expected PTY output");
    }
}
