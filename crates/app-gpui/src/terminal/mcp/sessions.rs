use super::{
    DEFAULT_LINES, Reply, Tool, host,
    server::{Request, Server},
};
use crate::terminal::{Pane, Tab, Workspace, notifications, shortcuts::COMMANDS};
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Point},
    term::{TermMode, cell::LineLength},
};
use gpui::{AnyWindowHandle, App, Context};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    io,
    rc::{Rc, Weak},
};
use uuid::Uuid;

// The listeners belong to the app, not to the first window (which can close
// while other windows and detached tabs continue running).
struct Service(Option<Running>);
impl gpui::Global for Service {}

struct Running {
    stdio: Rc<Server>,
    http: Rc<super::Endpoint>,
    last_window: Cell<AnyWindowHandle>,
    generation: Rc<()>,
}

fn running(cx: &App) -> Option<&Running> {
    cx.try_global::<Service>()?.0.as_ref()
}

pub(in crate::terminal) fn http_endpoint(cx: &App) -> Option<&super::Endpoint> {
    running(cx).map(|service| service.http.as_ref())
}

pub(super) fn activities(cx: &App) -> Option<(&super::Activity, &super::Activity)> {
    running(cx).map(|s| (&s.stdio.activity, &s.http.activity))
}

impl Running {
    fn start(window: AnyWindowHandle, cx: &mut App) -> io::Result<Self> {
        let (stdio, local) = Server::bind(&host::private_dir()?)?;
        let (http, remote) = super::Endpoint::start()?;
        let service = Self {
            stdio: Rc::new(stdio),
            http: Rc::new(http),
            last_window: Cell::new(window),
            generation: Rc::new(()),
        };
        service.handle(
            local,
            service.stdio.activity.clone(),
            Rc::downgrade(&service.stdio),
            cx,
        );
        service.handle(
            remote,
            service.http.activity.clone(),
            Rc::downgrade(&service.http),
            cx,
        );
        Ok(service)
    }

    fn handle<T: 'static>(
        &self,
        mut requests: tokio::sync::mpsc::Receiver<Request>,
        activity: super::Activity,
        transport: Weak<T>,
        cx: &App,
    ) {
        let generation = Rc::downgrade(&self.generation);
        cx.spawn(async move |cx| {
            while let Some(req) = requests.recv().await {
                cx.update(|cx| {
                    // Closing either transport cancels outstanding requests.
                    // A later restart cannot authorize a previous generation.
                    if req.reply.is_closed() || generation.upgrade().is_none() {
                        return;
                    }
                    let keep_alive = transport.upgrade();
                    let listed = matches!(req.tool, Tool::ListSessions {});
                    let result = execute_in_app(cx, req.tool);
                    let ok = result.is_ok();
                    if req.reply.send(result).is_ok() && ok {
                        activity.record(listed, cx);
                    }
                    if generation.upgrade().is_none() {
                        // The stop command revoked this generation synchronously.
                        // Keep just its transport alive until the bounded request
                        // finishes writing the response or times out.
                        cx.spawn(async move |_| {
                            req.finished.cancelled().await;
                            drop(keep_alive);
                        })
                        .detach();
                    }
                });
            }
        })
        .detach();
    }
}

impl Workspace {
    pub(in crate::terminal) fn init_mcp(&mut self, cx: &mut Context<Self>) {
        if cx.try_global::<Service>().is_none() {
            let service = if self.prefs.mcp_enabled {
                match Running::start(self.main_window, cx) {
                    Ok(service) => Some(service),
                    Err(e) => {
                        self.error = Some(format!("MCP · {e}"));
                        None
                    }
                }
            } else {
                None
            };
            cx.set_global(Service(service));
        }
        self.prefs.mcp_enabled = running(cx).is_some();
    }

    pub(in crate::terminal) fn track_mcp_window(&self, cx: &App) {
        if let Some(service) = running(cx) {
            service.last_window.set(self.main_window);
        }
    }

    pub(in crate::terminal) fn set_mcp_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled == running(cx).is_some() {
            return;
        }
        self.error = None;
        let service = if enabled {
            match Running::start(self.main_window, cx) {
                Ok(service) => Some(service),
                Err(e) => {
                    self.error = Some(format!("MCP · {e}"));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        cx.set_global(Service(service));
        self.prefs.mcp_enabled = enabled;
        self.save(cx, None);
        cx.notify();
    }
}

fn active_workspace(cx: &App) -> Option<AnyWindowHandle> {
    let last = running(cx)?.last_window.get();
    let workspaces = cx
        .windows()
        .into_iter()
        .filter(|h| h.downcast::<Workspace>().is_some())
        .collect::<Vec<_>>();
    if workspaces.contains(&last) {
        return Some(last);
    }
    // No implicit target if the previous window closed and more than one remains.
    match workspaces.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

fn execute_in_app(cx: &mut App, tool: Tool) -> Reply {
    match tool {
        Tool::RunCommand { command_id } => return run_command(cx, &command_id),
        Tool::FocusTerminal { session_id } => return focus_terminal(cx, session_id),
        _ => {}
    }
    let active = active_workspace(cx);
    let views = cx.windows().into_iter().filter_map(|window| {
        let workspace = window.downcast::<Workspace>()?.read(cx).ok()?;
        let active_tab =
            (active == Some(window) && !workspace.show_files).then_some(workspace.active);
        Some((&workspace.tabs[..], active_tab))
    });
    execute(views, tool)
}

fn focus_terminal(cx: &mut App, session_id: Uuid) -> Reply {
    let (window, id) = cx
        .windows()
        .into_iter()
        .find_map(|window| {
            let workspace = window.downcast::<Workspace>()?.read(cx).ok()?;
            let pane = workspace
                .tabs
                .iter()
                .flat_map(|tab| &tab.panes)
                .find(|p| !p.exited && p.mcp_id == session_id)?;
            Some((window, pane.session.id))
        })
        .ok_or("Session unavailable. Refresh list_sessions.")?;
    if !notifications::reveal_session(id, cx) {
        return Err("Workspace closed.".into());
    }
    // Activation events may arrive after a pipelined follow-up command.
    if let Some(service) = running(cx) {
        service.last_window.set(window);
    }
    Ok(json!({"session_id": session_id, "focused": true}))
}

fn run_command(cx: &mut App, id: &str) -> Reply {
    let command = COMMANDS
        .iter()
        .find(|cmd| cmd.id == id)
        .ok_or("Unknown command. Check list_commands.")?;
    let main = active_workspace(cx).ok_or("No active workspace. Focus a terminal first.")?;
    let handle = main.downcast::<Workspace>().ok_or("Workspace closed.")?;
    let owner = handle.entity(cx).map_err(|_| "Workspace closed.")?;
    let window = if command.settings_only() {
        owner
            .read(cx)
            .settings_window
            .ok_or("Open Settings first.")?
    } else {
        main
    };
    window
        .update(cx, |_, w, cx| {
            owner.update(cx, |s, cx| {
                let action = command
                    .mcp_action(s)
                    .ok_or("Command unavailable in this workspace.")?;
                // Always dispatch the same action as a shortcut, including the
                // existing file selection, panel focus and confirmation checks.
                s.action(action, w, cx);
                if running(cx).is_none()
                    && let Some(err) = &s.error
                {
                    return Err(err.clone());
                }
                Ok(json!({"command_id":id,"dispatched":true}))
            })
        })
        .map_err(|_| "Workspace closed.")?
}

fn execute<'a>(windows: impl IntoIterator<Item = (&'a [Tab], Option<usize>)>, tool: Tool) -> Reply {
    let mut panes = windows
        .into_iter()
        .enumerate()
        .flat_map(|(wi, (tabs, active_tab))| {
            tabs.iter().enumerate().flat_map(move |(ti, t)| {
                t.panes.iter().enumerate().filter_map(move |(pi, p)| {
                    let active = active_tab == Some(ti) && t.active == pi;
                    (!p.exited).then_some((wi + 1, ti + 1, pi + 1, p, active))
                })
            })
        });
    let target = match &tool {
        Tool::ListCommands {} => {
            let commands = COMMANDS.iter().map(|cmd| {
                json!({"id":cmd.id,"name":crate::i18n::tr(cmd.name),"group":crate::i18n::tr(cmd.group)})
            }).collect::<Vec<_>>();
            return Ok(json!({"commands":commands}));
        }
        Tool::FocusTerminal { .. } | Tool::RunCommand { .. } => {
            return Err("This action requires an OreoTerm window.".into());
        }
        Tool::ListSessions {} => {
            let sessions: Vec<_> = panes
                .map(|(window,tab, pane, p, active)| {
                    let remote = p.active_remote();
                    json!({
                        "session_id":p.mcp_id, "window":window, "tab":tab, "pane":pane, "title":p.title,
                        "kind":if remote.is_some() {"ssh"} else {"local"},
                        "host":remote.map(|r| &r.host),
                        "writable":true, "active":active,
                    })
                })
                .collect();
            return Ok(json!({"sessions":sessions}));
        }
        Tool::ReadTerminal { session_id, .. } | Tool::SendInput { session_id, .. } => *session_id,
    };
    let (_, _, _, pane, _) = panes
        .find(|(_, _, _, p, active)| target.map_or(*active, |id| p.mcp_id == id))
        .ok_or("Session unavailable. Refresh list_sessions.")?;
    let id = pane.mcp_id;
    match tool {
        Tool::ReadTerminal { lines, .. } => {
            let mut result = snapshot(pane, lines.unwrap_or(DEFAULT_LINES));
            result["session_id"] = json!(id);
            Ok(result)
        }
        Tool::SendInput {
            mut text, submit, ..
        } => {
            if submit {
                text.push('\r');
            }
            pane.session
                .try_send_bytes(text.as_bytes())
                .map_err(|_| "Session disconnected.")?;
            Ok(json!({"queued":true,"session_id":id}))
        }
        _ => unreachable!(),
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
    #[cfg(unix)]
    use std::{fs, io::Read, os::unix::net::UnixListener};
    use std::{io::Write, thread, time::Duration};

    fn pane(id: usize, session: Session) -> Pane {
        Pane {
            event_owner: Default::default(),
            id,
            session,
            mcp_id: Uuid::new_v4(),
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

    #[test]
    fn permissions_persist_without_promoting_an_empty_selection_to_all() {
        use crate::terminal::Preferences;
        let mut prefs: Preferences = serde_json::from_str(r#"{"mcp_enabled":true}"#).unwrap();
        assert!(prefs.mcp_tabs.is_none());
        for tabs in [
            std::collections::BTreeMap::new(),
            [(Uuid::new_v4(), vec![Uuid::new_v4()])].into(),
        ] {
            prefs.mcp_tabs = Some(tabs);
            let saved = serde_json::to_vec(&prefs).unwrap();
            let loaded: Preferences = serde_json::from_slice(&saved).unwrap();
            assert!(loaded.mcp_enabled);
            assert_eq!(loaded.mcp_tabs, prefs.mcp_tabs);
        }
    }

    #[test]
    fn commands_are_discoverable_without_an_open_pane() {
        let list = execute([], Tool::ListCommands {}).unwrap();
        let commands = list["commands"].as_array().unwrap();
        assert_eq!(commands.len(), COMMANDS.len());
        for id in [
            "tab",
            "split_down",
            "split_right",
            "close",
            "settings",
            "files",
            "file_preview",
            "transfer_tasks",
        ] {
            assert!(commands.iter().any(|item| item["id"] == id));
        }
    }

    #[test]
    fn active_and_explicit_targets_span_all_live_windows() {
        let fixture = |id| {
            let (client, mut peer) = host::stream_pair();
            peer.write_all(&0_u32.to_be_bytes()).unwrap();
            let (session, events) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
            let tab = Tab {
                mcp_id: Uuid::new_v4(),
                name: None,
                panes: vec![pane(id, session)],
                active: 0,
                layout: Layout::Pane(0),
                profile: 0,
            };
            ([tab], peer, events)
        };
        let (first, _a, _events_a) = fixture(1);
        let (mut second, _b, _events_b) = fixture(2);
        let first_id = first[0].panes[0].mcp_id;
        let second_id = second[0].panes[0].mcp_id;
        let read = |session_id| Tool::ReadTerminal {
            session_id,
            lines: None,
        };
        let views = [(&first[..], None), (&second[..], Some(0))];
        let list = execute(views, Tool::ListSessions {}).unwrap();
        assert_eq!(list["sessions"].as_array().unwrap().len(), 2);
        assert_eq!(list["sessions"][1]["window"], 2);
        assert_eq!(list["sessions"][1]["active"], true);
        assert_eq!(
            execute(views, read(None)).unwrap()["session_id"],
            second_id.to_string()
        );
        assert_eq!(
            execute(views, read(Some(first_id))).unwrap()["session_id"],
            first_id.to_string()
        );
        let send = Tool::SendInput {
            session_id: None,
            text: "test".into(),
            submit: false,
        };
        assert_eq!(
            execute(views, send).unwrap()["session_id"],
            second_id.to_string()
        );
        second[0].panes[0].exited = true;
        let views = [(&first[..], None), (&second[..], Some(0))];
        assert!(execute(views, read(None)).is_err());
        assert!(execute(views, read(Some(second_id))).is_err());
        assert_eq!(
            execute(views, Tool::ListSessions {}).unwrap()["sessions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    // Optional because the SDK is installed separately under target/mcp-interop.
    #[test]
    #[ignore = "requires a built app-gpui binary, Node.js and @modelcontextprotocol/sdk"]
    fn typescript_sdk_interop() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (client, mut peer) = host::stream_pair();
        let text = b"SDK fixture";
        peer.write_all(&(text.len() as u32).to_be_bytes()).unwrap();
        peer.write_all(text).unwrap();
        let (session, mut events) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
        assert!(matches!(events.blocking_recv(), Some((Event::Wakeup, _))));
        let fixture = pane(0, session);
        let tabs = [Tab {
            mcp_id: Uuid::new_v4(),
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
                let _ = req.reply.send(execute([(&tabs[..], Some(0))], req.tool));
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        };
        drop(tabs);
        assert!(status.success());
    }

    #[cfg(unix)]
    #[test]
    fn live_local_and_ssh_sessions_over_private_socket() {
        let dir = host::private_dir()
            .unwrap()
            .join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join(SOCKET);
        drop(UnixListener::bind(&path).unwrap()); // stale after a crash
        let (server, mut requests) = Server::bind(&dir).unwrap();
        assert!(Server::bind(&dir).is_err());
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
        let local = pane(0, session);
        let local_id = local.mcp_id;

        // A simulated SSH pane uses exactly the same PTY framing.
        let (client, mut peer) = host::stream_pair();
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
            mcp_id: Uuid::new_v4(),
            name: None,
            panes: vec![local, ssh],
            active: 0,
            layout: Layout::Pane(0),
            profile: 0,
        }];
        let list = || Tool::ListSessions {};
        let read = |session_id, lines| Tool::ReadTerminal {
            session_id: Some(session_id),
            lines,
        };
        let send = |session_id, text: &str| Tool::SendInput {
            session_id: Some(session_id),
            text: text.into(),
            submit: true,
        };
        let mut call = |tabs: &[Tab], tool| {
            thread::scope(|scope| {
                let task = scope.spawn(|| exchange(&path, tool));
                let req = requests.blocking_recv().unwrap();
                assert!(!req.finished.is_cancelled());
                req.reply
                    .send(execute([(tabs, Some(0))], req.tool))
                    .unwrap();
                let result = task.join().unwrap();
                crate::terminal::mcp::server::assert_finished(req.finished);
                result
            })
        };
        let sessions = call(&tabs, list()).unwrap();
        assert_eq!(sessions["sessions"].as_array().unwrap().len(), 2);
        assert_eq!(sessions["sessions"][0]["session_id"], local_id.to_string());
        let ssh_id = tabs[0].panes[1].mcp_id;
        assert_eq!(sessions["sessions"][1]["kind"], "ssh");
        assert_eq!(sessions["sessions"][1]["host"], "example.test");
        assert_eq!(
            call(&tabs, read(ssh_id, Some(1))).unwrap()["text"]
                .as_str()
                .unwrap()
                .trim(),
            "远端 $"
        );
        assert_eq!(sessions["sessions"][1]["writable"], true);
        call(&tabs, send(ssh_id, "pwd")).unwrap();
        let mut frame = [0; 8];
        peer.read_exact(&mut frame).unwrap();
        assert_eq!(&frame, b"\x04\x01\x00\x04pwd\r");
        tabs[0].panes[1].mcp_id = Uuid::new_v4();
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
