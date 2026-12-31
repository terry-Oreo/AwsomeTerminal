//! OpenSSH calls this binary as SSH_ASKPASS. The environment only contains
//! a private socket path. The password travels over local IPC, never PTY input.
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::{
    fd::AsRawFd,
    unix::net::{UnixListener, UnixStream},
};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::PathBuf,
    time::Duration,
};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::direct_child;

const CHANNEL: &str = "OREOTERM_ASKPASS_SOCKET";

#[derive(Serialize, Deserialize)]
pub(super) struct Login {
    pub user: String,
    pub host: String,
    pub password: String,
}

impl Login {
    fn accepts(&self, prompt: &str) -> bool {
        let expected = format!("{}@{}'s password:", self.user, self.host);
        prompt.trim_end() == expected
    }
}

pub(super) struct Broker {
    pub listener: UnixListener,
    path: PathBuf,
    login: Login,
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Broker {
    pub fn prepare(opts: &mut super::host::Launch, path: PathBuf) -> io::Result<Option<Self>> {
        let Some(login) = opts.login.take() else {
            return Ok(None);
        };
        let listener = UnixListener::bind(&path)?;
        opts.env
            .insert("SSH_ASKPASS_REQUIRE".into(), "force".into());
        opts.env.insert(
            "SSH_ASKPASS".into(),
            env::current_exe()?.to_string_lossy().into_owned(),
        );
        opts.env
            .insert(CHANNEL.into(), path.to_string_lossy().into_owned());
        Ok(Some(Self {
            listener,
            path,
            login,
        }))
    }

    pub fn respond(&self, ssh_pid: u32) -> io::Result<bool> {
        let (mut stream, _) = self.listener.accept()?;
        // Jump hosts run separate ssh processes and may inherit SSH_ASKPASS.
        if !direct_child(&stream, ssh_pid) {
            return Ok(false);
        }
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut prompt = String::new();
        (&stream).take(4096).read_to_string(&mut prompt)?;
        if !self.login.accepts(&prompt) {
            return Ok(false);
        }
        stream.write_all(self.login.password.as_bytes())?;
        Ok(true)
    }
}

#[cfg(unix)]
fn direct_child(stream: &UnixStream, ssh_pid: u32) -> bool {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of_val(&pid) as libc::socklen_t;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let mut executable = [0u8; 4096];
    // These calls write to stack buffers of the declared size. Only inspect
    // proc_bsdinfo after a complete read from the kernel.
    unsafe {
        let peer = libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast(),
            &mut len,
        ) == 0
            && libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            ) == size
            && info.assume_init().pbi_ppid == ssh_pid;
        if !peer {
            return false;
        }
        let n = libc::proc_pidpath(pid, executable.as_mut_ptr().cast(), executable.len() as u32);
        n > 0
            && env::current_exe()
                .is_ok_and(|exe| exe.as_os_str().as_encoded_bytes() == &executable[..n as usize])
    }
}

fn request(path: PathBuf, prompt: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(prompt.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

pub(crate) fn run_if_requested() -> io::Result<()> {
    let Some(path) = env::var_os(CHANNEL) else {
        return Ok(());
    };
    let Some(prompt) = env::args().nth(1) else {
        std::process::exit(1)
    };
    let mode = env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    if mode.is_empty()
        && prompt.trim_end().ends_with("'s password:")
        && let Ok(answer) = request(path.into(), &prompt)
        && !answer.is_empty()
    {
        println!("{answer}");
        std::process::exit(0)
    }
    // Keep unknown-host confirmation, MFA, passphrases and wrong-password
    // retries interactive. OpenSSH captures stdout, so use the controlling tty.
    #[cfg(windows)]
    windows::interactive(&prompt, &mode)?;
    #[cfg(unix)]
    interactive(&prompt, &mode)?;
    std::process::exit(0)
}

#[cfg(unix)]
fn interactive(prompt: &str, mode: &str) -> io::Result<()> {
    if mode == "none" {
        writeln!(
            fs::OpenOptions::new().write(true).open("/dev/tty")?,
            "{prompt}"
        )?;
        std::process::exit(0)
    }
    unsafe extern "C" {
        fn readpassphrase(
            prompt: *const libc::c_char,
            buf: *mut libc::c_char,
            size: usize,
            flags: i32,
        ) -> *mut libc::c_char;
    }
    let prompt = std::ffi::CString::new(prompt)?;
    let mut buf = [0i8; 1024];
    // RPP_REQUIRE_TTY, echo only for a confirmation.
    let answer = unsafe {
        readpassphrase(
            prompt.as_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            2 | i32::from(mode == "confirm"),
        )
    };
    if answer.is_null() {
        std::process::exit(1)
    }
    let bytes = unsafe { std::ffi::CStr::from_ptr(answer) }.to_bytes();
    io::stdout().write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn broker_authenticates_only_the_expected_child() {
        const FIXTURE: &str = "OREOTERM_TEST_ASKPASS_SOCKET";
        if let Some(path) = env::var_os(FIXTURE) {
            let answer = request(path.into(), "demo@host's password: ").unwrap();
            assert_eq!(answer, "dummy");
            return;
        }
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("ask");
        let mut launch = super::super::shell::launch(None, None).unwrap();
        launch.login = Some(Login {
            user: "demo".into(),
            host: "host".into(),
            password: "dummy".into(),
        });
        let broker = Broker::prepare(&mut launch, path.clone()).unwrap().unwrap();
        let (a, _b) = super::super::host::stream_pair();
        assert!(!direct_child(&a, std::process::id()));
        let mut child = std::process::Command::new(env::current_exe().unwrap())
            .arg("broker_authenticates_only_the_expected_child")
            .env(FIXTURE, path)
            .spawn()
            .unwrap();
        assert!(broker.respond(std::process::id()).unwrap());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn rejects_other_prompts() {
        let login = Login {
            user: "demo".into(),
            host: "host".into(),
            password: "test".into(),
        };
        assert!(login.accepts("demo@host's password: "));
        for prompt in [
            "Password:",
            "OTP:",
            "demo@jump's password: ",
            "other@host's password:",
            "Enter passphrase for key 'host':",
            "Notice: demo@host's password:",
        ] {
            assert!(!login.accepts(prompt));
        }
    }
}
