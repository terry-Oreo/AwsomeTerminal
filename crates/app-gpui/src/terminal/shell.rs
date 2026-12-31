//! Shell hooks use OSC titles for notifications, never to start a process or select a server.
use super::host::Launch;
#[cfg(unix)]
use std::fs;
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};

#[cfg(unix)]
const EDIT_HOOK: &str = include_str!("line-edit.sh");
#[cfg(unix)]
const SSH_HOOK: &str = include_str!("ssh-hook.sh");
const COMMON: &str = r#"_ms_emit() { local x; x=$(printf '%s' "$2" | od -An -v -tx1 | tr -d ' \n'); printf '\033]2;OreoTerm/%s/%s\007' "$1" "$x"; }"#;
const ZSH: &str = r#"_ms_before() { [[ "$1" == ' '* ]] || _ms_emit cmd "$1"; }; _ms_prompt() { local rc=$?; _ms_emit host "${USER:-$(id -un)}@$(hostname -s 2>/dev/null || hostname)"; _ms_emit "$rc" "$PWD"; }; autoload -Uz add-zsh-hook; add-zsh-hook preexec _ms_before; add-zsh-hook precmd _ms_prompt"#;
const BASH: &str = r#"_ms_prompt() { local rc=$? line; line=$(HISTTIMEFORMAT= builtin history 1); if [[ -n "${_ms_last+x}" && "$line" != "$_ms_last" ]]; then _ms_emit cmd-post "$(builtin fc -ln -1 | sed 's/^[[:space:]]*//')"; fi; _ms_last=$line; _ms_emit host "${USER:-$(id -un)}@$(hostname -s 2>/dev/null || hostname)"; _ms_emit "$rc" "$PWD"; }; PROMPT_COMMAND="_ms_prompt${PROMPT_COMMAND:+; $PROMPT_COMMAND}""#;
#[cfg(unix)]
const FISH: &str = r#"function _ms_emit; set -l x (printf '%s' "$argv[2]" | od -An -v -tx1 | tr -d ' \n'); printf '\033]2;OreoTerm/%s/%s\007' "$argv[1]" "$x"; end; function _ms_preexec --on-event fish_preexec; _ms_emit cmd "$argv[1]"; end; function _ms_postexec --on-event fish_postexec; set -l rc $status; _ms_emit host "$USER@"(hostname -s 2>/dev/null || hostname); _ms_emit $rc "$PWD"; end"#;

pub fn integration() -> String {
    format!(
        "{COMMON}; if [ -n \"$ZSH_VERSION\" ]; then {ZSH}; elif [ -n \"$BASH_VERSION\" ]; then {BASH}; fi"
    )
}

pub fn local_hostname() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    #[cfg(windows)]
    return HOST.get_or_init(|| {
        std::env::var("COMPUTERNAME")
            .unwrap_or_default()
            .to_ascii_lowercase()
    });
    #[cfg(unix)]
    HOST.get_or_init(|| {
        let mut buf = [0u8; 256];
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
        if rc == 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let name = String::from_utf8_lossy(&buf[..end]).into_owned();
            name.split('.').next().unwrap_or(&name).to_ascii_lowercase()
        } else {
            String::new()
        }
    })
}

pub(super) fn quote_local(path: &str) -> String {
    #[cfg(unix)]
    return core_model::shell_quote_str(path);
    #[cfg(windows)]
    {
        // PowerShell recognizes typographic single quotes as string delimiters.
        let mut quoted = String::from("'");
        for ch in path.chars() {
            if matches!(ch, '\'' | '‘' | '’' | '‚' | '‛') {
                quoted.push('\'');
            }
            quoted.push(ch);
        }
        quoted.push('\'');
        quoted
    }
}

#[cfg(windows)]
fn system32() -> io::Result<PathBuf> {
    std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32"))
        .ok_or_else(|| io::Error::other("Missing SystemRoot"))
}

pub fn launch(ssh: Option<&[String]>, cwd: Option<PathBuf>) -> io::Result<Launch> {
    if let Some(args) = ssh {
        return Ok(Launch {
            login: None,
            #[cfg(unix)]
            program: "/usr/bin/ssh".into(),
            #[cfg(windows)]
            program: system32()?
                .join(r"OpenSSH\ssh.exe")
                .to_string_lossy()
                .into_owned(),
            args: args.to_vec(),
            cwd: dirs::home_dir(),
            env: terminal_env(),
        });
    }
    #[cfg(windows)]
    let program = std::env::var_os("ProgramFiles")
        .map(|dir| PathBuf::from(dir).join(r"PowerShell\7\pwsh.exe"))
        .filter(|exe| exe.is_file())
        .unwrap_or(system32()?.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .to_string_lossy()
        .into_owned();
    #[cfg(unix)]
    let program = std::env::var("SHELL")
        .ok()
        .filter(|s| s.starts_with('/'))
        .unwrap_or_else(|| "/bin/zsh".into());
    local_launch(program, cwd)
}

fn terminal_env() -> HashMap<String, String> {
    HashMap::from([
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("TERM_PROGRAM".into(), "OreoTerm".into()),
    ])
}

#[cfg(windows)]
pub(super) fn prompt_markers(title: &str) -> Option<[String; 3]> {
    let mut fields = title.strip_prefix("OreoTerm/ps/")?.split('/');
    let _sequence: u64 = fields.next()?.parse().ok()?;
    let status: i32 = fields.next()?.parse().ok()?;
    let host = fields.next()?;
    let cwd = fields.next()?;
    let command = fields.next()?;
    let marker = match fields.next() {
        Some(ms) => format!("cmd-post:{}", ms.parse::<u64>().ok()?),
        None => "cmd-post".to_owned(),
    };
    if fields.next().is_some() {
        return None;
    }
    Some([
        format!("OreoTerm/{marker}/{command}"),
        format!("OreoTerm/host/{host}"),
        format!("OreoTerm/{status}/{cwd}"),
    ])
}

#[cfg(windows)]
pub(super) fn local_launch(program: String, cwd: Option<PathBuf>) -> io::Result<Launch> {
    Ok(Launch {
        login: None,
        program,
        args: vec![
            "-NoLogo".into(),
            "-NoExit".into(),
            "-Command".into(),
            include_str!("prompt.ps1").into(),
        ],
        cwd: cwd.or_else(dirs::home_dir),
        env: terminal_env(),
    })
}

#[cfg(unix)]
pub(super) fn local_launch(program: String, cwd: Option<PathBuf>) -> io::Result<Launch> {
    let mut env = terminal_env();
    let mut args = vec!["-l".into()];
    let dir = super::Preferences::path().with_file_name("shell-v1");
    let shell = program.rsplit('/').next().unwrap();
    if matches!(shell, "zsh" | "bash") {
        env.insert(
            "OREOTERM_EDIT_TOKEN".into(),
            uuid::Uuid::new_v4().simple().to_string(),
        );
        fs::create_dir_all(&dir)?;
        let write = |name: &str, content: String| -> io::Result<()> {
            let path = dir.join(name);
            if fs::read_to_string(&path).ok().as_deref() != Some(&content) {
                let tmp = dir.join(uuid::Uuid::new_v4().to_string());
                fs::write(&tmp, content)?;
                fs::rename(tmp, path)?;
            }
            Ok(())
        };
        if shell == "zsh" {
            // Keep normal login startup files, including a custom ZDOTDIR.
            for name in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
                let tail = if name == ".zlogin" {
                    format!("{COMMON}\n{ZSH}\n{SSH_HOOK}\n{EDIT_HOOK}")
                } else {
                    "_MS_DOT=$ZDOTDIR; ZDOTDIR=$_MS_HOOK".into()
                };
                write(
                    name,
                    format!(
                        "ZDOTDIR=${{_MS_DOT:-$HOME}}\n[[ ! -r \"$ZDOTDIR/{name}\" ]] || source \"$ZDOTDIR/{name}\"\n{tail}\n"
                    ),
                )?;
            }
            env.insert(
                "_MS_DOT".into(),
                std::env::var("ZDOTDIR").unwrap_or_default(),
            );
            for key in ["_MS_HOOK", "ZDOTDIR"] {
                env.insert(key.into(), dir.to_string_lossy().into_owned());
            }
        } else {
            write(
                "bashrc",
                format!(
                    r#"[[ ! -r /etc/profile ]] || source /etc/profile
for f in ~/.bash_profile ~/.bash_login ~/.profile; do if [[ -r "$f" ]]; then source "$f"; break; fi; done
{COMMON}
{BASH}
{SSH_HOOK}
{EDIT_HOOK}
"#
                ),
            )?;
            args = vec![
                "--rcfile".into(),
                dir.join("bashrc").to_string_lossy().into_owned(),
                "-i".into(),
            ];
        }
    } else if shell == "fish" {
        args = vec!["-l".into(), "--init-command".into(), FISH.into()];
    }
    Ok(Launch {
        login: None,
        program,
        args,
        cwd: cwd.or_else(dirs::home_dir),
        env,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSsh {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub proxy_jump: Option<String>,
}

fn split_shell_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match (quote, ch) {
            (Some('\''), '\'') => quote = None,
            (Some('"'), '"') => quote = None,
            (Some('"'), '\\') | (None, '\\') => escaped = true,
            (None, '\'' | '"') => quote = Some(ch),
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

pub fn parse_ssh_command(cmd: &str) -> Option<ParsedSsh> {
    let words = split_shell_words(cmd.trim());
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if w == "command" || w == "env" {
            i += 1;
            continue;
        }
        if w.contains('=') && !w.starts_with('-') && i < words.len() - 1 {
            i += 1;
            continue;
        }
        break;
    }
    let bin = words.get(i)?.rsplit('/').next()?;
    if bin != "ssh" && !(cfg!(windows) && bin.eq_ignore_ascii_case("ssh.exe")) {
        return None;
    }
    i += 1;
    let mut user: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut target: Option<&str> = None;
    let mut proxy_jump = None;
    const ARG_FLAGS: &str = "bcDEeFIiJLlmOoQRSWw";
    while i < words.len() {
        let w = words[i].as_str();
        if w == "--" {
            target = words.get(i + 1).map(String::as_str);
            break;
        }
        if w.starts_with("-J") || w.starts_with("-o") {
            let value = if w.len() == 2 {
                i += 1;
                words.get(i)?.as_str()
            } else {
                &w[2..]
            };
            if w.starts_with("-J") {
                proxy_jump.get_or_insert_with(|| value.to_owned());
            } else if let Some((key, val)) = value.split_once(['=', ' ', '\t'])
                && key.eq_ignore_ascii_case("ProxyJump")
            {
                proxy_jump
                    .get_or_insert_with(|| val.trim_start_matches([' ', '\t', '=']).to_owned());
            }
            i += 1;
            continue;
        }
        if w == "-p" {
            port = words.get(i + 1).and_then(|s| s.parse().ok());
            i += 2;
            continue;
        }
        if let Some(p) = w.strip_prefix("-p")
            && !p.is_empty()
        {
            port = p.parse().ok();
            i += 1;
            continue;
        }
        if w == "-l" {
            user = words.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if let Some(u) = w.strip_prefix("-l")
            && !u.is_empty()
        {
            user = Some(u.to_owned());
            i += 1;
            continue;
        }
        if let Some(flag) = w.strip_prefix('-')
            && !flag.is_empty()
        {
            if flag.len() == 1 && ARG_FLAGS.contains(flag) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        target = Some(w);
        break;
    }
    let raw = target?;
    if raw.is_empty() {
        return None;
    }
    let (parsed_user, host) = match raw.split_once('@') {
        Some((u, h)) if !h.is_empty() => (Some(u.to_owned()), h),
        _ => (None, raw),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return None;
    }
    Some(ParsedSsh {
        user: user.or(parsed_user),
        host: host.to_owned(),
        port,
        proxy_jump,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptMark {
    pub prompt_line: i32,
    pub cmd_line: Option<i32>,
    pub output_end_line: Option<i32>,
    pub cmd: String,
    pub cwd: Option<PathBuf>,
    pub status: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellEvent {
    Cmd(String, bool),
    Host { user: String, host: String },
    Prompt { status: i32, cwd: PathBuf },
}

#[derive(Default)]
pub struct ShellState {
    pub cwd: Option<PathBuf>,
    pub remote_cwd: Option<PathBuf>,
    pub host: Option<(String, String)>,
    pub status: Option<i32>,
    pub(super) records: super::history::Records,
    pub(super) local_records: Option<super::history::Records>,
    pub dirs: Vec<PathBuf>,
    pub prompts: Vec<PromptMark>,
    pub(super) cmd_started: Option<Instant>,
    pub last_finished: Option<(i32, Duration)>,
    pub last_duration: Option<Duration>,
    pub busy: bool,
}
impl ShellState {
    pub(super) fn set_remote_records(&mut self, remote: bool) {
        if remote && self.local_records.is_none() {
            self.local_records = Some(std::mem::take(&mut self.records));
        } else if !remote && let Some(local) = self.local_records.take() {
            self.records = local;
        }
    }

    pub fn observe(&mut self, title: &str) -> Option<ShellEvent> {
        let rest = title
            .strip_prefix("OreoTerm/")
            .or_else(|| title.strip_prefix("MySftp/"))?;
        let (kind, raw) = rest.split_once('/')?;
        if raw.len() > 16384 {
            return None;
        }
        let text = hex::decode(raw)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())?;
        if text.chars().any(char::is_control) {
            return None;
        }
        // ConPTY coalesces title updates, so PowerShell reports history timing
        // with the post-command marker. Old hooks do not carry a duration.
        let reported = kind
            .strip_prefix("cmd-post:")
            .and_then(|ms| ms.parse().ok())
            .map(Duration::from_millis);
        if matches!(kind, "cmd" | "cmd-post") || reported.is_some() {
            self.busy = true;
            self.last_duration = None;
            let cmd = text.trim();
            if !cmd.is_empty() && !cmd.contains("_ms_emit") {
                self.cmd_started = if kind == "cmd" {
                    Some(Instant::now())
                } else {
                    reported.and_then(|d| Instant::now().checked_sub(d))
                };
                self.records.command(&text);
                return Some(ShellEvent::Cmd(cmd.to_owned(), kind != "cmd"));
            }
            return None;
        } else if kind == "host" {
            let (user, host) = match text.split_once('@') {
                Some((u, h)) => (u.trim().to_owned(), h.trim().to_owned()),
                None => (String::new(), text.trim().to_owned()),
            };
            if !host.is_empty() {
                let short = host.split('.').next().unwrap_or(&host).to_ascii_lowercase();
                self.host = Some((user.clone(), short.clone()));
                return Some(ShellEvent::Host { user, host: short });
            }
            return None;
        } else if let Ok(code) = kind.parse()
            && (text.starts_with('/') || std::path::Path::new(&text).is_absolute())
        {
            let cwd = PathBuf::from(&text);
            self.busy = false;
            self.status = Some(code);
            self.last_duration = self
                .cmd_started
                .take()
                .map(|start| start.elapsed())
                .filter(|elapsed| *elapsed >= Duration::from_secs(1));
            if let Some(elapsed) = self.last_duration.filter(|d| *d >= Duration::from_secs(5)) {
                self.last_finished = Some((code, elapsed));
            }
            let is_remote = self
                .host
                .as_ref()
                .is_some_and(|(_, h)| !local_hostname().is_empty() && h != local_hostname());
            if is_remote {
                self.remote_cwd = Some(cwd.clone());
            } else {
                self.cwd = Some(cwd.clone());
                self.dirs.retain(|d| d != &cwd);
                self.dirs.push(cwd.clone());
                if self.dirs.len() > 100 {
                    self.dirs.remove(0);
                }
            }
            return Some(ShellEvent::Prompt { status: code, cwd });
        }
        None
    }

    pub fn shift_lines(&mut self, delta: i32, topmost: i32) {
        if delta == 0 {
            return;
        }
        self.records.shift_pending(delta);
        for mark in &mut self.prompts {
            mark.prompt_line -= delta;
            if let Some(cl) = &mut mark.cmd_line {
                *cl -= delta;
            }
            if let Some(el) = &mut mark.output_end_line {
                *el -= delta;
            }
        }
        self.prompts.retain(|m| m.prompt_line >= topmost);
    }

    pub fn mark_command(&mut self, cursor_line: i32, cmd: String, after_output: bool) {
        if let Some(last) = self.prompts.last_mut()
            && last.cmd_line.is_none()
        {
            // Bash PROMPT_COMMAND reports the command after it has finished.
            last.cmd_line = Some(if after_output {
                last.prompt_line
            } else {
                cursor_line.max(last.prompt_line)
            });
            last.cmd = cmd;
        } else {
            self.prompts.push(PromptMark {
                prompt_line: cursor_line,
                cmd_line: Some(cursor_line),
                output_end_line: None,
                cmd,
                cwd: self.cwd.clone(),
                status: None,
            });
            if self.prompts.len() > 500 {
                self.prompts.remove(0);
            }
        }
    }

    pub fn mark_prompt(&mut self, cursor_line: i32, status: i32, cwd: PathBuf) {
        if let Some(last) = self.prompts.last_mut()
            && last.cmd_line.is_some()
            && last.output_end_line.is_none()
        {
            last.output_end_line = Some((cursor_line - 1).max(last.cmd_line.unwrap()));
            last.status = Some(status);
        }
        self.prompts.push(PromptMark {
            prompt_line: cursor_line,
            cmd_line: None,
            output_end_line: None,
            cmd: String::new(),
            cwd: Some(cwd),
            status: None,
        });
        if self.prompts.len() > 500 {
            self.prompts.remove(0);
        }
    }

    pub fn prev_prompt(&self, from_line: i32) -> Option<i32> {
        self.prompts
            .iter()
            .rev()
            .map(|m| m.prompt_line)
            .find(|&line| line < from_line)
    }

    pub fn next_prompt(&self, from_line: i32) -> Option<i32> {
        self.prompts
            .iter()
            .map(|m| m.prompt_line)
            .find(|&line| line > from_line)
    }

    pub fn output_range(&self, around_line: i32, bottom_line: i32) -> Option<(i32, i32)> {
        let mark = self
            .prompts
            .iter()
            .rev()
            .find(|m| m.cmd_line.is_some() && m.prompt_line <= around_line)?;
        let start = mark.cmd_line? + 1;
        let end = mark.output_end_line.unwrap_or(bottom_line);
        (start <= end).then_some((start, end))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn powershell_reports_native_paths_and_quotes_arguments() {
        let path = r"C:\work\a'b $PATH [项目]";
        let title = format!("OreoTerm/ps/4/1/754068/{}/646972", hex::encode(path));
        let [cmd, host, cwd] = prompt_markers(&title).unwrap();
        let mut shell = ShellState::default();
        assert_eq!(
            shell.observe(&cmd),
            Some(ShellEvent::Cmd("dir".into(), true))
        );
        assert_eq!(
            shell.observe(&host),
            Some(ShellEvent::Host {
                user: "u".into(),
                host: "h".into()
            })
        );
        assert_eq!(
            shell.observe(&cwd),
            Some(ShellEvent::Prompt {
                status: 1,
                cwd: path.into()
            })
        );
        assert_eq!(quote_local(path), r"'C:\work\a''b $PATH [项目]'");
        assert!(prompt_markers("OreoTerm/ps/4/1/").is_none());
        assert!(prompt_markers(&format!("{title}/invalid")).is_none());
        for marker in prompt_markers(&format!("{title}/1340")).unwrap() {
            shell.observe(&marker);
        }
        assert!(shell.last_duration.unwrap() >= Duration::from_millis(1340));
        assert!(shell.last_finished.is_none());
        shell.observe(&cwd);
        assert!(shell.last_duration.is_none());
    }
    #[test]
    fn only_long_commands_produce_a_single_completion() {
        let mut shell = ShellState::default();
        shell.observe("OreoTerm/cmd/6c73");
        shell.observe("OreoTerm/0/2f");
        assert!(shell.last_finished.is_none());

        shell.observe("OreoTerm/cmd/6c73");
        shell.cmd_started = Some(Instant::now() - Duration::from_secs(5));
        shell.observe("OreoTerm/7/2f");
        let (code, duration) = shell.last_finished.take().unwrap();
        assert_eq!(code, 7);
        assert!(duration >= Duration::from_secs(5));
        assert_eq!(shell.last_duration, Some(duration));
        shell.observe("OreoTerm/0/2f");
        assert!(shell.last_finished.is_none());
    }

    #[test]
    fn command_directory_and_exit_status() {
        let mut s = ShellState::default();
        assert_eq!(
            s.observe("OreoTerm/cmd/6c73"),
            Some(ShellEvent::Cmd("ls".into(), false))
        );
        assert!(s.busy);
        assert_eq!(s.records.commands, ["ls"]);
        assert_eq!(
            s.observe("OreoTerm/1/2f746d70"),
            Some(ShellEvent::Prompt {
                status: 1,
                cwd: "/tmp".into()
            })
        );
        assert_eq!(s.cwd, Some("/tmp".into()));
        assert_eq!(s.status, Some(1));
        assert_eq!(s.dirs, [PathBuf::from("/tmp")]);
        assert!(s.observe("OreoTerm/0/2f0a").is_none());
        assert_eq!(s.cwd, Some("/tmp".into()));
        assert!(matches!(
            s.observe(&format!("OreoTerm/host/{}", hex::encode("alice@web01.example.com"))),
            Some(ShellEvent::Host { user, host }) if user == "alice" && host == "web01"
        ));
        assert_eq!(
            s.observe("MySftp/0/2f746d70"),
            Some(ShellEvent::Prompt {
                status: 0,
                cwd: "/tmp".into()
            })
        );
    }

    #[test]
    fn ssh_command_parser_handles_flags_and_targets() {
        assert_eq!(
            parse_ssh_command("ssh -p 2222 -i ~/.ssh/id_ed25519 alice@prod.example.com"),
            Some(ParsedSsh {
                proxy_jump: None,
                user: Some("alice".into()),
                host: "prod.example.com".into(),
                port: Some(2222),
            })
        );
        assert_eq!(
            parse_ssh_command("ssh -l bob -o StrictHostKeyChecking=no web01"),
            Some(ParsedSsh {
                proxy_jump: None,
                user: Some("bob".into()),
                host: "web01".into(),
                port: None,
            })
        );
        assert_eq!(
            parse_ssh_command("env FOO=1 /usr/bin/ssh -p2200 [::1]"),
            Some(ParsedSsh {
                proxy_jump: None,
                user: None,
                host: "::1".into(),
                port: Some(2200),
            })
        );
        assert_eq!(parse_ssh_command("ls -la"), None);
        assert_eq!(parse_ssh_command("echo ssh host"), None);
    }

    #[test]
    fn prompt_marks_shift_navigate_and_select_output() {
        let mut s = ShellState::default();
        s.mark_prompt(0, 0, "/tmp".into());
        s.mark_command(0, "echo hi".into(), false);
        s.mark_prompt(4, 0, "/tmp".into());
        s.shift_lines(2, -100);
        assert_eq!(s.prev_prompt(2), Some(-2));
        assert_eq!(s.next_prompt(-2), Some(2));
        assert_eq!(s.output_range(1, 10), Some((-1, 1)));
        s.shift_lines(10, -5);
        assert!(s.prompts.is_empty());
    }
}
