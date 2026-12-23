mod appearance;
pub(crate) mod askpass;
mod blink;
pub(crate) mod host;
mod layout;
mod links;
pub(crate) mod mcp;
pub(crate) mod notifications;
mod operations;
pub(crate) mod restore;
mod shell;
mod sidebar;
mod tabs;
mod tools;
use crate::i18n::tr;
use crate::theme;
use appearance::Look;
use layout::{Divider, Layout};
use restore::Remote;
pub(crate) use tabs::hint;
use tabs::{FileTab, MovedTab};
mod history;
mod hotkey;
mod input;
mod line_edit;
mod paint;
mod resources;
mod session;
mod settings;
mod shortcuts;
mod status;

use crate::activity::{Activity, HideActivity};
use settings::Settings;
pub use settings::install_menu;
use shortcuts::Shortcuts;

use crate::icons::Icon;
use crate::{app::MySftpApp, bridge::BackendBridge};
use alacritty_terminal::{
    event::Event,
    grid::Dimensions,
    index::{Column, Point, Side},
    selection::{Selection, SelectionType},
    term::TermMode,
    vte::ansi::Rgb,
};
use gpui::{
    Bounds, Context, ElementInputHandler, Entity, FocusHandle, Focusable, MouseButton, Pixels,
    StyledImage, Window, canvas, div, prelude::*, px,
};
use serde::{Deserialize, Serialize};
use session::Session;
use std::{path::PathBuf, sync::Arc};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Preferences {
    pub language: crate::i18n::Language,
    profiles: Vec<Look>,
    #[serde(default)]
    themed_profiles: bool,
    selected: usize,
    #[serde(flatten)]
    shortcuts: Shortcuts,
    status: status::Status,
    ssh_sidebar_right: bool,
    pub restore: bool,
    pub debug_mode: bool,
}

type EventOwner = std::rc::Rc<std::cell::RefCell<Option<gpui::WeakEntity<Workspace>>>>;

struct Pane {
    event_owner: EventOwner,
    id: usize,
    session: Session,
    mcp: Option<mcp::Grant>,
    shell: shell::ShellState,
    remote: Option<Remote>,
    inferred_remote: Option<Remote>,
    saved_local_profile: Option<usize>,
    title: String,
    exited: bool,
    bounds: Bounds<Pixels>,
    cursor: Bounds<Pixels>,
    wheel: f32,
    mouse_down: Option<MouseButton>,
}

impl Pane {
    pub(super) fn active_remote(&self) -> Option<&Remote> {
        self.remote.as_ref().or(self.inferred_remote.as_ref())
    }
    pub(super) fn active_remote_cwd(&self) -> Option<&PathBuf> {
        self.shell.remote_cwd.as_ref().or(self.shell.cwd.as_ref())
    }
}

struct Tab {
    name: Option<String>,
    panes: Vec<Pane>,
    active: usize,
    layout: Layout,
    profile: usize,
}

impl Tab {
    fn apply_profile(&mut self, index: usize, prefs: &Preferences) {
        self.profile = index;
        self.apply_history_limit(prefs);
    }

    fn apply_history_limit(&self, prefs: &Preferences) {
        let lines = prefs.profiles[self.profile].scrollback;
        for pane in &self.panes {
            pane.session.set_scrollback(lines);
        }
    }
}

pub struct Workspace {
    focus: FocusHandle,
    bridge: Arc<std::sync::OnceLock<Arc<BackendBridge>>>,
    files: Vec<FileTab>,
    tab_menu: Option<(usize, Pixels)>,
    tab_scroll: gpui::ScrollHandle,
    rename: Option<tabs::Rename>,
    file_index: usize,
    activity: Option<Entity<Activity>>,
    debug: Option<Entity<crate::debug::DebugMonitor>>,
    settings: Option<Settings>,
    operations: Option<operations::Panel>,
    mcp_http: Option<mcp::Endpoint>,
    main_window: gpui::AnyWindowHandle,
    settings_window: Option<gpui::AnyWindowHandle>,
    settings_marked: String,
    show_files: bool,
    ssh_sidebar: Option<sidebar::Hosts>,
    monitor: resources::Monitor,
    prefs: Preferences,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    marked: String,
    search: Option<input::SearchState>,
    error: Option<String>,
    slider: Bounds<Pixels>,
    sliding: bool,
    divider: Option<Divider>,
    maximized: bool,
    blink: blink::Blink,
    hits: Vec<tools::Hit>,
    global_search: Option<Arc<()>>,
    tool: Option<tools::Tool>,
    tool_query: String,
    tool_index: usize,
    tool_prefix: String,
    tool_regex: bool,
    tool_case: bool,
    copy_visual: Option<SelectionType>,
    hovered_link: Option<(usize, links::DetectedLink)>,
    fonts: Vec<String>,
    mono_fonts: Option<Vec<String>>,
    cwd_changed: bool,
}

#[derive(Clone)]
enum Action {
    Ssh(
        Vec<String>,
        Arc<core_model::SftpProfile>,
        Option<PathBuf>,
        Option<String>,
    ),
    Restart(Option<PathBuf>),
    Profile(usize),
    NewProfile,
    DeleteProfile(usize),
    Scrollback(i8),
    Scheme(usize),
    Font(bool),
    Face(bool, String),
    Cursor,
    Blink,
    SolidAnsi,
    Strength(i8),
    Image,
    RemoveImage,
    Fit,
    Mix(i8),
    Restore,
    Maximize,
    RemoteFiles,
    Sidebar,
    SidebarRight(bool),
    CopyMode,
    CycleTab(bool),
    CyclePane(bool),
    ClearScreen,
    EditPaste,
    NamedLayouts,
    Broadcast,
    Tmux,
    Bookmarks,
    PromptPrev,
    PromptNext,
    SelectOutput,
    Tool(tools::Tool),
    Find,
    Tab,
    Select(usize),
    Split(bool),
    Close,
    Files,
    EditLocation,
    Progress,
    DebugMode,
    Settings,
    Toggle,
    Blur,
    Zoom(i8),
    ResetZoom,
}

enum Startup {
    Restore(Option<restore::Snapshot>),
    Move(Option<MovedTab>),
}

impl Workspace {
    pub fn new(
        bridge: Arc<std::sync::OnceLock<Arc<BackendBridge>>>,
        prefs: Preferences,
        saved: Option<restore::Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_tab(bridge, prefs, Startup::Restore(saved), window, cx)
    }

    fn with_tab(
        bridge: Arc<std::sync::OnceLock<Arc<BackendBridge>>>,
        mut prefs: Preferences,
        startup: Startup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        hotkey::track(window);
        let fonts = window.text_system().all_font_names();
        theme::init_mono_font(&fonts);
        prefs.resolve_fonts(&fonts);
        let mut this = Self {
            bridge,
            prefs,
            focus: cx.focus_handle(),
            files: Vec::new(),
            tab_menu: None,
            tab_scroll: gpui::ScrollHandle::new(),
            rename: None,
            file_index: 0,
            activity: None,
            debug: None,
            settings: None,
            operations: None,
            mcp_http: None,
            main_window: window.window_handle(),
            settings_window: None,
            settings_marked: String::new(),
            show_files: false,
            ssh_sidebar: None,
            monitor: resources::Monitor::default(),
            tabs: vec![],
            active: 0,
            next_id: 0,
            marked: String::new(),
            search: None,
            error: None,
            slider: Bounds::default(),
            sliding: false,
            divider: None,
            maximized: false,
            blink: blink::Blink::default(),
            hits: vec![],
            global_search: None,
            tool: None,
            tool_query: String::new(),
            tool_index: 0,
            tool_prefix: String::new(),
            tool_regex: false,
            tool_case: false,
            copy_visual: None,
            hovered_link: None,
            cwd_changed: false,
            fonts,
            mono_fonts: None,
        };
        match startup {
            Startup::Restore(Some(snapshot)) => this.restore_tabs(snapshot, cx),
            Startup::Restore(None) => {}
            Startup::Move(Some(moved)) => this.accept_tab(moved, window, cx),
            Startup::Move(None) => {
                window.remove_window();
                return this;
            }
        }
        cx.on_release(|s, _| restore::forget_window(s.main_window.window_id()))
            .detach();
        if this.tabs.is_empty() && this.files.is_empty() {
            this.action(Action::Tab, window, cx);
        } else {
            this.focus_page(window, cx);
            this.checkpoint(window);
        }
        this.prefs.apply(window);
        this.sync_debug_monitor(window, cx);
        Self::start_monitor(cx);
        cx.observe_window_bounds(window, |s, w, cx| {
            s.checkpoint(w);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |s, _, cx| s.reset_blink(cx))
            .detach();
        cx.observe_window_visibility(window, |s, _, _, cx| s.reset_blink(cx))
            .detach();
        this
    }

    fn current(&self) -> Option<&Pane> {
        let tab = self.tabs.get(self.active)?;
        tab.panes.get(tab.active)
    }

    fn session_position(&self, id: uuid::Uuid) -> Option<(usize, usize)> {
        self.tabs.iter().enumerate().find_map(|(index, tab)| {
            tab.panes
                .iter()
                .position(|p| p.session.id == id)
                .map(|pane| (index, pane))
        })
    }

    fn open_pane(
        &mut self,
        action: &Action,
        restore: Option<&restore::SavedPane>,
        cx: &mut Context<Self>,
    ) -> std::io::Result<Pane> {
        let (args, remote, cwd) = match action {
            Action::Ssh(args, remote, dir, tmux) => (
                Some(args.as_slice()),
                Some(Remote {
                    tmux: tmux.clone(),
                    ..Remote::from_profile(remote)
                }),
                dir.clone(),
            ),
            Action::Restart(dir) => (None, None, dir.clone()),
            _ if restore.is_some() => {
                let p = restore.unwrap();
                (None, p.remote.clone(), p.cwd.clone())
            }
            _ => (
                None,
                None,
                self.current()
                    .filter(|p| p.remote.is_none())
                    .and_then(|p| p.shell.cwd.clone())
                    .filter(|d| d.is_dir()),
            ),
        };
        let mut launch = shell::launch(args, cwd.clone())?;
        if let Action::Ssh(_, profile, _, _) = action
            && !profile.ssh_key_only()
            && let Some(login) = &profile.ssh_login
            && let Ok(Some(password)) =
                crate::passwords::read(profile, &crate::passwords::keychain())
        {
            launch.login = Some(askpass::Login {
                user: login.user.clone(),
                host: login.host.clone(),
                password,
            });
        }
        let title = remote
            .as_ref()
            .map(|r| r.nickname.clone())
            .unwrap_or_else(|| {
                launch
                    .program
                    .rsplit('/')
                    .next()
                    .unwrap_or("shell")
                    .to_owned()
            });
        let initial_title = title.clone();
        let scrollback = self.prefs.scrollback;
        let (session, mut rx) = Session::start(
            launch,
            restore.map(|p| p.id),
            self.prefs.restore,
            scrollback,
        )?;
        let id = self.next_id;
        self.next_id += 1;
        // Moving a live tab changes the event destination, never the PTY or parser.
        let event_owner = EventOwner::default();
        *event_owner.borrow_mut() = Some(cx.weak_entity());
        let owner = event_owner.clone();
        cx.spawn(async move |_, cx| {
            while let Some(event) = rx.recv().await {
                let Some(this) = owner.borrow().clone() else {
                    break;
                };
                let Ok(alive) = this.update(cx, |s, cx| {
                    let Some((tab_idx, pane_idx)) =
                        s.tabs.iter().enumerate().find_map(|(ti, tab)| {
                            tab.panes.iter().position(|p| p.id == id).map(|pi| (ti, pi))
                        })
                    else {
                        return false;
                    };
                    let was_remote = s.tabs[tab_idx].panes[pane_idx].active_remote().is_some();
                    s.tabs[tab_idx].panes[pane_idx].finish_submission();
                    let mut notify_done = None;
                    let mut auto_profile: Option<usize> = None;
                    let mut restore_profile: Option<usize> = None;
                    let profile_idx = s.tabs[tab_idx].profile.min(s.prefs.profiles.len() - 1);
                    for (event, marker) in std::iter::once(event)
                        .chain(std::iter::from_fn(|| rx.try_recv().ok()).take(255))
                    {
                        match event {
                            Event::Title(t) => {
                                let (cursor_line, topmost, delta) = s.tabs[tab_idx].panes[pane_idx]
                                    .session
                                    .title_position(marker);
                                let observed = {
                                    let p = &mut s.tabs[tab_idx].panes[pane_idx];
                                    p.shell.shift_lines(delta, topmost);
                                    p.shell.observe(&t)
                                };
                                match observed {
                                    Some(shell::ShellEvent::Cmd(cmd, after_output)) => {
                                        let p = &mut s.tabs[tab_idx].panes[pane_idx];
                                        p.shell.mark_command(
                                            cursor_line,
                                            cmd.clone(),
                                            after_output,
                                        );
                                        if p.remote.is_none()
                                            && let Some(parsed) = shell::parse_ssh_command(&cmd)
                                        {
                                            let remote = resolve_ssh_remote(
                                                &parsed,
                                                s.bridge.get().map(Arc::as_ref),
                                            );
                                            let host_name = remote.host.clone();
                                            p.shell.set_remote_records(true);
                                            p.inferred_remote = Some(remote);
                                            if p.saved_local_profile.is_none() {
                                                p.saved_local_profile = Some(profile_idx);
                                            }
                                            auto_profile = Some(
                                                s.prefs
                                                    .matching_profile(Some(&host_name), None)
                                                    .unwrap_or_else(|| {
                                                        s.prefs.remote_default_index()
                                                    }),
                                            );
                                        }
                                    }
                                    Some(shell::ShellEvent::Host { user, host }) => {
                                        let p = &mut s.tabs[tab_idx].panes[pane_idx];
                                        let local = shell::local_hostname();
                                        if !local.is_empty() && host != local {
                                            if p.remote.is_none() && p.inferred_remote.is_none() {
                                                p.shell.set_remote_records(true);
                                                let parsed = shell::ParsedSsh {
                                                    proxy_jump: None,
                                                    user: (!user.is_empty()).then_some(user),
                                                    host: host.clone(),
                                                    port: None,
                                                };
                                                p.inferred_remote = Some(resolve_ssh_remote(
                                                    &parsed,
                                                    s.bridge.get().map(Arc::as_ref),
                                                ));
                                                if p.saved_local_profile.is_none() {
                                                    p.saved_local_profile = Some(profile_idx);
                                                }
                                            }
                                            if let Some(m) =
                                                s.prefs.matching_profile(Some(&host), None)
                                            {
                                                auto_profile = Some(m);
                                            }
                                        } else if p.remote.is_none() {
                                            p.shell.set_remote_records(false);
                                            p.inferred_remote = None;
                                            p.shell.remote_cwd = None;
                                            restore_profile = p.saved_local_profile.take();
                                        }
                                    }
                                    Some(shell::ShellEvent::Prompt { status, cwd }) => {
                                        s.cwd_changed = true;
                                        let p = &mut s.tabs[tab_idx].panes[pane_idx];
                                        p.shell.mark_prompt(cursor_line, status, cwd.clone());
                                        if let Some(fin) = p.shell.last_finished.take() {
                                            notify_done = Some(fin);
                                        }
                                        let active_host = p.active_remote().map(|r| r.host.clone());
                                        let matched = s
                                            .prefs
                                            .matching_profile(active_host.as_deref(), Some(&cwd));
                                        if matched.is_some() {
                                            auto_profile = matched;
                                        }
                                    }
                                    None if !t.starts_with("OreoTerm/")
                                        && !t.starts_with("MySftp/") =>
                                    {
                                        s.tabs[tab_idx].panes[pane_idx].title = t
                                            .chars()
                                            .filter(|c| !c.is_control())
                                            .take(80)
                                            .collect();
                                    }
                                    None => {}
                                }
                            }
                            Event::ResetTitle => {
                                s.tabs[tab_idx].panes[pane_idx].title = title.clone()
                            }
                            Event::Exit | Event::ChildExit(_) => {
                                let p = &mut s.tabs[tab_idx].panes[pane_idx];
                                p.exited = true;
                                p.mcp = None;
                                cx.notify();
                            }
                            Event::PtyWrite(t) => s.tabs[tab_idx].panes[pane_idx].session.send(t),
                            Event::TextAreaSizeRequest(reply) => {
                                let p = &s.tabs[tab_idx].panes[pane_idx];
                                p.session.send(reply(p.session.size))
                            }
                            Event::ColorRequest(i, reply) => {
                                let look = &s.prefs.profiles[profile_idx];
                                let [_, r, g, b] = paint::palette_for(i, look).to_be_bytes();
                                s.tabs[tab_idx].panes[pane_idx].session.send(reply(Rgb {
                                    r,
                                    g,
                                    b,
                                }));
                            }
                            _ => {}
                        }
                    }
                    let pane = &mut s.tabs[tab_idx].panes[pane_idx];
                    let changed_host = was_remote != pane.active_remote().is_some();
                    if changed_host {
                        pane.mcp = None;
                        cx.notify();
                    }
                    if tab_idx == s.active
                        && pane_idx == s.tabs[tab_idx].active
                        && changed_host
                        && matches!(
                            s.tool,
                            Some(
                                tools::Tool::History
                                    | tools::Tool::PasteHistory
                                    | tools::Tool::PasteEdit
                            )
                        )
                    {
                        s.tool = None;
                        s.hits.clear();
                        s.tool_query.clear();
                    }
                    if let Some(next_prof) = auto_profile.or(restore_profile)
                        && next_prof < s.prefs.profiles.len()
                        && s.tabs[tab_idx].profile != next_prof
                    {
                        s.tabs[tab_idx].apply_profile(next_prof, &s.prefs);
                        if tab_idx == s.active {
                            s.commit_settings_field(cx);
                            s.prefs.selected = next_prof;
                            let _ = s.main_window.update(cx, |_, w, _| s.prefs.apply(w));
                            cx.notify();
                        }
                    }
                    if let Some((code, dur)) = notify_done {
                        let session = s.tabs[tab_idx].panes[pane_idx].session.id;
                        notifications::command_finished(session, tab_idx, pane_idx, code, dur, cx);
                    }
                    if !s.show_files && tab_idx == s.active {
                        cx.notify();
                    }
                    true
                }) else {
                    break;
                };
                if !alive {
                    break;
                }
            }
        })
        .detach();
        Ok(Pane {
            event_owner,
            id,
            session,
            mcp: None,
            title: initial_title,
            remote,
            inferred_remote: None,
            saved_local_profile: None,
            shell: shell::ShellState {
                cwd,
                ..Default::default()
            },
            exited: false,
            bounds: Bounds::default(),
            cursor: Bounds::default(),
            wheel: 0.,
            mouse_down: None,
        })
    }

    fn remap_profiles(&mut self, removed: usize) {
        let remap = |index: &mut usize| {
            if *index == removed {
                *index = 0;
            } else if *index > removed {
                *index -= 1;
            }
        };
        for tab in &mut self.tabs {
            remap(&mut tab.profile);
            for pane in &mut tab.panes {
                if let Some(index) = &mut pane.saved_local_profile {
                    remap(index);
                }
            }
        }
    }

    fn save(&mut self, cx: &mut Context<Self>, removed: Option<usize>) {
        if let Err(e) = self.prefs.save() {
            tracing::error!(target: "app_gpui", "failed to save terminal settings: {e}");
            self.error = Some(tf!(
                "无法保存终端设置 · {e}",
                "Could not save terminal settings · {e}"
            ));
        }
        // Preferences are shared on disk. Keep each window's selected profile local.
        for handle in cx.windows() {
            if handle == self.main_window {
                continue;
            }
            let Some(target) = handle.downcast::<Self>() else {
                continue;
            };
            let prefs = self.prefs.clone();
            cx.defer(move |cx| {
                let _ = target.update(cx, |s, w, cx| {
                    if let Some(index) = removed {
                        s.remap_profiles(index);
                    }
                    let old = std::mem::replace(&mut s.prefs, prefs);
                    if let Some(tab) = s.tabs.get(s.active) {
                        s.prefs.selected = tab.profile;
                    }
                    for tab in &s.tabs {
                        for pane in &tab.panes {
                            if old.restore != s.prefs.restore {
                                pane.session.persist(s.prefs.restore);
                            }
                            let lines = s.prefs.profiles[tab.profile].scrollback;
                            if removed.is_some()
                                || old
                                    .profiles
                                    .get(tab.profile)
                                    .is_none_or(|p| p.scrollback != lines)
                            {
                                pane.session.set_scrollback(lines);
                            }
                        }
                    }
                    s.prefs.apply(w);
                    s.sync_debug_monitor(w, cx);
                    s.checkpoint(w);
                    cx.notify();
                });
            });
        }
    }

    fn sync_debug_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.debug_mode {
            if self.debug.is_none() {
                let mon = cx.new(crate::debug::DebugMonitor::new);
                cx.observe(&mon, |_, _, cx| cx.notify()).detach();
                cx.subscribe_in(
                    &mon,
                    window,
                    |s, _, event: &crate::debug::DebugMonitorEvent, w, cx| match event {
                        crate::debug::DebugMonitorEvent::DisableDebug => {
                            if s.prefs.debug_mode {
                                s.action(Action::DebugMode, w, cx);
                            }
                        }
                    },
                )
                .detach();
                self.debug = Some(mon);
            }
        } else {
            self.debug = None;
        }
    }

    pub(super) fn debug_search_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.debug
            .as_ref()
            .is_some_and(|d| d.read(cx).search_focused(window, cx))
    }

    fn backend(&mut self, cx: &mut Context<Self>) -> Option<Arc<BackendBridge>> {
        if let Some(bridge) = self.bridge.get() {
            return Some(bridge.clone());
        }
        match BackendBridge::new() {
            Ok(bridge) => {
                tracing::info!(target: "app_gpui", "backend bridge initialized");
                let _ = self.bridge.set(bridge.clone());
                Some(bridge)
            }
            Err(e) => {
                tracing::error!(target: "app_gpui", "backend bridge init failed: {e}");
                self.error = Some(tf!(
                    "文件传输初始化失败 · {e}",
                    "Could not initialize file transfer · {e}"
                ));
                cx.notify();
                None
            }
        }
    }

    fn current_mut(&mut self) -> Option<&mut Pane> {
        let tab = self.tabs.get_mut(self.active)?;
        tab.panes.get_mut(tab.active)
    }

    pub(super) fn open_link(
        &mut self,
        target: links::LinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            links::LinkTarget::Url(url) => cx.open_url(&url),
            links::LinkTarget::LocalPath { path, .. } => {
                let _ = std::process::Command::new("/usr/bin/open")
                    .arg(&path)
                    .spawn();
            }
            links::LinkTarget::RemotePath(rp) => {
                self.open_remote_path_in_files(rp, window, cx);
            }
        }
    }

    fn open_remote_path_in_files(
        &mut self,
        remote_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.current() else {
            return;
        };
        let Some(remote) = p.active_remote().cloned() else {
            self.error = Some(tr("请先连接或进入 SSH 终端").into());
            return;
        };
        let dir = if remote_path.ends_with('/') {
            remote_path
        } else {
            let last = remote_path.rsplit('/').next().unwrap_or("");
            if last.contains('.') {
                let parent = std::path::Path::new(&remote_path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "/".into());
                if parent.is_empty() {
                    "/".into()
                } else {
                    parent
                }
            } else {
                remote_path
            }
        };
        let Some(bridge) = self.backend(cx) else {
            return;
        };
        let mut profile = remote.profile(&bridge);
        profile.default_path = Some(dir);
        self.add_file_tab(window, cx);
        self.files[self.file_index]
            .file
            .update(cx, |file, cx| file.connect_profile(profile, cx));
        self.show_files = true;
        self.focus_page(window, cx);
    }

    fn drop_files_on_pane(
        &mut self,
        pane_idx: usize,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(pane) = tab.panes.get(pane_idx) else {
            return;
        };
        if let Some(remote) = pane.active_remote().cloned() {
            // A locally inferred SSH session may still have the local shell's cwd.
            let cwd = pane
                .shell
                .remote_cwd
                .as_ref()
                .or_else(|| pane.remote.as_ref().and(pane.shell.cwd.as_ref()))
                .and_then(|p| p.to_str())
                .filter(|p| p.starts_with('/'))
                .map(str::to_owned);
            let confirm = pane.remote.is_none() || cwd.is_none();
            let Some(bridge) = self.backend(cx) else {
                return;
            };
            let mut profile = remote.profile(&bridge);
            profile.default_path = cwd;
            let paths = paths.to_vec();
            if confirm {
                let detail = tf!(
                    "目标主机 {}，用户 {}，端口 {}，目录 {}。遇到同名文件时会询问。",
                    "Host: {}   User: {}   Port: {}   Folder: {}. You will be asked about existing files.",
                    profile.host,
                    profile.username.as_deref().unwrap_or(tr("SSH 默认用户")),
                    profile
                        .port
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| tr("SSH 默认端口").into()),
                    profile.default_path.as_deref().unwrap_or(tr("远端主目录"))
                );
                let answer = window.prompt(
                    gpui::PromptLevel::Info,
                    tr("确认 SSH 拖拽上传目标"),
                    Some(&detail),
                    &[tr("取消"), tr("上传")],
                    cx,
                );
                let main = window.window_handle().downcast::<Self>().unwrap();
                cx.spawn(async move |_, cx| {
                    if matches!(answer.await, Ok(1)) {
                        let _ = main.update(cx, |s, w, cx| s.upload_drop(profile, paths, w, cx));
                    }
                })
                .detach();
            } else {
                self.upload_drop(profile, paths, window, cx);
            }
        } else {
            let mut joined = paths
                .iter()
                .map(|p| core_model::shell_quote_str(&p.to_string_lossy()))
                .collect::<Vec<_>>()
                .join(" ");
            joined.push(' ');
            pane.session.paste(&joined);
        }
    }

    fn upload_drop(
        &mut self,
        profile: core_model::SftpProfile,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dir) = profile.default_path.as_deref()
            && let Some(idx) = self
                .files
                .iter()
                .position(|f| f.file.read(cx).matches_remote(&profile))
        {
            self.file_index = idx;
            self.files[idx].file.update(cx, |file, cx| {
                file.upload_to(paths, core_model::RemotePath::new(dir), cx)
            });
        } else {
            self.add_file_tab(window, cx);
            self.files[self.file_index].file.update(cx, |file, cx| {
                file.connect_and_upload(profile, None, paths, cx);
            });
        }
        self.show_files = true;
        self.focus_page(window, cx);
    }

    fn add_file_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bridge) = self.backend(cx) else {
            return;
        };
        let file = cx.new(|cx| MySftpApp::new(bridge, window, cx));
        self.attach_file(file, None, window, cx);
    }

    fn attach_file(
        &mut self,
        file: Entity<MySftpApp>,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ssh = cx.subscribe_in(
            &file,
            window,
            |s, _, event: &crate::app::OpenSshTerminal, w, cx| {
                s.action(
                    Action::Ssh(
                        event.0.clone(),
                        Arc::new(event.1.clone()),
                        Some(event.2.as_str().into()),
                        None,
                    ),
                    w,
                    cx,
                );
            },
        );
        let bookmarks = cx.subscribe(&file, |s, _, _: &crate::app::BookmarksChanged, cx| {
            if s.ssh_sidebar.is_some() {
                s.load_hosts(cx);
            }
        });
        let observer = cx.observe(&file, |s, _, cx| {
            if s.show_files {
                cx.notify()
            }
        });
        self.file_index = self.files.len();
        self.files.push(FileTab {
            file,
            name,
            _subscriptions: [ssh, bookmarks, observer],
        });
    }

    fn focus_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.operations {
            window.focus(&panel.input.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        self.tab_scroll.scroll_to_item(if self.show_files {
            self.file_index
        } else {
            self.active
        });
        if self.show_files {
            window.focus(
                &self.files[self.file_index].file.read(cx).focus_handle(cx),
                cx,
            );
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(action, Action::Settings) {
            if window.window_handle() == self.main_window {
                self.show_settings(cx);
            } else if !self.dismiss_settings(window, cx) {
                window.remove_window();
            }
            return;
        }
        if window.window_handle() != self.main_window {
            // Native appearance, split actions and checkpoints belong to the terminal window.
            self.commit_settings_field(cx);
            let main = self.main_window.downcast::<Self>().unwrap();
            cx.defer(move |cx| {
                let _ = main.update(cx, |s, w, cx| {
                    if matches!(
                        action,
                        Action::Tool(_) | Action::Split(_) | Action::Maximize | Action::CopyMode
                    ) {
                        w.activate_window();
                    }
                    s.action(action, w, cx)
                });
            });
            return;
        }
        self.commit_settings_field(cx);
        self.tab_menu = None;
        self.rename = None;
        self.error = None;
        self.search = None;
        self.marked.clear();
        self.tool = None;
        self.global_search = None;
        self.divider = None;
        let mut removed_profile = None;
        let changed = matches!(
            action,
            Action::Toggle
                | Action::Blur
                | Action::Zoom(_)
                | Action::ResetZoom
                | Action::Profile(_)
                | Action::NewProfile
                | Action::DeleteProfile(_)
                | Action::Scrollback(_)
                | Action::Scheme(_)
                | Action::Face(..)
                | Action::Cursor
                | Action::Blink
                | Action::SolidAnsi
                | Action::Strength(_)
                | Action::RemoveImage
                | Action::Mix(_)
                | Action::Fit
                | Action::SidebarRight(_)
                | Action::Restore
                | Action::DebugMode
        );
        match action {
            Action::Profile(index) => {
                let idx = index.min(self.prefs.profiles.len() - 1);
                self.prefs.selected = idx;
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.apply_profile(idx, &self.prefs);
                }
            }
            Action::NewProfile => {
                let idx = self.prefs.add_profile();
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.apply_profile(idx, &self.prefs);
                }
            }
            Action::DeleteProfile(idx) => {
                if self.prefs.remove_profile(idx) {
                    self.remap_profiles(idx);
                    for tab in &self.tabs {
                        tab.apply_history_limit(&self.prefs);
                    }
                    removed_profile = Some(idx);
                }
            }
            Action::Scrollback(dir) => {
                let steps = appearance::SCROLLBACK_STEPS;
                let cur = self.prefs.scrollback;
                let pos = steps
                    .iter()
                    .position(|&v| v >= cur)
                    .unwrap_or(steps.len() - 1);
                let next_pos =
                    (pos as isize + dir as isize).clamp(0, steps.len() as isize - 1) as usize;
                let new_val = steps[next_pos];
                self.prefs.scrollback = new_val;
                let sel_prof = self.prefs.selected;
                for tab in &self.tabs {
                    if tab.profile == sel_prof {
                        tab.apply_history_limit(&self.prefs);
                    }
                }
            }
            Action::Scheme(index) => self.prefs.scheme = index,
            Action::Font(alt) => {
                if self.mono_fonts.is_none() {
                    let fonts = window.text_system();
                    let list = self
                        .fonts
                        .iter()
                        .filter(|name| {
                            let face = fonts.resolve_font(&gpui::font((*name).clone()));
                            let wi = fonts
                                .advance(face, px(14.), 'i')
                                .map(|s| f32::from(s.width));
                            let ww = fonts
                                .advance(face, px(14.), 'W')
                                .map(|s| f32::from(s.width));
                            matches!((wi, ww), (Ok(a), Ok(b)) if (a - b).abs() < 0.5 && a > 0.)
                        })
                        .cloned()
                        .collect();
                    self.mono_fonts = Some(list);
                }
                if let Some(settings) = &mut self.settings {
                    settings.font = Some(alt);
                    settings.font_query.clear();
                    settings.editing_field = None;
                }
            }
            Action::Face(alt, ref name) => {
                if alt {
                    self.prefs.alternate = name.clone()
                } else {
                    self.prefs.font = name.clone()
                }
                if let Some(settings) = &mut self.settings {
                    settings.font = None;
                    settings.font_query.clear();
                }
            }
            Action::CopyMode => {
                self.copy_visual = None;
                if let Some(p) = self.current() {
                    let mut term = p.session.term.lock();
                    term.toggle_vi_mode();
                    if !term.mode().contains(TermMode::VI) {
                        term.selection = None;
                    }
                }
            }
            Action::PromptPrev | Action::PromptNext => {
                let prev = matches!(action, Action::PromptPrev);
                if let Some(p) = self.current() {
                    let mut term = p.session.term.lock();
                    let offset = term.grid().display_offset() as i32;
                    let anchor = if prev { -offset } else { -offset + 1 };
                    let target = if prev {
                        p.shell.prev_prompt(anchor)
                    } else {
                        p.shell.next_prompt(anchor)
                    };
                    if let Some(line) = target {
                        term.scroll_to_point(Point::new(
                            alacritty_terminal::index::Line(line),
                            Column(0),
                        ));
                    } else {
                        drop(term);
                        self.error = Some(
                            if prev {
                                tr("没有更早的提示符")
                            } else {
                                tr("没有更晚的提示符")
                            }
                            .into(),
                        );
                    }
                }
            }
            Action::SelectOutput => {
                if let Some(p) = self.current() {
                    let mut term = p.session.term.lock();
                    let around = term.grid().cursor.point.line.0;
                    let bottom = term.bottommost_line().0;
                    if let Some((start, end)) = p.shell.output_range(around, bottom)
                        && start >= term.topmost_line().0
                        && end <= bottom
                    {
                        let mut sel = Selection::new(
                            SelectionType::Lines,
                            Point::new(alacritty_terminal::index::Line(start), Column(0)),
                            Side::Left,
                        );
                        sel.update(
                            Point::new(alacritty_terminal::index::Line(end), term.last_column()),
                            Side::Right,
                        );
                        term.selection = Some(sel);
                        term.scroll_to_point(Point::new(
                            alacritty_terminal::index::Line(start),
                            Column(0),
                        ));
                    } else {
                        drop(term);
                        self.error = Some(tr("当前尚无可用的命令输出标记").into());
                    }
                }
            }
            Action::Cursor => self.prefs.cursor = (self.prefs.cursor + 1) % 4,
            Action::Blink => {
                self.reset_blink(cx);
                self.prefs.blink = !self.prefs.blink;
            }
            Action::SolidAnsi => self.prefs.solid_ansi = !self.prefs.solid_ansi,
            Action::Strength(d) => {
                self.prefs.blur_strength =
                    self.prefs.blur_strength.saturating_add_signed(d).min(100);
                self.prefs.blur = self.prefs.blur_strength > 0;
            }
            Action::Image => self.pick_image(cx),
            Action::RemoveImage => self.prefs.image = None,
            Action::Fit => self.prefs.fit = (self.prefs.fit + 1) % 3,
            Action::Mix(d) => {
                self.prefs.opacity = self.prefs.opacity.saturating_add_signed(d).min(100)
            }
            Action::Restore => self.toggle_restore(),
            Action::DebugMode => {
                self.prefs.debug_mode = !self.prefs.debug_mode;
                self.sync_debug_monitor(window, cx);
                tracing::info!(
                    target: "app_gpui",
                    enabled = self.prefs.debug_mode,
                    "debug mode toggled"
                );
            }
            Action::CycleTab(next) => return self.cycle_tab(next, window, cx),
            Action::CyclePane(next) => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    let count = tab.panes.len();
                    tab.active = (tab.active + if next { 1 } else { count - 1 }) % count;
                    self.maximized = false;
                }
            }
            Action::ClearScreen => {
                if let Some(pane) = self.current() {
                    pane.session.input("\x0c".into());
                }
                cx.notify();
                return;
            }
            Action::EditPaste => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|c| c.text())
                    .unwrap_or_default();
                self.start_paste_edit(text);
                cx.notify();
                return;
            }
            Action::NamedLayouts => return self.named_layouts(window, cx),
            Action::Broadcast => return self.broadcast_panel(window, cx),
            Action::Tmux => return self.tmux_panel(None, window, cx),
            Action::EditLocation => {
                if self.show_files
                    && let Some(tab) = self.files.get(self.file_index)
                {
                    tab.file
                        .update(cx, |file, cx| file.edit_location(window, cx));
                }
                // The address editor owns focus until it is submitted or dismissed.
                return;
            }
            Action::Bookmarks => {
                if self.files.is_empty() {
                    self.add_file_tab(window, cx);
                }
                if let Some(tab) = self.files.get(self.file_index) {
                    if self.show_files || !tab.file.read(cx).has_overlay() {
                        tab.file.update(cx, |file, cx| file.toggle_bookmarks(cx));
                    }
                    self.show_files = true;
                }
            }
            Action::Maximize => {
                self.maximized = !self.maximized;
                self.show_files = false;
            }
            Action::Tool(tool) => {
                self.start_tool(tool, cx);
            }
            Action::Sidebar => {
                if self.ssh_sidebar.take().is_none() {
                    self.load_hosts(cx);
                }
                cx.notify();
                return;
            }
            Action::SidebarRight(right) => self.prefs.ssh_sidebar_right = right,
            Action::RemoteFiles => {
                if let Some(p) = self.current()
                    && let Some(remote) = p.active_remote().cloned()
                {
                    let dir = p
                        .active_remote_cwd()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "/".into());
                    tracing::info!(target: "app_gpui", host = %remote.host, path = %dir, "opening remote path in file browser");
                    let Some(bridge) = self.backend(cx) else {
                        return;
                    };
                    let mut profile = remote.profile(&bridge);
                    profile.default_path = Some(dir);
                    self.add_file_tab(window, cx);
                    self.files[self.file_index]
                        .file
                        .update(cx, |file, cx| file.connect_profile(profile, cx));
                    self.show_files = true;
                } else {
                    self.error = Some(tr("请先从 SFTP 标签打开或手动运行 SSH").into())
                }
            }
            Action::Settings => unreachable!("handled before workspace actions"),
            Action::Progress => {
                if self.activity.take().is_none() {
                    let Some(bridge) = self.backend(cx) else {
                        return;
                    };
                    let panel = cx.new(|cx| Activity::new(bridge, cx));
                    cx.subscribe(&panel, |s, _, _: &HideActivity, cx| {
                        s.activity = None;
                        cx.notify();
                    })
                    .detach();
                    self.activity = Some(panel);
                }
                cx.notify();
                return;
            }
            Action::Files => {
                if self.files.is_empty() {
                    self.add_file_tab(window, cx);
                }
                self.show_files = !self.show_files && !self.files.is_empty();
                if !self.show_files && self.tabs.is_empty() {
                    self.action(Action::Tab, window, cx);
                    return;
                }
            }
            Action::Tab if self.show_files => self.add_file_tab(window, cx),
            Action::Select(n) if self.show_files => {
                if n < self.files.len() {
                    self.file_index = n;
                }
            }
            Action::Close if self.show_files => {
                self.files.remove(self.file_index);
                self.file_index = self.file_index.min(self.files.len().saturating_sub(1));
                self.show_files = !self.files.is_empty();
                if !self.show_files && self.tabs.is_empty() {
                    self.action(Action::Tab, window, cx);
                    return;
                }
            }
            Action::Find => self.search = Some(input::SearchState::default()),
            Action::Tab | Action::Restart(_) | Action::Ssh(..) | Action::Split(_) => {
                // Set the effective tab profile before the parser consumes any output.
                if matches!(action, Action::Ssh(..)) {
                    self.prefs.selected = self.prefs.remote_default_index();
                }
                match self.open_pane(&action, None, cx) {
                    Ok(pane) => {
                        tracing::debug!(target: "app_gpui::terminal", pane_id = pane.id, title = %pane.title, "opened terminal pane");
                        self.maximized = false;
                        self.show_files = false;
                        if let Action::Split(stacked) = action
                            && !self.tabs.is_empty()
                        {
                            let tab = &mut self.tabs[self.active];
                            tab.layout.split(tab.active, tab.panes.len(), stacked);
                            tab.active = tab.panes.len();
                            tab.panes.push(pane);
                        } else {
                            self.active = self.tabs.len();
                            self.tabs.push(Tab {
                                name: None,
                                panes: vec![pane],
                                active: 0,
                                layout: Layout::Pane(0),
                                profile: self.prefs.selected,
                            });
                        }
                    }
                    Err(e) => {
                        tracing::error!(target: "app_gpui::terminal", "shell launch failed: {e}");
                        self.error =
                            Some(tf!("Shell 启动失败 · {e}", "Could not start shell · {e}"));
                    }
                }
            }
            Action::Select(n) => {
                if n < self.tabs.len() {
                    self.maximized = false;
                    self.active = n;
                }
            }
            Action::Close => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    self.maximized = false;
                    let removed = tab.panes.remove(tab.active);
                    tracing::debug!(target: "app_gpui::terminal", pane_id = removed.id, title = %removed.title, "closed terminal pane");
                    removed.session.close();
                    tab.layout = tab
                        .layout
                        .clone()
                        .remove(tab.active)
                        .unwrap_or(Layout::Pane(0));
                    if tab.panes.is_empty() {
                        self.tabs.remove(self.active);
                        self.active = self.active.min(self.tabs.len().saturating_sub(1));
                    } else {
                        tab.active = tab.active.min(tab.panes.len() - 1);
                    }
                }
                if self.tabs.is_empty() {
                    self.checkpoint(window);
                    if !self.files.is_empty() {
                        self.show_files = true;
                        self.focus_page(window, cx);
                        return;
                    }
                    window.remove_window();
                    return;
                }
            }
            Action::Toggle => {
                if self.prefs.transparency == 0 {
                    self.prefs.transparency = if self.prefs.scheme == theme::ITERM {
                        5
                    } else {
                        22
                    };
                    self.prefs.opaque = false;
                } else {
                    self.prefs.opaque = !self.prefs.opaque;
                }
            }
            Action::Blur => {
                self.prefs.blur = !self.prefs.blur;
                if self.prefs.blur_strength == 0 {
                    self.prefs.blur_strength = 80;
                }
            }
            Action::Zoom(d) => {
                self.prefs.font_size = self.prefs.font_size.saturating_add_signed(d).clamp(10, 32)
            }
            Action::ResetZoom => {
                self.prefs.font_size = if self.prefs.scheme == theme::ITERM {
                    12
                } else {
                    15
                }
            }
        }
        if let Some(tab) = self.tabs.get(self.active) {
            self.prefs.selected = tab.profile
        }
        self.prefs.apply(window);
        if changed {
            self.save(cx, removed_profile);
        }
        self.checkpoint(window);
        self.focus_page(window, cx);
    }

    fn button<L: Into<gpui::SharedString>>(
        &self,
        id: &'static str,
        label: L,
        active: bool,
        action: Action,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<L> {
        let label = label.into();
        let icon_only = matches!(
            id,
            "new" | "ssh-sidebar" | "prof-add" | "integrate" | "remote-files"
        ) || (id == "progress" && self.debug.is_some());
        let shortcut_id = match id {
            "new" => "tab",
            "ssh-sidebar" => "sidebar",
            "remote-files" => "remote_files",
            _ => id,
        };
        let icon = match id {
            "ssh-sidebar" => Some(Icon::Server),
            "remote-files" => Some(Icon::Folder),
            "progress" => Some(Icon::Transfer),
            "integrate" => Some(Icon::Link),
            "new" | "prof-add" => Some(Icon::Plus),
            _ => None,
        };
        div()
            .id(id)
            .group("workspace-tool")
            .flex_none()
            .gap(px(5.))
            .px(px(8.))
            .h(px(26.))
            .when(icon_only, |d| {
                d.px(px(0.))
                    .w(px(28.))
                    .justify_center()
                    .tooltip(tabs::hint(self.prefs.shortcuts.hint(shortcut_id, &label)))
            })
            .flex()
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(if active {
                theme::accent_cyan()
            } else {
                theme::text_secondary()
            })
            .when(active, |d| d.bg(theme::bg_selected()))
            .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
            .active(|d| d.opacity(0.78))
            .when_some(icon, |d, icon| {
                d.child(
                    icon.view(if icon_only { 17. } else { 15. })
                        .when(active, |i| i.text_color(theme::accent_cyan()))
                        .group_hover("workspace-tool", |i| i.text_color(theme::accent_cyan())),
                )
            })
            .when(!icon_only && id == "progress", |d| {
                d.tooltip(tabs::hint(self.prefs.shortcuts.hint("progress", &label)))
            })
            .when(!icon_only, |d| d.child(label))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    s.action(action.clone(), w, cx)
                }),
            )
    }

    fn set_slider(&mut self, x: Pixels, _window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.transparency =
            (((x - self.slider.left()) / self.slider.size.width).clamp(0., 1.) * 100.).round()
                as u8;
        self.prefs.opaque = false;
        let _ = self
            .main_window
            .update(cx, |_, main, _| self.prefs.apply(main));
        cx.notify();
    }

    fn workspace_switch(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Debug counters share this strip. Keep space for the active tab and window drag area.
        let compact = self.debug.is_some();
        let mut modes = div()
            .flex_none()
            .flex()
            .items_center()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(theme::bg_base());
        for (files, id, icon, title) in [
            (false, "terminal", Icon::Terminal, tr("终端")),
            (true, "files", Icon::Folder, tr("文件传输")),
        ] {
            let selected = files == self.show_files;
            modes = modes.child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(25.))
                    .px(px(if compact { 8. } else { 10. }))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .when(selected, |d| {
                        d.bg(theme::bg_active()).text_color(theme::text_primary())
                    })
                    .when(!selected, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, _, w, cx| {
                                    cx.stop_propagation();
                                    s.action(Action::Files, w, cx);
                                }),
                            )
                    })
                    .child(
                        icon.view(15.)
                            .when(selected, |i| i.text_color(theme::accent_cyan())),
                    )
                    .when(!selected, |d| {
                        d.tooltip(tabs::hint(self.prefs.shortcuts.hint("files", title)))
                    })
                    .when(selected && compact, |d| d.tooltip(tabs::hint(title)))
                    .when(!compact, |d| d.child(title)),
            );
        }
        modes
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .h(px(38.))
            .pl(px(78.))
            .pr(px(10.))
            .gap(px(5.))
            .flex_none()
            .flex()
            .items_center()
            .bg(theme::bg_sidebar())
            .border_b_1()
            .border_color(theme::border())
            .text_size(px(13.))
            .child(self.button(
                "ssh-sidebar",
                tf!("SSH 侧栏", "SSH sidebar"),
                self.ssh_sidebar.is_some(),
                Action::Sidebar,
                cx,
            ))
            .child(self.tab_strip(cx))
            .child(self.button("new", tr("新建标签"), false, Action::Tab, cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(8.))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move()),
            )
            .when(
                !self.show_files && self.current().is_some_and(|p| p.active_remote().is_some()),
                |d| {
                    d.child(self.button(
                        "integrate",
                        tr("目录联动"),
                        false,
                        Action::Tool(tools::Tool::Integrate),
                        cx,
                    ))
                    .child(self.button(
                        "remote-files",
                        tr("当前目录"),
                        false,
                        Action::RemoteFiles,
                        cx,
                    ))
                },
            )
            .when(!self.show_files, |d| d.child(self.mcp_badge(cx)))
            .when(self.bridge.get().is_some(), |d| {
                d.child(self.button(
                    "progress",
                    tr("传输进度"),
                    self.activity.is_some(),
                    Action::Progress,
                    cx,
                ))
            })
            .child(self.workspace_switch(cx))
            .when_some(self.debug.as_ref(), |d, debug| {
                d.child(crate::debug::toolbar_pill(debug, cx))
            })
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::activate(self.prefs.scheme);
        self.sync_blink(window, cx);
        if std::mem::take(&mut self.cwd_changed) {
            self.checkpoint(window);
        }
        let debug_probe = self.debug.as_ref().map(|debug| {
            let mon = debug.read(cx);
            let tracker = mon.tracker();
            let runtime = mon.runtime();
            let vsync_probe = mon.vsync_probe();
            let panes = self.tabs.iter().map(|t| t.panes.len()).sum();
            let mounts = self
                .bridge
                .get()
                .map(|b| b.mounted_folders_snapshot().len())
                .unwrap_or(0);
            let vp = window.viewport_size();
            *runtime.lock().unwrap_or_else(|e| e.into_inner()) = crate::debug::RuntimeStats {
                tabs: self.tabs.len(),
                panes,
                file_tabs: self.files.len(),
                mounts,
                viewport_w: f32::from(vp.width).round().max(0.0) as u32,
                viewport_h: f32::from(vp.height).round().max(0.0) as u32,
                scale_factor: window.scale_factor(),
            };
            tracker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .begin_render();
            (tracker, vsync_probe)
        });
        let mut root = div()
            .id("workspace")
            .on_action(cx.listener(|s, _: &settings::NamedLayouts, w, cx| s.named_layouts(w, cx)))
            .on_action(cx.listener(|s, _: &settings::Broadcast, w, cx| s.broadcast_panel(w, cx)))
            .on_action(cx.listener(|s, _: &settings::Tmux, w, cx| s.tmux_panel(None, w, cx)))
            .relative()
            .on_action(
                cx.listener(|s, _: &settings::ShowSettings, w, cx| {
                    s.action(Action::Settings, w, cx)
                }),
            )
            .on_action(
                cx.listener(|s, _: &settings::ShowStatusBar, _, cx| s.open_status_settings(cx)),
            )
            .on_action(cx.listener(|s, _: &settings::ToggleDebugMode, w, cx| {
                s.action(Action::DebugMode, w, cx)
            }))
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .font_family(".SystemUIFont")
            .text_color(theme::text_primary())
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|s, e: &gpui::MouseMoveEvent, _, cx| {
                if let Some(divider) = &s.divider {
                    if e.pressed_button == Some(MouseButton::Left) {
                        s.tabs[s.active].layout.resize(divider, e.position);
                        cx.notify();
                    } else {
                        s.divider = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, w, _| {
                    if s.divider.take().is_some() {
                        s.checkpoint(w);
                    }
                }),
            )
            .child(self.toolbar(cx));
        let mut body = div().flex().flex_1().min_h_0().overflow_hidden();
        if let Some(hosts) = &self.ssh_sidebar {
            body = body
                .when(self.prefs.ssh_sidebar_right, |d| d.flex_row_reverse())
                .child(self.host_list(hosts, cx));
        }
        body = if self.show_files {
            body.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .child(self.files[self.file_index].file.clone()),
            )
        } else {
            body.child(self.terminal_view(window, cx))
        };
        root = root.child(body);
        let file_overlay = self.show_files
            && self
                .files
                .get(self.file_index)
                .is_some_and(|f| f.file.read(cx).has_overlay());
        if let Some(panel) = &self.activity
            && !file_overlay
        {
            root = root.child(panel.clone());
        }
        if let Some(tool) = self.tool {
            root = root.child(self.tool_view(tool, cx));
        }
        if let Some(debug) = &self.debug
            && debug.read(cx).is_expanded()
        {
            root = root.child(debug.clone());
        }
        if let Some((tracker, vsync_probe)) = debug_probe {
            root = root.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        tracker
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .end_paint();
                        if vsync_probe {
                            w.refresh();
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size(px(0.)),
            );
        }
        if let Some((i, x)) = self.tab_menu {
            root = root.child(self.tab_menu_view(i, x, cx));
        }
        if let Some(panel) = &self.operations {
            root = root.child(self.operations_view(panel, cx));
        }
        root
    }
}

impl Workspace {
    fn terminal_view(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sidebar = if self.ssh_sidebar.is_some() {
            px(sidebar::WIDTH)
        } else {
            px(0.)
        };
        let left = if self.prefs.ssh_sidebar_right {
            px(0.)
        } else {
            sidebar
        };
        use status::Item;
        let options = &self.prefs.status;
        let width = window.viewport_size().width - sidebar;
        let mut root = div().flex().flex_col().min_w_0().min_h_0().flex_1();
        let mut panes = div()
            .flex_1()
            .relative()
            .overflow_hidden()
            .min_h_0()
            .bg(self.prefs.background());
        if let Some(path) = &self.prefs.image {
            let fit = match self.prefs.fit {
                1 => gpui::ObjectFit::Contain,
                2 => gpui::ObjectFit::Fill,
                _ => gpui::ObjectFit::Cover,
            };
            panes = panes.child(
                gpui::img(path.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(fit)
                    .opacity(self.prefs.opacity as f32 / 100.),
            );
        }
        if let Some(tab) = self.tabs.get(self.active) {
            let area = Bounds::new(
                gpui::point(left, px(38.)),
                gpui::size(
                    width,
                    window.viewport_size().height - px(38. + options.height()),
                ),
            );
            let (mut rects, mut bars) = (Vec::new(), Vec::new());
            if self.maximized {
                rects.push((tab.active, area));
            } else {
                tab.layout
                    .arrange(area, &mut Vec::new(), &mut rects, &mut bars);
            }
            for (i, b) in rects {
                let view = cx.entity();
                let focused = i == tab.active;
                let pane = div()
                    .id(("pane", i))
                    .absolute()
                    .left(b.left() - left)
                    .top(b.top() - px(38.))
                    .w(b.size.width)
                    .h(b.size.height)
                    .overflow_hidden()
                    .p(px(10.))
                    .cursor_text()
                    .when(
                        self.hovered_link
                            .as_ref()
                            .is_some_and(|(pid, _)| *pid == tab.panes[i].id),
                        |d| d.cursor_pointer(),
                    )
                    .drag_over::<gpui::ExternalPaths>(|s, _, _, _| {
                        s.bg(theme::tint(theme::accent_green(), 0.12))
                            .border_color(theme::accent_green())
                    })
                    .on_drop(cx.listener(move |s, paths: &gpui::ExternalPaths, w, cx| {
                        s.drop_files_on_pane(i, paths.paths(), w, cx);
                    }))
                    .when(tab.panes.len() > 1 && !self.maximized, |d| {
                        // Keep the PTY grid and mouse coordinates fixed when focus changes.
                        // The inner keyline separates the accent from a transparent background.
                        d.rounded(px(5.))
                            .border_1()
                            .border_color(theme::border())
                            .when(focused, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(theme::accent_cyan())
                                        .child(
                                            div()
                                                .size_full()
                                                .rounded(px(3.))
                                                .border_1()
                                                .border_color(theme::bg_base()),
                                        ),
                                )
                            })
                            .when(!focused, |d| d.bg(theme::tint(theme::bg_surface(), 0.28)))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e, w, cx| s.select(i, e, w, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e, w, cx| s.select(i, e, w, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |s, e, w, cx| s.select(i, e, w, cx)),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |s, e, _, _| s.release(i, e)),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(move |s, e, _, _| s.release(i, e)),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |s, e, _, _| s.release(i, e)),
                    )
                    .on_mouse_move(cx.listener(move |s, e, _, cx| s.drag(i, e, cx)))
                    .on_scroll(cx.listener(move |s, e, _, cx| s.scroll(i, e, cx)))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, w, cx| {
                                view.update(cx, |s, cx| {
                                    let debug_search = s.debug_search_focused(w, cx);
                                    if focused
                                        && !debug_search
                                        && s.rename.is_none()
                                        && s.operations.is_none()
                                    {
                                        w.handle_input(
                                            &s.focus,
                                            ElementInputHandler::new(bounds, cx.entity()),
                                            cx,
                                        );
                                    }
                                    let hover_link = s
                                        .hovered_link
                                        .as_ref()
                                        .filter(|(pid, _)| *pid == s.tabs[s.active].panes[i].id)
                                        .map(|(_, l)| (l.start, l.end));
                                    let input_focus = focused && s.terminal_focused(w, cx);
                                    let pane = &mut s.tabs[s.active].panes[i];
                                    pane.draw(
                                        bounds,
                                        &s.prefs,
                                        !s.blink.off,
                                        input_focus && !pane.exited,
                                        if s.search.is_some()
                                            || s.tool.is_some()
                                            || s.rename.is_some()
                                        {
                                            ""
                                        } else {
                                            &s.marked
                                        },
                                        hover_link,
                                        w,
                                        cx,
                                    );
                                });
                            },
                        )
                        .size_full(),
                    );
                panes = panes.child(pane);
            }
            for (n, divider) in bars.into_iter().enumerate() {
                let b = divider.bar;
                panes = panes.child(
                    div()
                        .id(("divider", n))
                        .absolute()
                        .left(b.left() - left)
                        .top(b.top() - px(38.))
                        .w(b.size.width)
                        .h(b.size.height)
                        .occlude()
                        .when(divider.stacked, |d| d.cursor_row_resize())
                        .when(!divider.stacked, |d| d.cursor_col_resize())
                        .hover(|d| d.bg(theme::tint(theme::text_secondary(), 0.28)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, _, cx| {
                                s.divider = Some(divider.clone());
                                cx.stop_propagation();
                            }),
                        ),
                );
            }
        }
        root = root.child(panes);
        let mut status = div()
            .id("terminal-footer")
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, _, cx| s.open_status_settings(cx)),
            )
            .h(px(options.height()))
            .flex_none()
            .px(px(12.))
            .flex()
            .gap(px(8.))
            .items_center()
            .whitespace_nowrap()
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::bg_sidebar())
            .text_size(px(12.))
            .text_color(theme::text_secondary());
        let in_copy_mode = self
            .current()
            .is_some_and(|p| p.session.term.lock().mode().contains(TermMode::VI));
        if let Some(search) = &self.search {
            let count_txt = if search.invalid_regex {
                tr("正则无效").to_owned()
            } else if search.query.is_empty() {
                String::new()
            } else {
                tf!("{} 项", "{} items", search.match_count)
            };
            status = status
                .child(Icon::Search.view(14.).text_color(theme::accent_cyan()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_start()
                        .text_color(theme::text_primary())
                        .child(format!("{}{}▏", search.query, self.marked)),
                )
                .child(self.search_options(Some(search), cx))
                .when(!count_txt.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_color(if search.invalid_regex {
                                theme::accent_red()
                            } else {
                                theme::text_secondary()
                            })
                            .child(count_txt),
                    )
                });
        } else if let Some(hint) = self.error.clone() {
            status = status.child(
                div()
                    .id("status-message")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .tooltip(tabs::hint(hint.clone()))
                    .text_color(theme::text_primary())
                    .child(hint),
            );
        } else if let Some(p) = self.current() {
            let remote = p.active_remote();
            let host = remote.map_or_else(|| tr("本地").to_owned(), |r| r.host.clone());
            let path = p
                .active_remote_cwd()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            let detail = match remote {
                Some(r) => {
                    let user = r
                        .username
                        .as_ref()
                        .map(|u| format!("{u}@"))
                        .unwrap_or_default();
                    let port = r.port.map(|v| format!(":{v}")).unwrap_or_default();
                    format!("SSH  ·  {user}{host}{port}")
                }
                None => tr("本地终端").into(),
            };
            status = status
                .when(options.shows(Item::Host), |d| {
                    d.child(
                        div()
                            .id("status-host")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .flex_none()
                            .tooltip(tabs::hint(detail))
                            .child(theme::dot(!p.exited).flex_none())
                            .when(remote.is_some(), |d| d.child(Icon::Server.view(14.)))
                            .child(
                                div()
                                    .max_w(px(if width < px(850.) { 104. } else { 165. }))
                                    .truncate()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .child(host),
                            ),
                    )
                })
                .when(in_copy_mode || self.maximized, |d| {
                    d.child(div().flex_none().text_color(theme::accent_amber()).child(
                        if in_copy_mode {
                            tr("复制模式")
                        } else {
                            tr("分屏已放大")
                        },
                    ))
                })
                .child(
                    div()
                        .id("status-path")
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(options.shows(Item::Path) && !path.is_empty(), |d| {
                            d.pl(px(8.))
                                .border_l_1()
                                .border_color(theme::border())
                                .tooltip(tabs::hint(path.clone()))
                                .child(Icon::Folder.view(14.).text_color(theme::text_muted()))
                        })
                        .when(options.shows(Item::Path), |d| {
                            d.child(div().min_w_0().truncate().text_ellipsis_start().child(path))
                        }),
                );
            if p.exited {
                status = status.child(
                    div()
                        .flex_none()
                        .text_color(theme::accent_amber())
                        .child(tr("Shell 已退出")),
                );
            } else if options.shows(Item::Command) && p.shell.busy {
                status = status.child(
                    div()
                        .flex_none()
                        .text_color(theme::accent_green())
                        .child(tr("运行中")),
                );
            } else if let Some(code) = p
                .shell
                .status
                .filter(|c| options.shows(Item::Command) && *c != 0)
            {
                status = status.child(
                    div()
                        .flex_none()
                        .text_color(theme::accent_red())
                        .child(tf!("退出码 {code}", "Exit {code}")),
                );
            }
        }
        let show_font = options.shows(Item::Font)
            && self.search.is_none()
            && self.error.is_none()
            && (width >= px(1220.) || options.metrics().count() <= 2);
        if options.metrics().next().is_some()
            && let Some(p) = self.current().filter(|p| !p.exited)
        {
            status = status.child(self.charts(p, width - px(if show_font { 115. } else { 0. })));
        }
        if show_font {
            status = status.child(
                div()
                    .id("status-font")
                    .tooltip(tabs::hint(tr("字号与编码")))
                    .flex_none()
                    .pl(px(10.))
                    .border_l_1()
                    .border_color(theme::border())
                    .text_color(theme::text_muted())
                    .child(format!("{} pt  ·  UTF-8", self.prefs.font_size)),
            );
        }
        root.child(
            status.child(
                div()
                    .id("customize-footer")
                    .group("footer-tool")
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(21.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::bg_selected()))
                    .tooltip(tabs::hint(tr("自定义状态栏…")))
                    .child(
                        Icon::Sliders
                            .view(14.)
                            .group_hover("footer-tool", |i| i.text_color(theme::accent_cyan())),
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.open_status_settings(cx))),
            ),
        )
    }
}

fn resolve_ssh_remote(parsed: &shell::ParsedSsh, bridge: Option<&BackendBridge>) -> Remote {
    if let Some(b) = bridge {
        let bookmarks = b.list_bookmarks();
        if let Some(bm) = bookmarks.iter().find(|p| {
            p.protocol == core_model::ProtocolKind::Sftp
                && p.host.eq_ignore_ascii_case(&parsed.host)
                && p.port == parsed.port
                && p.username == parsed.user
                && (parsed.proxy_jump.is_none() || parsed.proxy_jump == p.proxy_jump)
        }) {
            return Remote::from_profile(bm);
        }
        let hosts = b.discover_ssh_config_hosts();
        if let Some(h) = hosts
            .iter()
            .find(|h| h.alias.eq_ignore_ascii_case(&parsed.host))
        {
            return Remote {
                id: uuid::Uuid::new_v4(),
                tmux: None,
                key_only: false,
                host: h.alias.clone(),
                username: parsed.user.clone().or_else(|| h.user.clone()),
                port: parsed.port.or(h.port),
                nickname: h.alias.clone(),
                proxy_jump: parsed.proxy_jump.clone(),
            };
        }
    }
    Remote {
        id: uuid::Uuid::new_v4(),
        tmux: None,
        key_only: false,
        host: parsed.host.clone(),
        username: parsed.user.clone(),
        port: parsed.port,
        nickname: parsed.host.clone(),
        proxy_jump: parsed.proxy_jump.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::WindowBackgroundAppearance;
    #[test]
    fn manual_ssh_jump_survives_switching_to_files() {
        let jump = "user@edge:2222,mid:2201";
        for option in ["-J ", "-J", "-o ProxyJump=", "-oproxyjump="] {
            let parsed =
                shell::parse_ssh_command(&format!("ssh {option}{jump} -p 2022 lab")).unwrap();
            let remote = resolve_ssh_remote(&parsed, None);
            assert_eq!(remote.host, "lab");
            assert_eq!(remote.port, Some(2022));
            assert_eq!(remote.proxy_jump.as_deref(), Some(jump));
        }
    }

    #[test]
    fn transparent_window_and_opaque_toggle() {
        let mut p = Preferences::default();
        assert_eq!(p.appearance(), WindowBackgroundAppearance::Transparent);
        assert!((p.background().a - 0.95).abs() < 0.005);
        p.transparency = 22;
        assert!((p.background().a - 0.78).abs() < 0.005);
        p.blur = true;
        assert_eq!(p.appearance(), WindowBackgroundAppearance::Blurred);
        p.opaque = true;
        assert_eq!(p.appearance(), WindowBackgroundAppearance::Opaque);
        assert_eq!(p.background().a, 1.);
        p.opaque = false;
        p.transparency = 100;
        assert_eq!(p.background().a, 0.);
    }
}
