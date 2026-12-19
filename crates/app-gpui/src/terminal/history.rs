//! In-memory records. Shell hooks are authoritative. For shells without hooks,
//! read only an echoed prompt line once Enter has moved the cursor past it.
use super::*;
use alacritty_terminal::{index::Line, term::cell::Flags};

#[derive(Default)]
pub(super) struct Records {
    pub commands: Vec<String>,
    pub pastes: Vec<String>,
    pending: Option<Line>,
}

fn remember(entries: &mut Vec<String>, text: &str, limit: usize) {
    if text.trim().is_empty()
        || text.len() > 8192
        || text.contains("_ms_emit")
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return;
    }
    entries.retain(|item| item != text);
    entries.push(text.to_owned());
    if entries.len() > limit {
        entries.remove(0);
    }
}

impl Records {
    pub fn shift_pending(&mut self, delta: i32) {
        if let Some(row) = &mut self.pending {
            *row -= delta;
        }
    }

    pub fn command(&mut self, text: &str) {
        if !text.starts_with(' ') {
            remember(&mut self.commands, text.trim_end(), 300);
        }
    }

    fn paste(&mut self, text: &str) {
        remember(&mut self.pastes, text, 50);
    }
}

// Recognize common POSIX shell prompts, including root and Unicode prompts.
// Anything unrecognizable (password input, REPL, editor) is left alone.
fn after_prompt(line: &str) -> Option<&str> {
    let i = line
        .match_indices(['$', '#', '%', '❯', '➜', 'λ'])
        .find_map(|(i, c)| {
            line[i + c.len()..]
                .strip_prefix(' ')
                .map(|_| i + c.len() + 1)
        })?;
    Some(&line[i..])
}

type Terminal = alacritty_terminal::Term<session::Listener>;

fn prompt_start(term: &Terminal) -> Option<Line> {
    if term.mode().intersects(TermMode::ALT_SCREEN | TermMode::VI) {
        return None;
    }
    let mut row = term.grid().cursor.point.line;
    while row > term.topmost_line()
        && term.grid()[Point::new(row - 1, term.last_column())]
            .flags
            .contains(Flags::WRAPLINE)
    {
        row -= 1;
    }
    let line = term.bounds_to_string(
        Point::new(row, Column(0)),
        Point::new(row, term.last_column()),
    );
    // Trailing blanks are trimmed from an otherwise empty prompt.
    after_prompt(&format!("{line} ")).map(|_| row)
}

impl Pane {
    pub(super) fn begin_submission(&mut self) {
        if self.exited || (self.shell.host.is_some() && self.inferred_remote.is_none()) {
            return;
        }
        let term = self.session.term.lock();
        self.shell.records.pending = prompt_start(&term).map(|line| line + self.session.scrolled());
    }

    pub(super) fn finish_submission(&mut self) {
        let Some(anchor) = self.shell.records.pending else {
            return;
        };
        let term = self.session.term.lock();
        let row = anchor - self.session.scrolled();
        if row < term.topmost_line()
            || row > term.bottommost_line()
            || term.mode().contains(TermMode::ALT_SCREEN)
        {
            self.shell.records.pending = None;
            return;
        }
        let mut end = row;
        while end < term.bottommost_line()
            && term.grid()[Point::new(end, term.last_column())]
                .flags
                .contains(Flags::WRAPLINE)
        {
            end += 1;
        }
        if term.grid().cursor.point.line <= end {
            return;
        }
        self.shell.records.pending = None;
        let line = term.bounds_to_string(
            Point::new(row, Column(0)),
            Point::new(end, term.last_column()),
        );
        if let Some(cmd) = after_prompt(&line) {
            self.shell.records.command(cmd);
        }
    }

    pub(super) fn record_paste(&mut self, text: &str) {
        if self.exited {
            return;
        }
        let term = self.session.term.lock();
        if term.mode().intersects(TermMode::ALT_SCREEN | TermMode::VI) {
            return;
        }
        let pos = term.grid().cursor.point;
        let prompt = term
            .bounds_to_string(Point::new(pos.line, Column(0)), pos)
            .to_lowercase();
        if [
            "password",
            "passphrase",
            "verification code",
            "密码",
            "口令",
            "验证码",
        ]
        .iter()
        .any(|word| prompt.contains(word))
        {
            return;
        }
        if prompt_start(&term).is_some()
            || term.mode().contains(TermMode::BRACKETED_PASTE)
            || (self.shell.status.is_some() && !self.shell.busy && self.inferred_remote.is_none())
        {
            self.shell.records.paste(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_echoed_shell_commands_are_recalled() {
        assert_eq!(
            after_prompt("dev@host:~$ echo 中文 # ok"),
            Some("echo 中文 # ok")
        );
        assert_eq!(after_prompt("[root@host ~]# df -h"), Some("df -h"));
        assert_eq!(after_prompt("➜ git status"), Some("git status"));
        assert_eq!(after_prompt("Password: "), None);
        assert_eq!(after_prompt("Enter passphrase for key: "), None);
        let mut r = Records::default();
        for cmd in ["ls", "pwd", "ls", " hidden", "_ms_emit cmd", "\x1b[31m"] {
            r.command(cmd);
        }
        assert_eq!(r.commands, ["pwd", "ls"]);
        for n in 0..60 {
            r.paste(&format!("paste {n}"));
        }
        r.paste("paste 58");
        assert_eq!(r.pastes.len(), 50);
        assert_eq!(r.pastes.last().unwrap(), "paste 58");
    }

    #[test]
    fn manual_ssh_parks_and_restores_local_records() {
        let mut shell = shell::ShellState::default();
        shell.records.command("local");
        shell.records.paste("here");
        shell.set_remote_records(true);
        assert!(shell.records.pastes.is_empty() && shell.records.commands.is_empty());
        shell.records.command("remote");
        shell.set_remote_records(true);
        assert_eq!(shell.records.commands, ["remote"]);
        shell.set_remote_records(false);
        assert_eq!(shell.records.commands, ["local"]);
        assert_eq!(shell.records.pastes, ["here"]);
    }
}
