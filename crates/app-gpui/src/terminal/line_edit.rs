//! A primary prompt is necessary but not sufficient. Track only simple,
//! single-line local input and compare it with the actual grid and cursor
//! before changing a selection or generating any editor keystrokes.
use super::session::Listener;
use alacritty_terminal::{
    Term,
    grid::Dimensions,
    index::{Point, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, cell::Flags},
};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use unicode_width::UnicodeWidthChar;

#[derive(Default)]
pub(super) struct Editor {
    token: Option<String>,
    sequence: AtomicU64,
    pending: AtomicU64,
    line: Mutex<Option<Input>>,
}

#[derive(Debug)]
struct Input {
    start: Point,
    chars: Vec<char>,
    cursor: usize,
    selection: Option<(usize, usize)>,
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Input {
    fn point(&self, index: usize) -> Point {
        let width: usize = self.chars[..index].iter().filter_map(|c| c.width()).sum();
        Point::new(self.start.line, self.start.column + width)
    }

    fn confirmed(&self, term: &Term<Listener>) -> bool {
        let grid = term.grid();
        if term
            .mode()
            .intersects(TermMode::ALT_SCREEN | TermMode::VI | TermMode::MOUSE_MODE)
            || grid.display_offset() != 0
            || grid.cursor.input_needs_wrap
            || grid.cursor.point != self.point(self.cursor)
            || self.point(self.chars.len()).column.0 >= term.columns()
        {
            return false;
        }
        let mut p = self.start;
        for &ch in &self.chars {
            let cell = &grid[p];
            let width = ch.width().unwrap_or(0);
            if width == 0
                || ch != cell.c
                || cell.zerowidth().is_some_and(|z| !z.is_empty())
                || cell.flags.contains(Flags::WIDE_CHAR) != (width == 2)
            {
                return false;
            }
            p.column += width;
        }
        // Completions, right prompts touching the input and unexpected output
        // are not part of the locally tracked string.
        grid[p].c == ' '
    }

    fn range(&self, term: &Term<Listener>) -> Option<(usize, usize)> {
        let (a, b) = self.selection?;
        let (l, r) = (a.min(b), a.max(b));
        let actual = term.selection.as_ref()?.to_range(term)?;
        (actual.start == self.point(l)
            && actual.end.line == self.start.line
            && actual.end.column + 1 == self.point(r).column)
            .then_some((l, r))
    }

    fn highlight(&mut self, term: &mut Term<Listener>, a: usize, b: usize) {
        self.selection = None;
        term.selection = None;
        if a != b {
            let mut sel = Selection::new(SelectionType::Simple, self.point(a.min(b)), Side::Left);
            sel.update(self.point(a.max(b)), Side::Left);
            term.selection = Some(sel);
            self.selection = Some((a, b));
        }
    }

    fn step(&self, mut i: usize, right: bool, whole: bool, by_word: bool) -> usize {
        let n = self.chars.len();
        if whole {
            return if right { n } else { 0 };
        }
        if !by_word {
            return if right {
                (i + 1).min(n)
            } else {
                i.saturating_sub(1)
            };
        }
        if right {
            while i < n && !word(self.chars[i]) {
                i += 1
            }
            while i < n && word(self.chars[i]) {
                i += 1
            }
        } else {
            while i > 0 && !word(self.chars[i - 1]) {
                i -= 1
            }
            while i > 0 && word(self.chars[i - 1]) {
                i -= 1
            }
        }
        i
    }

    // Only enabled when the shell reports the expected Emacs bindings.
    fn move_to(&mut self, index: usize) -> String {
        let key = if index < self.cursor { "\x02" } else { "\x06" };
        let steps = self.cursor.abs_diff(index);
        self.cursor = index;
        key.repeat(steps)
    }

    fn track(&mut self, text: &str, cols: usize) -> bool {
        self.selection = None;
        match text {
            "\x1b[D" | "\x1bOD" => self.cursor = self.cursor.saturating_sub(1),
            "\x1b[C" | "\x1bOC" => self.cursor = (self.cursor + 1).min(self.chars.len()),
            "\x7f" if self.cursor > 0 => {
                self.cursor -= 1;
                self.chars.remove(self.cursor);
            }
            "\x1b[3~" if self.cursor < self.chars.len() => {
                self.chars.remove(self.cursor);
            }
            _ if text.len() <= cols * 4
                && text
                    .chars()
                    .all(|c| c.width().is_some_and(|w| w > 0) && !c.is_control()) =>
            {
                self.chars.splice(self.cursor..self.cursor, text.chars());
                self.cursor += text.chars().count();
            }
            _ => return false,
        }
        self.point(self.chars.len()).column.0 < cols
    }
}

impl Editor {
    pub fn new(token: Option<String>) -> Self {
        Self {
            token,
            ..Self::default()
        }
    }
    pub fn marker(&self, title: &str) -> bool {
        let Some(rest) = title.strip_prefix("OreoTerm/edit/") else {
            return false;
        };
        if let Some((token, n)) = rest.split_once('/')
            && self.token.as_deref() == Some(token)
            && let Ok(seq) = n.parse::<u64>()
            && seq > self.sequence.fetch_max(seq, Ordering::Relaxed)
        {
            self.pending.store(seq, Ordering::Relaxed);
        }
        true
    }
    pub fn after_bell(&self, term: &Term<Listener>) {
        if self.pending.swap(0, Ordering::Relaxed) > 0 {
            *self.line.lock().unwrap() =
                (!term.mode().contains(TermMode::ALT_SCREEN)).then(|| Input {
                    start: term.grid().cursor.point,
                    chars: Vec::new(),
                    cursor: 0,
                    selection: None,
                });
        }
    }
    pub fn reset(&self) {
        *self.line.lock().unwrap() = None;
    }

    // Keep the PTY caret in place during Shift selection. A single confirmed
    // operation moves it when the user collapses or replaces the selection.
    pub fn caret(&self, term: &Term<Listener>) -> Option<Point> {
        let guard = self.line.lock().unwrap();
        let line = guard.as_ref()?;
        line.range(term)?;
        line.confirmed(term)
            .then(|| line.point(line.selection.unwrap().1))
    }

    pub fn resized(&self, term: &Term<Listener>) {
        let mut line = self.line.lock().unwrap();
        if line.as_ref().is_some_and(|l| !l.confirmed(term)) {
            *line = None;
        }
    }

    pub fn select(&self, term: &mut Term<Listener>, point: Point, double: bool) -> bool {
        let mut guard = self.line.lock().unwrap();
        let Some(line) = guard.as_mut() else {
            return false;
        };
        line.selection = None;
        if !double
            || !line.confirmed(term)
            || point < line.start
            || point >= line.point(line.chars.len())
        {
            return false;
        }
        let mut col = line.start.column;
        let Some(i) = line.chars.iter().position(|c| {
            col += c.width().unwrap_or(0);
            col > point.column
        }) else {
            return false;
        };
        let mut l = i;
        let mut r = i + 1;
        if word(line.chars[i]) {
            while l > 0 && word(line.chars[l - 1]) {
                l -= 1;
            }
            while r < line.chars.len() && word(line.chars[r]) {
                r += 1;
            }
        }
        line.highlight(term, l, r);
        true
    }

    pub fn arrow(
        &self,
        term: &mut Term<Listener>,
        right: bool,
        cmd: bool,
        alt: bool,
        shift: bool,
    ) -> Option<String> {
        let mut guard = self.line.lock().unwrap();
        let line = guard.as_mut()?;
        if !line.confirmed(term) {
            return None;
        }
        let range = line.range(term);
        if term
            .selection
            .as_ref()
            .and_then(|s| s.to_range(term))
            .is_some()
            && range.is_none()
        {
            return None;
        }
        if !cmd && !alt && !shift && range.is_none() {
            return None;
        }
        let (anchor, from) = range
            .and(line.selection)
            .unwrap_or((line.cursor, line.cursor));
        let mut to = line.step(from, right, cmd, alt);
        if !shift
            && !cmd
            && !alt
            && let Some((l, r)) = range
        {
            to = if right { r } else { l };
        }
        if shift && anchor != to {
            line.highlight(term, anchor, to);
            Some(String::new())
        } else {
            line.highlight(term, to, to);
            Some(line.move_to(to))
        }
    }

    pub fn input(&self, term: &Term<Listener>, text: &str, wire: &str) -> Option<String> {
        let mut guard = self.line.lock().unwrap();
        let line = guard.as_mut()?;
        let delete = matches!(text, "\x7f" | "\x1b[3~");
        let mut edit = None;
        let mut inserted = text;
        let safe_paste = wire.starts_with("\x1b[200~")
            && text
                .chars()
                .all(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'));
        if (delete || safe_paste || (!text.is_empty() && !text.chars().any(char::is_control)))
            && let Some((l, r)) = line.range(term)
            && line.confirmed(term)
            && wire.len() + term.columns() * 2 <= u16::MAX as usize
        {
            let mut bytes = line.move_to(r);
            bytes.push_str(&"\x08".repeat(r - l));
            line.chars.drain(l..r);
            line.cursor = l;
            if delete {
                inserted = "";
            } else {
                bytes.push_str(wire);
            }
            edit = Some(bytes);
        }
        if !line.track(inserted, term.columns()) {
            *guard = None;
        }
        edit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{host, session::Session, shell};
    use std::{
        io::{BufRead, BufReader},
        path::Path,
        process::{Command, Stdio},
        thread,
        time::Duration,
    };
    use uuid::Uuid;

    #[test]
    fn invalid_and_replayed_prompts_do_not_arm_edits() {
        let e = Editor::new(Some("abc".into()));
        assert!(e.marker("OreoTerm/edit/forged/9"));
        assert_eq!(e.pending.load(Ordering::Relaxed), 0);
        assert!(e.marker("OreoTerm/edit/abc/3"));
        assert_eq!(e.pending.swap(0, Ordering::Relaxed), 3);
        assert!(e.marker("OreoTerm/edit/abc/3"));
        assert_eq!(e.pending.load(Ordering::Relaxed), 0);
        assert!(!e.marker("OreoTerm/cmd/00"));
    }

    #[test]
    fn unsupported_input_drops_tracking() {
        for input in [
            "\r",
            "\u{3}",
            "\x1b[A",
            "\t",
            "one\ntwo",
            "e\u{301}",
            "1234567890",
        ] {
            let mut line = Input {
                start: Point::default(),
                chars: vec![],
                cursor: 0,
                selection: None,
            };
            assert!(!line.track(input, 10));
        }
    }

    fn wait(s: &Session, expected: &str, cursor: usize) -> Point {
        for _ in 0..160 {
            {
                let term = s.term.lock();
                let line = s.editor.line.lock().unwrap();
                if let Some(line) = line.as_ref()
                    && line.confirmed(&term)
                    && line.chars.iter().copied().eq(expected.chars())
                    && line.cursor == cursor
                {
                    return line.start;
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        let term = s.term.lock();
        let screen: String = term
            .renderable_content()
            .display_iter
            .map(|c| c.c)
            .collect();
        panic!(
            "expected {expected} at {cursor}, tracker {:?}, grid {:?}, screen {:?}",
            s.editor.line.lock().unwrap(),
            term.grid().cursor.point,
            screen.trim()
        );
    }

    fn fixture(
        mut launch: host::Launch,
        home: &Path,
    ) -> (
        std::process::Child,
        Session,
        tokio::sync::mpsc::UnboundedReceiver<crate::terminal::session::SessionEvent>,
    ) {
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/app-gpui");
        launch
            .env
            .insert("HOME".into(), home.to_string_lossy().into_owned());
        let token = launch.env.get("OREOTERM_EDIT_TOKEN").cloned();
        let id = Uuid::new_v4();
        let mut child = Command::new(&exe)
            .args(["--pty-host", &id.to_string()])
            .env_clear()
            .env("HOME", &home)
            .env("LC_ALL", "en_US.UTF-8")
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(child.stdin.take().unwrap(), &launch).unwrap();
        assert_eq!(
            BufReader::new(child.stdout.take().unwrap())
                .lines()
                .next()
                .unwrap()
                .unwrap(),
            "ready"
        );
        let (s, events) =
            Session::connect_editor(id, host::attach(id).unwrap(), false, 1000, token).unwrap();

        (child, s, events)
    }

    #[test]
    #[ignore = "use scripts/test-ssh-loopback.py --editing with temporary local keys"]
    fn ssh_keeps_original_keys() {
        let cfg = std::env::var("OREOTERM_TEST_SSH_CONFIG").unwrap();
        let home = Path::new(&cfg).parent().unwrap();
        let args = vec![
            "-tt".into(),
            "-F".into(),
            cfg.clone(),
            "--".into(),
            "target".into(),
            "stty raw -echo; printf REMOTE; /usr/bin/od -An -tx1 -N6".into(),
        ];
        let launch = shell::launch(Some(&args), None).unwrap();
        assert!(!launch.env.contains_key("OREOTERM_EDIT_TOKEN"));
        let (mut child, s, _events) = fixture(launch, home);
        let expect = |needle: &str| {
            for _ in 0..250 {
                let text: String = s
                    .term
                    .lock()
                    .renderable_content()
                    .display_iter
                    .map(|c| c.c)
                    .collect();
                if text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .contains(needle)
                {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
            panic!("remote PTY did not emit {needle}");
        };
        expect("REMOTE");
        assert!(!s.arrow(true, true, false, true));
        assert!(!s.arrow(false, false, true, false));
        s.input(crate::terminal::session::special_key("left", false, false, true, false).unwrap());
        expect("1b 5b 31 3b 33 44");
        s.close();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    #[ignore = "requires a built OreoTerm binary, temporary HOME, and real macOS PTYs"]
    fn live_local_editors() {
        assert_eq!(std::env::var("OREOTERM_PTY_TEST").as_deref(), Ok("1"));
        let home = dirs::home_dir().unwrap().canonicalize().unwrap();
        assert!(home.starts_with("/private/tmp"));
        for program in ["/bin/zsh", "/bin/bash"] {
            eprintln!("testing {program}");
            let launch = shell::local_launch(program.to_string(), Some(home.clone())).unwrap();
            let (mut child, mut s, _events) = fixture(launch, &home);
            wait(&s, "", 0);
            s.resize(alacritty_terminal::event::WindowSize {
                num_cols: 85,
                ..s.size
            });
            wait(&s, "", 0);
            s.input("echo 你好 world".into());
            let start = wait(&s, "echo 你好 world", 13);
            assert!(s.arrow(false, true, false, false));
            wait(&s, "echo 你好 world", 0);
            assert!(s.arrow(false, false, true, true));
            assert!(s.term.lock().selection.is_none());
            assert!(s.arrow(true, false, true, false));
            wait(&s, "echo 你好 world", 4);
            assert!(s.arrow(true, true, false, false));
            wait(&s, "echo 你好 world", 13);
            assert!(s.arrow(false, false, true, false));
            wait(&s, "echo 你好 world", 8);
            assert!(s.arrow(true, false, true, true));
            assert!(s.arrow(false, false, false, true));
            assert_eq!(s.term.lock().selection_to_string().unwrap(), "worl");
            assert_eq!(
                s.editor.caret(&s.term.lock()).unwrap().column,
                start.column + 14
            );
            s.input("car".into());
            wait(&s, "echo 你好 card", 11);
            let click = |x: usize| {
                s.editor.select(
                    &mut s.term.lock(),
                    Point::new(start.line, start.column + x),
                    true,
                )
            };
            assert!(click(6));
            assert_eq!(s.term.lock().selection_to_string().unwrap(), "你好");
            s.paste("北京");
            wait(&s, "echo 北京 card", 7);
            assert!(click(11));
            s.input("\x7f".into());
            wait(&s, "echo 北京 ", 8);
            assert!(click(5));
            s.input("é".into());
            wait(&s, "echo é ", 6);
            assert!(s.arrow(false, true, false, true));
            assert_eq!(s.term.lock().selection_to_string().unwrap(), "echo é");
            s.input("\x1b[3~".into());
            wait(&s, " ", 0);
            s.input("echo READY\r".into());
            assert!(!s.arrow(false, true, false, false));
            wait(&s, "", 0);
            assert!(!s.editor.select(&mut s.term.lock(), start, true));
            s.input("sleep 1\r".into());
            thread::sleep(Duration::from_millis(150));
            assert!(!s.arrow(false, true, false, false));
            wait(&s, "", 0);
            s.input("read -s answer\r".into());
            thread::sleep(Duration::from_millis(150));
            assert!(!s.arrow(false, false, true, false));
            s.input("dummy\r".into());
            wait(&s, "", 0);
            s.input("/usr/bin/vim -Nu NONE -i NONE -n\r".into());
            for _ in 0..120 {
                if s.term.lock().mode().contains(TermMode::ALT_SCREEN) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            assert!(s.term.lock().mode().contains(TermMode::ALT_SCREEN));
            assert!(!s.arrow(false, false, true, true));
            s.input(":q!\r".into());
            wait(&s, "", 0);
            s.close();
            assert!(child.wait().unwrap().success());
        }
    }
}
