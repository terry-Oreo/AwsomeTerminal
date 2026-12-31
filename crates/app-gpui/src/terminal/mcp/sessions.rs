use super::{
    DEFAULT_LINES, Reply, Tool, host,
    server::{Request, Server},
};
use crate::terminal::{Pane, Tab, Workspace};
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Point},
    term::{TermMode, cell::LineLength},
};
use gpui::Context;
use serde_json::{Value, json};
use std::{io, rc::Rc};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::terminal) enum Access {
    Off,
    ReadOnly,
    ReadWrite,
}

pub(in crate::terminal) struct Grant {
    // Separate from the PTY ID. Revocation invalidates previously copied IDs.
    id: Uuid,
    pub access: Access,
    pub(super) server: Rc<Server>,
}

impl Workspace {
    fn handle_mcp(
        mut requests: tokio::sync::mpsc::Receiver<Request>,
        activity: super::Activity,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Some(req) = requests.recv().await {
                if req.reply.is_closed() {
                    continue;
                }
                if this
                    .update(cx, |s, cx| {
                        let listed = matches!(req.tool, Tool::ListSessions {});
                        let result = execute(&s.tabs, req.tool);
                        let ok = result.is_ok();
                        if req.reply.send(result).is_ok() && ok {
                            activity.record(listed, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(in crate::terminal) fn toggle_mcp_http(
        &mut self,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        if self.mcp_http.take().is_none() {
            let (endpoint, requests) = super::Endpoint::start()?;
            Self::handle_mcp(requests, endpoint.activity.clone(), cx);
            self.mcp_http = Some(endpoint);
        }
        Ok(())
    }

    pub(in crate::terminal) fn set_mcp_access(
        &mut self,
        pane_id: usize,
        access: Access,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let server = self
            .tabs
            .iter()
            .flat_map(|t| &t.panes)
            .find_map(|p| p.mcp.as_ref().map(|grant| grant.server.clone()));
        let Some(pane) = self
            .tabs
            .iter_mut()
            .flat_map(|t| &mut t.panes)
            .find(|p| p.id == pane_id && !p.exited)
        else {
            return Ok(());
        };
        if access == Access::Off {
            pane.mcp = None;
        } else if let Some(grant) = &mut pane.mcp {
            grant.access = access;
        } else {
            let server = if let Some(server) = server {
                server
            } else {
                let (server, requests) = Server::bind(&host::private_dir()?)?;
                Self::handle_mcp(requests, server.activity.clone(), cx);
                Rc::new(server)
            };
            pane.mcp = Some(Grant {
                id: Uuid::new_v4(),
                access,
                server,
            });
        }
        Ok(())
    }
}

fn execute(tabs: &[Tab], tool: Tool) -> Reply {
    let mut shared = tabs.iter().enumerate().flat_map(|(ti, t)| {
        t.panes.iter().enumerate().filter_map(move |(pi, p)| {
            let grant = p.mcp.as_ref()?;
            (!p.exited).then_some((ti + 1, pi + 1, p, grant))
        })
    });
    let id = match &tool {
        Tool::ListSessions {} => {
            let sessions: Vec<_> = shared
                .map(|(tab, pane, p, g)| {
                    let remote = p.active_remote();
                    json!({
                        "session_id":g.id, "tab":tab, "pane":pane, "title":p.title,
                        "kind":if remote.is_some() {"ssh"} else {"local"},
                        "host":remote.map(|r| &r.host),
                        "writable":g.access == Access::ReadWrite,
                    })
                })
                .collect();
            return Ok(json!({"sessions":sessions}));
        }
        Tool::ReadTerminal { session_id, .. } | Tool::SendInput { session_id, .. } => *session_id,
    };
    let (_, _, pane, grant) = shared
        .find(|(_, _, _, g)| g.id == id)
        .ok_or("Session unavailable. Refresh list_sessions.")?;
    match tool {
        Tool::ReadTerminal { lines, .. } => Ok(snapshot(pane, lines.unwrap_or(DEFAULT_LINES))),
        Tool::SendInput {
            mut text, submit, ..
        } => {
            if grant.access != Access::ReadWrite {
                return Err("Session is read-only.".into());
            }
            if submit {
                text.push('\r');
            }
            pane.session
                .try_send_bytes(text.as_bytes())
                .map_err(|_| "Session disconnected.")?;
            Ok(json!({"queued":true,"session_id":id}))
        }
        Tool::ListSessions {} => unreachable!(),
    }
}

fn snapshot(pane: &Pane, lines: usize) -> Value {
    const MAX_TEXT: usize = 64 * 1024;
    let term = pane.session.term.lock();
    // Ignore unused rows below the prompt without changing the user's viewport.
    let mut end = term.bottommost_line();
    while end > term.grid().cursor.point.line && term.grid()[end].line_length().0 == 0 {
        end -= 1;
    }
    let start = (end - (lines as i32 - 1)).max(term.topmost_line());
    let text = term.bounds_to_string(
        Point::new(start, Column(0)),
        Point::new(end, term.last_column()),
    );
    let alt = term.mode().contains(TermMode::ALT_SCREEN);
    let more = start > term.topmost_line();
    drop(term);
    let offset = text.ceil_char_boundary(text.len().saturating_sub(MAX_TEXT));
    json!({"text":&text[offset..],"truncated":more || offset>0,"alternate_screen":alt})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{layout::Layout, session::Session};
    #[cfg(unix)]
    use crate::terminal::{
        mcp::{SOCKET, exchange},
        restore::Remote,
    };
    use alacritty_terminal::event::Event;
    #[cfg(unix)]
    use alacritty_terminal::tty;
    use std::{fs, io::Write, thread, time::Duration};
    #[cfg(unix)]
    use std::{
        io::Read,
        os::unix::net::{UnixListener, UnixStream},
    };
    #[cfg(windows)]
    use uds_windows::UnixStream;

    fn pane(id: usize, session: Session) -> Pane {
        Pane {
            event_owner: Default::default(),
            id,
            session,
            mcp: None,
            shell: Default::default(),
            remote: None,
            inferred_remote: None,
            profile_route: Default::default(),
            title: format!("shell {id}"),
            exited: false,
            bounds: Default::default(),
            cursor: Default::default(),
            wheel: 0.,
            mouse_down: None,
        }
    }

    // Optional because the SDK is installed separately under target/mcp-interop.
    #[test]
    #[ignore = "requires a built app-gpui binary, Node.js and @modelcontextprotocol/sdk"]
    fn typescript_sdk_interop() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = host::private_dir()
            .unwrap()
            .join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let (server, _rx) = Server::bind(&dir).unwrap();
        let (client, mut peer) = UnixStream::pair().unwrap();
        let text = b"SDK fixture";
        peer.write_all(&(text.len() as u32).to_be_bytes()).unwrap();
        peer.write_all(text).unwrap();
        let (session, mut events) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
        assert!(matches!(events.blocking_recv(), Some((Event::Wakeup, _))));
        let mut fixture = pane(0, session);
        fixture.mcp = Some(Grant {
            id: Uuid::new_v4(),
            access: Access::ReadOnly,
            server: Rc::new(server),
        });
        let tabs = [Tab {
            name: None,
            panes: vec![fixture],
            active: 0,
            layout: Layout::Pane(0),
            profile: 0,
        }];
        let (endpoint, mut requests) = super::super::Endpoint::start().unwrap();
        let mut child = std::process::Command::new("node")
            .current_dir(&root)
            .env("NODE_PATH", root.join("target/mcp-interop/node_modules"))
            .env("OREOTERM_TEST_URL", endpoint.url())
            .env("OREOTERM_TEST_TOKEN", endpoint.token())
            .arg("scripts/test-mcp-sdk.cjs")
            .arg(root.join(format!(
                "target/debug/app-gpui{}",
                std::env::consts::EXE_SUFFIX
            )))
            .spawn()
            .unwrap();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if let Ok(req) = requests.try_recv() {
                let _ = req.reply.send(execute(&tabs, req.tool));
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        };
        drop(tabs);
        fs::remove_file(dir.join("mcp.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
        assert!(status.success());
    }

    #[cfg(unix)]
    #[test]
    fn live_pty_and_ssh_grants_over_private_socket() {
        let dir = host::private_dir()
            .unwrap()
            .join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join(SOCKET);
        drop(UnixListener::bind(&path).unwrap()); // stale after a crash
        let (server, mut requests) = Server::bind(&dir).unwrap();
        assert!(Server::bind(&dir).is_err());
        let server = Rc::new(server);
        let grant = |access| Grant {
            id: Uuid::new_v4(),
            access,
            server: server.clone(),
        };

        // The local shell runs before sharing. MCP should see its existing state.
        let id = Uuid::new_v4();
        let listener = UnixListener::bind(host::socket(id).unwrap()).unwrap();
        let worker = thread::spawn(move || {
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
            fs::remove_file(host::socket(id).unwrap()).unwrap();
        });
        let (session, _events) =
            Session::connect(id, host::attach(id).unwrap(), false, 1000).unwrap();
        session.send("existing=Oreo\r".into());
        let mut local = pane(0, session);
        local.mcp = Some(grant(Access::ReadWrite));
        let local_id = local.mcp.as_ref().unwrap().id;

        // A simulated SSH pane uses exactly the same PTY framing.
        let (client, mut peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let replay = "earlier\r\n\x1b[31m远端\x1b[0m $ ";
        peer.write_all(&(replay.len() as u32).to_be_bytes())
            .unwrap();
        peer.write_all(replay.as_bytes()).unwrap();
        let (session, mut events) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
        assert!(matches!(events.blocking_recv(), Some((Event::Wakeup, _))));
        let mut ssh = pane(1, session);
        ssh.remote = Some(Remote::from_profile(&core_model::SftpProfile::new(
            "example.test",
        )));
        let mut tabs = [Tab {
            name: None,
            panes: vec![local, ssh],
            active: 0,
            layout: Layout::Pane(0),
            profile: 0,
        }];
        let list = || Tool::ListSessions {};
        let read = |session_id, lines| Tool::ReadTerminal { session_id, lines };
        let send = |session_id, text: &str| Tool::SendInput {
            session_id,
            text: text.into(),
            submit: true,
        };
        let mut call = |tabs: &[Tab], tool| {
            thread::scope(|scope| {
                let task = scope.spawn(|| exchange(&path, tool));
                let req = requests.blocking_recv().unwrap();
                req.reply.send(execute(tabs, req.tool)).unwrap();
                task.join().unwrap()
            })
        };
        let sessions = call(&tabs, list()).unwrap();
        assert_eq!(sessions["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(sessions["sessions"][0]["session_id"], local_id.to_string());
        tabs[0].panes[1].mcp = Some(grant(Access::ReadOnly));
        let ssh_id = tabs[0].panes[1].mcp.as_ref().unwrap().id;
        let sessions = call(&tabs, list()).unwrap();
        assert_eq!(sessions["sessions"][1]["kind"], "ssh");
        assert_eq!(sessions["sessions"][1]["host"], "example.test");
        assert_eq!(
            call(&tabs, read(ssh_id, Some(1))).unwrap()["text"]
                .as_str()
                .unwrap()
                .trim(),
            "远端 $"
        );
        assert!(call(&tabs, send(ssh_id, "blocked")).is_err());
        tabs[0].panes[1].mcp.as_mut().unwrap().access = Access::ReadWrite;
        call(&tabs, send(ssh_id, "pwd")).unwrap();
        let mut frame = [0; 8];
        peer.read_exact(&mut frame).unwrap();
        assert_eq!(&frame, b"\x04\x01\x00\x04pwd\r");
        tabs[0].panes[1].mcp = Some(grant(Access::ReadWrite));
        assert!(call(&tabs, send(ssh_id, "stale")).is_err());
        tabs[0].panes[1].exited = true;
        assert_eq!(
            call(&tabs, list()).unwrap()["sessions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        call(&tabs, send(local_id, "echo \"$existing\"Term")).unwrap();
        for _ in 0..100 {
            if snapshot(&tabs[0].panes[0], 80)["text"]
                .as_str()
                .unwrap()
                .contains("OreoTerm")
            {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let output = call(&tabs, read(local_id, None)).unwrap();
        assert!(output["text"].as_str().unwrap().contains("OreoTerm"));
        tabs[0].panes[0].session.close();
        worker.join().unwrap();
        drop(tabs);
        drop(server);
        assert!(!path.exists());
        fs::remove_file(dir.join("mcp.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
