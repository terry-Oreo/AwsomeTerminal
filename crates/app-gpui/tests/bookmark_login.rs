//! The real macOS OpenSSH client against the existing password-only fixture.
#![cfg(target_os = "macos")]
#[path = "../../proto-sftp/tests/common/mock_server.rs"]
mod mock_server;

use mock_server::RunningMockServer;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    time::Duration,
};

fn input(socket: &mut UnixStream, value: &str) {
    socket.write_all(&[1]).unwrap();
    socket
        .write_all(&(value.len() as u16).to_be_bytes())
        .unwrap();
    socket.write_all(value.as_bytes()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn openssh_password_and_manual_retry() {
    let server = RunningMockServer::start(Default::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    for retry in [false, true] {
        let id = uuid::Uuid::new_v4();
        let mut child = Command::new(env!("CARGO_BIN_EXE_app-gpui"))
            .args(["--pty-host", &id.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let launch = serde_json::json!({
            "program":"/usr/bin/ssh","env":{},"cwd":dir.path(),
            "args":["-F","/dev/null","-o","StrictHostKeyChecking=ask","-o",format!("UserKnownHostsFile={}",known.display()),
                    "-p",server.port().to_string(),"-l","tester","--",server.host(),"printf LOGIN_OK"],
            "login":{"host":server.host(),"user":"tester","password":if retry {"stale"}else{"secret123"}}
        });
        serde_json::to_writer(child.stdin.take().unwrap(), &launch).unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "ready");
        let mut socket = UnixStream::connect(format!("/private/tmp/mysftp-pty-{}/{id}", unsafe {
            libc::geteuid()
        }))
        .unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        let mut header = [0; 5];
        socket.read_exact(&mut header).unwrap();
        let mut output = String::new();
        let mut confirmed = false;
        let mut typed = false;
        let mut buf = [0; 4096];
        while let Ok(n) = socket.read(&mut buf) {
            if n == 0 {
                break;
            }
            output.push_str(&String::from_utf8_lossy(&buf[..n]));
            if !confirmed && output.contains("yes/no") {
                input(&mut socket, "yes\r");
                confirmed = true;
            }
            if !typed && retry && output.contains("password:") {
                input(&mut socket, "secret123\r");
                typed = true;
            }
            if output.contains("LOGIN_OK") {
                break;
            }
        }
        let _ = socket.write_all(&[0]);
        child.wait().unwrap();
        assert!(!output.contains("secret123") && !output.contains("stale"));
        assert!(output.contains("LOGIN_OK"), "{output}");
        assert_eq!(confirmed, !retry);
        assert_eq!(typed, retry);
        if retry {
            assert!(output.contains("Permission denied"), "{output}");
        }
    }
}
