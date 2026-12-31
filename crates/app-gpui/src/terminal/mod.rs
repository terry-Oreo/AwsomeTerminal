mod accessibility;
mod appearance;
pub(crate) mod askpass;
mod blink;
mod chrome;
mod closing;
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
mod menu;
mod navigation;
mod paint;
mod resources;
mod session;
mod settings;
mod shortcuts;
mod status;

use crate::activity::{Activity, HideActivity};
pub use menu::install_menu;
use settings::Settings;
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

// Canvas coordinates and scrollbar drags share this inset.
const PANE_INSET_Y: f32 = 12.;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Preferences {
    pub language: crate::i18n::Language,
    ui_appearance: theme::UiAppearance,
    settings_page: settings::Page,
    profiles: Vec<Look>,
    #[serde(default)]
    themed_profiles: bool,
    // A tab may transiently switch profiles during SSH or path matching.
    // Neither choice is the default for the next tab.
    local_default: usize,
    remote_default: usize,
    selected: usize,
    #[serde(flatten)]
    shortcuts: Shortcuts,
    status: status::Status,
    ssh_sidebar_right: bool,
    pub restore: bool,
    confirm_unknown: bool,
    pub debug_mode: bool,
    mcp_enabled: bool,
    // None is global. An empty map must never grant access to a new session.
    mcp_tabs: Option<std::collections::BTreeMap<uuid::Uuid, Vec<uuid::Uuid>>>,
}

type EventOwner = std::rc::Rc<std::cell::RefCell<Option<gpui::WeakEntity<Workspace>>>>;

struct Pane {
    event_owner: EventOwner,
    id: usize,
    session: Session,
    mcp_id: uuid::Uuid,
    shell: shell::ShellState,
    remote: Option<Remote>,
    inferred_remote: Option<Remote>,
    profile_route: appearance::ProfileRoute,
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
    // Rotate at each transition, even when several shell markers are delivered
    // in one frame. A grant for a local prompt must not follow it into SSH.
    fn set_inferred_remote(&mut self, remote: Option<Remote>) {
        if self.remote.is_none() {
            let endpoint = |r: &Remote| (r.host.clone(), r.username.clone(), r.port);
            if self.inferred_remote.as_ref().map(endpoint) != remote.as_ref().map(endpoint) {
                self.mcp_id = uuid::Uuid::new_v4();
            }
            self.inferred_remote = remote;
        }
    }

    pub(super) fn active_remote_cwd(&self) -> Option<&PathBuf> {
        // Manual ssh may leave the local shell's last directory in cwd.
        // Never show or send that path as the remote working directory.
        if self.inferred_remote.is_some() && self.remote.is_none() {
            self.shell.remote_cwd.as_ref()
        } else {
            self.shell.remote_cwd.as_ref().or(self.shell.cwd.as_ref())
        }
    }
}

struct Tab {
    mcp_id: uuid::Uuid,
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
    tab_menu: Option<tabs::TabMenu>,
    picker: Option<tabs::Picker>,
    tab_picker_scroll: gpui::ScrollHandle,
    tab_scroll: gpui::ScrollHandle,
    rename: Option<tabs::Rename>,
    file_index: usize,
    activity: Option<Entity<Activity>>,
    transfer_count: (usize, usize),
    activity_return_focus: Option<FocusHandle>,
    debug: Option<Entity<crate::debug::DebugMonitor>>,
    settings: Option<Settings>,
    operations: Option<operations::Panel>,
    main_window: gpui::AnyWindowHandle,
    settings_window: Option<gpui::AnyWindowHandle>,
    settings_marked: String,
    show_files: bool,
    mcp_open: bool,
    mcp_expanded: Option<uuid::Uuid>,
    ssh_sidebar: Option<sidebar::Hosts>,
    monitor: resources::Monitor,
    prefs: Preferences,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    marked: String,
    search: Option<input::SearchState>,
    error: Option<String>,
    terminal_error: Option<String>,
    copied: Option<gpui::Task<()>>,
    sliding: bool,
    navigation: navigation::Navigation,
    divider: Option<Divider>,
    maximized: bool,
    blink: blink::Blink,
    hits: Vec<tools::Hit>,
    global_search: Option<Arc<()>>,
    global_page: tools::SearchPage,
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
    System(fn() -> Box<dyn gpui::Action>),
    Menu(fn() -> Box<dyn gpui::Action>),
    Edit(&'static str),
    Scroll(alacritty_terminal::grid::Scroll),
    ResourceInfo,
    ResourceValues,
    File(crate::app::FileCommand),
    Transfer(crate::activity::TransferCommand),
    Host(sidebar::HostCommand),
    Debug(crate::debug::DebugCommand),
    Operation(operations::OperationCommand),
    Options(settings::OptionCommand),
    Panel(shortcuts::Panel),
    Ssh(
        Vec<String>,
        Arc<core_model::SftpProfile>,
        Option<PathBuf>,
        Option<String>,
    ),
    Restart(Option<PathBuf>),
    Profile(usize),
    NewProfile,
    DeleteProfile,
    UndoDeleteProfile,
    PinProfile,
    Scrollback(i8),
    Scheme(usize),
    Font(bool),
    Face(bool, String),
    Cursor,
    Blink,
    SolidAnsi,
    Strength(i8),
    Transparency(i8),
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
    ReorderTab(bool),
    TabMenu,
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
    ConfirmedClose,
    ProtectUnknown,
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
        Self::install_close_guard(window, cx);
        let fonts = window.text_system().all_font_names();
        theme::init_mono_font(&fonts);
        prefs.resolve_fonts(&fonts);
        let mut this = Self {
            bridge,
            prefs,
            focus: cx.focus_handle(),
            files: Vec::new(),
            tab_menu: None,
            picker: None,
            tab_picker_scroll: gpui::ScrollHandle::new(),
            tab_scroll: gpui::ScrollHandle::new(),
            rename: None,
            file_index: 0,
            activity: None,
            transfer_count: (0, 0),
            activity_return_focus: None,
            debug: None,
            settings: None,
            operations: None,
            main_window: window.window_handle(),
            settings_window: None,
            settings_marked: String::new(),
            show_files: false,
            mcp_open: false,
            mcp_expanded: None,
            ssh_sidebar: None,
            monitor: resources::Monitor::default(),
            tabs: vec![],
            active: 0,
            next_id: 0,
            marked: String::new(),
            search: None,
            error: None,
            terminal_error: None,
            copied: None,
            sliding: false,
            navigation: Default::default(),
            divider: None,
            maximized: false,
            blink: blink::Blink::default(),
            hits: vec![],
            global_search: None,
            global_page: Default::default(),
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
        this.init_mcp(cx);
        this.prefs.apply(window);
        cx.observe_window_appearance(window, |s, w, cx| {
            theme::refresh_display_preferences();
            s.prefs.apply(w);
            cx.notify();
        })
        .detach();
        this.sync_debug_monitor(window, cx);
        Self::start_monitor(cx);
        cx.observe_window_bounds(window, |s, w, cx| {
            s.checkpoint(w);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |s, w, cx| {
            if w.is_window_active() {
                s.track_mcp_window(cx);
                theme::refresh_display_preferences();
                s.prefs.apply(w);
            }
            s.reset_blink(cx);
        })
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
        profile: usize,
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
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("shell")
                    .to_owned()
            });
        let initial_title = title.clone();
        let scrollback = self.prefs.profiles[profile].scrollback;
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
                    let previous_id = s.tabs[tab_idx].panes[pane_idx].mcp_id;
                    s.tabs[tab_idx].panes[pane_idx].finish_submission();
                    let mut notify_done = None;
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
                                            p.set_inferred_remote(Some(remote));
                                            p.profile_route.enter_ssh(&s.prefs);
                                            p.profile_route.update(
                                                &s.prefs,
                                                Some(&host_name),
                                                None,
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
                                                p.set_inferred_remote(Some(resolve_ssh_remote(
                                                    &parsed,
                                                    s.bridge.get().map(Arc::as_ref),
                                                )));
                                                p.profile_route.enter_ssh(&s.prefs);
                                            }
                                            // A shell marker can shorten a fully qualified host.
                                            // Retain a configured host match until its prompt arrives.
                                            let server = p.active_remote().map(|r| r.host.clone());
                                            let host = server.as_deref().unwrap_or(&host);
                                            p.profile_route.update(
                                                &s.prefs,
                                                Some(host),
                                                p.shell.remote_cwd.as_deref(),
                                            );
                                        } else if p.remote.is_none() {
                                            p.shell.set_remote_records(false);
                                            p.set_inferred_remote(None);
                                            p.shell.remote_cwd = None;
                                            // A failed SSH command and the next local prompt
                                            // can arrive together. The latest host wins.
                                            p.profile_route.leave_ssh();
                                            p.profile_route.update(
                                                &s.prefs,
                                                None,
                                                p.shell.cwd.as_deref(),
                                            );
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
                                        p.profile_route.update(
                                            &s.prefs,
                                            active_host.as_deref(),
                                            Some(&cwd),
                                        );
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
                                cx.notify();
                            }
                            Event::PtyWrite(t) => s.tabs[tab_idx].panes[pane_idx].session.send(t),
                            Event::TextAreaSizeRequest(reply) => {
                                let p = &s.tabs[tab_idx].panes[pane_idx];
                                p.session.send(reply(p.session.size))
                            }
                            Event::ColorRequest(i, reply) => {
                                let index = s.tabs[tab_idx].panes[pane_idx].profile_route.current();
                                let look = &s.prefs.profiles[index];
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
                    let changed_host = previous_id != s.tabs[tab_idx].panes[pane_idx].mcp_id;
                    if changed_host {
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
                    let next_prof = s.tabs[tab_idx].panes[pane_idx].profile_route.current();
                    if pane_idx == s.tabs[tab_idx].active && s.tabs[tab_idx].profile != next_prof {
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
        let mut profile_route = if restore.is_some() || matches!(action, Action::Split(_)) {
            appearance::ProfileRoute::new(profile)
        } else {
            let base = if remote.is_some() {
                self.prefs.remote_default_index()
            } else {
                self.prefs.local_default_index()
            };
            let mut route = appearance::ProfileRoute::new(base);
            route.update(
                &self.prefs,
                remote.as_ref().map(|r| r.host.as_str()),
                cwd.as_deref(),
            );
            route
        };
        if let Some(mut saved) = restore.and_then(|p| p.profile_route) {
            saved.remap(|i| {
                if i < self.prefs.profiles.len() {
                    i
                } else {
                    profile
                }
            });
            profile_route = saved;
        } else if matches!(action, Action::Split(_))
            && let Some(parent) = self.current()
        {
            if parent.active_remote().is_none() {
                // Inherit the local pane's fallback as well as its displayed
                // profile, so leaving a matched directory also works in splits.
                profile_route = parent.profile_route;
            } else {
                profile_route.select(profile, parent.profile_route.pinned);
            }
        }
        Ok(Pane {
            event_owner,
            id,
            session,
            mcp_id: uuid::Uuid::new_v4(),
            title: initial_title,
            remote,
            inferred_remote: None,
            profile_route,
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

    fn remap_profiles(&mut self, change: &appearance::ProfileChange) {
        for tab in &mut self.tabs {
            for pane in &mut tab.panes {
                change.remap(pane.session.id, &mut pane.profile_route);
            }
            let index = tab.panes[tab.active].profile_route.current();
            tab.apply_profile(index, &self.prefs);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>, change: Option<appearance::ProfileChange>) {
        if change.is_none()
            && let Some(state) = &mut self.settings
        {
            state.cancel_profile_edit();
        }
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
            let change = change.clone();
            cx.defer(move |cx| {
                let _ = target.update(cx, |s, w, cx| {
                    let old = std::mem::replace(&mut s.prefs, prefs);
                    if let Some(state) = &mut s.settings {
                        state.cancel_profile_edit();
                    }
                    if let Some(change) = &change {
                        s.remap_profiles(change);
                    }
                    s.prefs.selected = s
                        .tabs
                        .get(s.active)
                        .map_or_else(|| s.prefs.local_default_index(), |tab| tab.profile);
                    for tab in &s.tabs {
                        for pane in &tab.panes {
                            if old.restore != s.prefs.restore {
                                pane.session.persist(s.prefs.restore);
                            }
                            let lines = s.prefs.profiles[tab.profile].scrollback;
                            if change.is_none()
                                && old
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
                self.terminal_error = Some(tf!(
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
                #[cfg(windows)]
                cx.reveal_path(&path);
                #[cfg(not(windows))]
                cx.open_with_system(&path);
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
        let Some(bridge) = self.backend(cx) else {
            return;
        };
        let profile = remote.profile(&bridge);
        self.add_file_tab(window, cx);
        self.files[self.file_index].file.update(cx, |file, cx| {
            file.connect_from_terminal(
                profile,
                crate::bridge::OpenLocation::Reveal(remote_path),
                cx,
            )
        });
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
                .map(|p| shell::quote_local(&p.to_string_lossy()))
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
        } else if let Some(search) = &self.search {
            window.focus(&search.input.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn file_overlay(&self, cx: &gpui::App) -> bool {
        self.show_files
            && self
                .files
                .get(self.file_index)
                .is_some_and(|f| f.file.read(cx).has_overlay())
    }

    fn hide_activity(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.activity.take() {
            let target = self.activity_return_focus.take();
            if panel.focus_handle(cx).contains_focused(w, cx) {
                if let Some(target) = target.filter(|handle| handle.is_rendered(w)) {
                    w.focus(&target, cx);
                } else {
                    self.focus_page(w, cx);
                }
            }
            cx.notify();
        }
    }

    fn action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_context_action(&action, window, cx) {
            return;
        }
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
        if matches!(action, Action::DebugMode) {
            let refocus = self.debug_search_focused(window, cx);
            self.prefs.debug_mode = !self.prefs.debug_mode;
            self.sync_debug_monitor(window, cx);
            self.save(cx, None);
            if refocus {
                self.focus_page(window, cx);
            }
            tracing::info!(target: "app_gpui", enabled = self.prefs.debug_mode, "debug mode toggled");
            cx.notify();
            return;
        }
        if matches!(action, Action::Sidebar) {
            self.toggle_sidebar(window, cx);
            return;
        }
        if matches!(action, Action::Progress) {
            if self.activity.is_some() {
                self.hide_activity(window, cx);
            } else if !self.file_overlay(cx) {
                let Some(bridge) = self.backend(cx) else {
                    return;
                };
                let panel = cx.new(|cx| Activity::new(bridge, cx));
                cx.subscribe_in(
                    &panel,
                    window,
                    |s, _, request: &crate::activity::ReconnectTransfer, w, cx| {
                        s.hide_activity(w, cx);
                        s.add_file_tab(w, cx);
                        s.show_files = true;
                        s.files[s.file_index]
                            .file
                            .update(cx, |file, cx| file.reconnect_transfer(request, cx));
                        s.focus_page(w, cx);
                    },
                )
                .detach();
                let main = self.main_window.downcast::<Self>().unwrap();
                cx.subscribe(&panel, move |_, _, _: &HideActivity, cx| {
                    cx.defer(move |cx| {
                        let _ = main.update(cx, |s, w, cx| s.hide_activity(w, cx));
                    });
                })
                .detach();
                self.activity_return_focus = window.focused(cx);
                window.focus(&panel.focus_handle(cx), cx);
                self.activity = Some(panel);
            }
            cx.notify();
            return;
        }
        if matches!(action, Action::Close) && !self.show_files && self.guard_pane(window, cx) {
            return;
        }
        self.commit_settings_field(cx);
        self.tab_menu = None;
        self.picker = None;
        self.rename = None;
        self.error = None;
        self.search = None;
        self.marked.clear();
        self.tool = None;
        self.global_search = None;
        self.divider = None;
        let mut profile_change = None;
        let changed = matches!(
            action,
            Action::Toggle
                | Action::Blur
                | Action::Zoom(_)
                | Action::ResetZoom
                | Action::Profile(_)
                | Action::NewProfile
                | Action::DeleteProfile
                | Action::UndoDeleteProfile
                | Action::Scrollback(_)
                | Action::Scheme(_)
                | Action::Face(..)
                | Action::Cursor
                | Action::Blink
                | Action::SolidAnsi
                | Action::Strength(_)
                | Action::Transparency(_)
                | Action::RemoveImage
                | Action::Mix(_)
                | Action::Fit
                | Action::SidebarRight(_)
                | Action::Restore
                | Action::ProtectUnknown
        );
        match action {
            Action::Profile(index) => {
                let idx = index.min(self.prefs.profiles.len() - 1);
                self.prefs.selected = idx;
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    for pane in &mut tab.panes {
                        pane.profile_route.select(idx, pane.profile_route.pinned);
                    }
                    tab.apply_profile(idx, &self.prefs);
                }
            }
            Action::NewProfile => {
                let idx = self.prefs.add_profile();
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    for pane in &mut tab.panes {
                        pane.profile_route.select(idx, true);
                    }
                    tab.apply_profile(idx, &self.prefs);
                }
            }
            Action::DeleteProfile | Action::UndoDeleteProfile => {
                let Some(change) =
                    self.change_profiles(matches!(action, Action::UndoDeleteProfile), cx)
                else {
                    return;
                };
                self.remap_profiles(&change);
                profile_change = Some(change);
            }
            Action::PinProfile => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    let pin = !tab.panes[tab.active].profile_route.pinned;
                    for pane in &mut tab.panes {
                        if pin {
                            pane.profile_route.pin(tab.profile);
                        } else {
                            pane.profile_route.pinned = false;
                            if pane.inferred_remote.is_some() {
                                pane.profile_route.enter_ssh(&self.prefs);
                            }
                            let remote = pane.active_remote().map(|r| r.host.clone());
                            let cwd = if remote.is_some() {
                                pane.active_remote_cwd()
                            } else {
                                pane.shell.cwd.as_ref()
                            }
                            .cloned();
                            pane.profile_route.update(
                                &self.prefs,
                                remote.as_deref(),
                                cwd.as_deref(),
                            );
                        }
                    }
                    tab.apply_profile(tab.panes[tab.active].profile_route.current(), &self.prefs);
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
            Action::Scheme(index) => self.prefs.set_scheme(index),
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
            Action::Transparency(d) => {
                self.prefs.transparency = self.prefs.percent().saturating_add_signed(d).min(100);
                self.prefs.opaque = false;
            }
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
            Action::ProtectUnknown => self.prefs.confirm_unknown = !self.prefs.confirm_unknown,
            Action::CycleTab(next) => return self.cycle_tab(next, window, cx),
            Action::TabMenu => {
                return self.open_tab_menu(
                    self.visible_tab_selection().0,
                    window.viewport_size().width / 2.,
                    window,
                    cx,
                );
            }
            Action::ReorderTab(right) => {
                let (i, count) = self.visible_tab_selection();
                let to = if right { i + 1 } else { i.saturating_sub(1) };
                if to < count && i != to {
                    self.reorder_tab(i, to, window, cx);
                }
                return;
            }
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
            Action::SidebarRight(right) => self.prefs.ssh_sidebar_right = right,
            Action::RemoteFiles => {
                if let Some(p) = self.current()
                    && let Some(remote) = p.active_remote().cloned()
                {
                    let dir = p
                        .active_remote_cwd()
                        .filter(|d| d.is_absolute())
                        .map(|d| d.to_string_lossy().into_owned());
                    tracing::info!(target: "app_gpui", host = %remote.host, path = ?dir, "opening remote path in file browser");
                    let Some(bridge) = self.backend(cx) else {
                        return;
                    };
                    let mut profile = remote.profile(&bridge);
                    let location = if let Some(dir) = dir {
                        profile.default_path = Some(dir);
                        crate::bridge::OpenLocation::Default
                    } else {
                        crate::bridge::OpenLocation::MissingCwd
                    };
                    self.add_file_tab(window, cx);
                    self.files[self.file_index].file.update(cx, |file, cx| {
                        file.connect_from_terminal(profile, location, cx)
                    });
                    self.show_files = true;
                } else {
                    self.error = Some(tr("请先从 SFTP 标签打开或手动运行 SSH").into())
                }
            }
            Action::DebugMode
            | Action::System(_)
            | Action::Menu(_)
            | Action::Edit(_)
            | Action::Options(_)
            | Action::Panel(_)
            | Action::Host(_)
            | Action::Debug(_)
            | Action::Operation(_)
            | Action::Scroll(_)
            | Action::ResourceInfo
            | Action::ResourceValues
            | Action::File(_)
            | Action::Transfer(_)
            | Action::Sidebar
            | Action::Progress
            | Action::Settings => {
                unreachable!("handled before workspace actions")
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
            Action::Find if self.show_files => {
                self.file_command(crate::app::FileCommand::Find, window, cx);
                return;
            }
            Action::Find => self.open_find(false, window, cx),
            Action::Tab | Action::Restart(_) | Action::Ssh(..) | Action::Split(_) => {
                // Only a split shares its existing tab's appearance. Resolve a new
                // session independently before its parser consumes any output.
                let local_cwd = match &action {
                    Action::Restart(dir) => dir.as_deref(),
                    Action::Tab => self
                        .current()
                        .filter(|p| p.remote.is_none())
                        .and_then(|p| p.shell.cwd.as_deref())
                        .filter(|d| d.is_dir()),
                    _ => None,
                };
                let profile = self.prefs.launch_profile(&action, local_cwd);
                match self.open_pane(&action, None, profile, cx) {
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
                                mcp_id: uuid::Uuid::new_v4(),
                                name: None,
                                panes: vec![pane],
                                active: 0,
                                layout: Layout::Pane(0),
                                profile,
                            });
                        }
                    }
                    Err(e) => {
                        tracing::error!(target: "app_gpui::terminal", "shell launch failed: {e}");
                        self.terminal_error =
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
            Action::Close | Action::ConfirmedClose => {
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
                        self.prefs.selected = self.prefs.local_default_index();
                        self.prefs.apply(window);
                        self.focus_page(window, cx);
                        return;
                    }
                    window.remove_window();
                    return;
                }
            }
            Action::Toggle => {
                if self.prefs.transparency == 0 {
                    self.prefs.transparency =
                        if matches!(self.prefs.scheme, theme::ITERM | theme::GRAPHITE) {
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
                self.prefs.font_size = match self.prefs.scheme {
                    theme::ITERM => 12,
                    theme::GRAPHITE => 14,
                    _ => 15,
                }
            }
        }
        if let Some(tab) = self.tabs.get(self.active) {
            self.prefs.selected = tab.profile;
        }
        self.prefs.apply(window);
        if changed {
            self.save(cx, profile_change);
        }
        self.checkpoint(window);
        self.focus_page(window, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A background pane may have crossed a rule boundary while another
        // pane owned the tab. Only let it change the tab when it gets focus.
        if let Some(tab) = self.tabs.get_mut(self.active) {
            let index = tab.panes[tab.active].profile_route.current();
            if tab.profile != index {
                tab.apply_profile(index, &self.prefs);
                self.commit_settings_field(cx);
                self.prefs.selected = index;
                self.prefs.apply(window);
                self.cwd_changed = true;
            }
        }
        if self.show_files {
            self.prefs.profiles[self.prefs.local_default_index()]
                .activate_theme(self.prefs.ui_appearance, window);
        } else {
            self.prefs.activate_theme(window);
        }
        self.sync_visible_machine(cx);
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
        let mut root =
            div()
                .id("workspace")
                .role(gpui::Role::Group)
                .aria_label("OreoTerm")
                .map(|d| self.menu_handlers(d, window, cx))
                .relative()
                .on_action(cx.listener(|s, _: &settings::ShowSettings, w, cx| {
                    s.action(Action::Settings, w, cx)
                }))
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
                    s.move_navigation(e, cx);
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
                    cx.listener(|s, _, w, cx| {
                        s.end_navigation(cx);
                        if s.divider.take().is_some() {
                            s.checkpoint(w);
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| s.end_navigation(cx)),
                )
                .child(self.toolbar(window, cx));
        let mut body = div().flex().flex_1().min_h_0().overflow_hidden();
        if let Some(hosts) = &self.ssh_sidebar {
            body = body
                .when(self.prefs.ssh_sidebar_right, |d| d.flex_row_reverse())
                .child(self.host_list(hosts, window, cx));
        }
        body = if self.show_files {
            let file = &self.files[self.file_index].file;
            let footer = file.read(cx).file_status().children(self.mcp_badge(cx));
            body.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().relative().child(file.clone()))
                    .child(footer),
            )
        } else {
            body.child(self.terminal_view(window, cx))
        };
        root = root.child(body);
        let file_overlay = self.file_overlay(cx);
        if let Some(panel) = &self.activity
            && !file_overlay
        {
            root = root.child(panel.clone());
        }
        if let Some(detail) = self.resource_details(cx) {
            root = root.child(detail);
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
        if let Some(menu) = self.tab_menu {
            root = root.child(self.tab_menu_view(menu, cx));
        }
        if let Some(panel) = &self.operations {
            root = root.child(self.operations_view(panel, cx));
        }
        root.children(self.mcp_panel(cx))
    }
}

impl Workspace {
    fn flash_copy(&mut self, cx: &mut Context<Self>) {
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |s, cx| {
                s.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn status_message(&self) -> Option<&str> {
        self.terminal_error.as_deref().or(self.error.as_deref())
    }

    fn show_status_message(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(message) = self.status_message().map(str::to_owned) else {
            return;
        };
        let persistent = self.terminal_error.is_some();
        let title = tf!("终端消息", "Terminal message");
        let reply = w.prompt(
            gpui::PromptLevel::Info,
            &title,
            Some(&message),
            &[
                gpui::PromptButton::cancel(tr("关闭")),
                gpui::PromptButton::new(tr("复制")),
                gpui::PromptButton::new(tf!("清除消息", "Dismiss")),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let Ok(button) = reply.await else {
                return;
            };
            let _ = this.update(cx, move |s, cx| {
                if button == 1 {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(message));
                } else if button == 2 {
                    let slot = if persistent {
                        &mut s.terminal_error
                    } else {
                        &mut s.error
                    };
                    if slot.as_ref() == Some(&message) {
                        *slot = None;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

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
        let root = div().flex().flex_col().min_w_0().min_h_0().flex_1();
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
            let top = chrome::BAR_HEIGHT;
            let area = Bounds::new(
                gpui::point(left, px(top)),
                gpui::size(
                    width,
                    window.viewport_size().height - px(top + options.height()),
                ),
            );
            let (mut rects, mut bars) = (Vec::new(), Vec::new());
            if self.maximized {
                rects.push((tab.active, area));
            } else {
                tab.layout
                    .arrange(area, &mut Vec::new(), &mut rects, &mut bars);
            }
            let colors = self.prefs.colors();
            let split = rects.len() > 1;
            let high_contrast = self.prefs.minimum_contrast() || theme::increase_contrast();
            let base = gpui::rgb(colors.base);
            let shade = if theme::contrast(base, gpui::rgb(0xffffff))
                > theme::contrast(base, gpui::rgb(0))
            {
                theme::tint(gpui::rgb(0), 0.16)
            } else {
                theme::tint(gpui::rgb(0xffffff), 0.14)
            };
            for (i, b) in rects {
                let view = cx.entity();
                let focused = i == tab.active;
                let pane = div()
                    .id(("pane", tab.panes[i].id))
                    .when(window.is_a11y_active(), |d| {
                        let pane = &tab.panes[i];
                        let target = pane
                            .active_remote()
                            .map(Remote::endpoint)
                            .unwrap_or_else(|| tr("本地终端").to_owned());
                        let n = i + 1;
                        let name = tab.name.as_deref().unwrap_or(&pane.title);
                        let label = tf!(
                            "{name} · 分屏 {n} · {target}",
                            "{name} · Pane {n} · {target}"
                        );
                        let term = pane.session.term.clone();
                        let line_height = (self.prefs.font_size as f32 * 1.45).ceil();
                        d.role(gpui::Role::Group)
                            .aria_label(label)
                            .aria_selected(focused)
                            .when(focused, |d| d.aria_active_descendant())
                            .a11y_synthetic_children(move |builder| {
                                let rows = accessibility::visible_rows(&term.lock());
                                accessibility::add_rows(builder, rows, line_height);
                            })
                    })
                    .absolute()
                    .left(b.left() - left)
                    .top(b.top() - px(top))
                    .w(b.size.width)
                    .h(b.size.height)
                    .overflow_hidden()
                    .px(px(if b.size.width < px(480.) { 10. } else { 16. }))
                    .py(px(PANE_INSET_Y))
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
                    .when(focused && split && high_contrast, |d| {
                        // Overlay the focus marker without shifting the PTY grid on a focus change.
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .w_full()
                                .h(px(2.))
                                .bg(gpui::rgb(colors.foreground)),
                        )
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
                                        && s.search.is_none()
                                        && s.rename.is_none()
                                        && s.operations.is_none()
                                        && !s.mcp_open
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
                                    let input_focus =
                                        focused && !s.mcp_open && s.terminal_focused(w, cx);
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
                    )
                    .when(!focused && split && !high_contrast, |d| {
                        d.child(div().absolute().inset_0().bg(shade))
                    });
                panes = panes.child(pane.children(self.history_controls(&tab.panes[i], b, cx)));
            }
            // The divider sits on terminal content, which may have the opposite
            // appearance from the rest of the window.
            let divider_color = theme::tint(
                gpui::rgb(colors.foreground),
                if high_contrast { 0.6 } else { 0.19 },
            );
            for (n, divider) in bars.into_iter().enumerate() {
                let b = divider.bar;
                panes = panes.child(
                    div()
                        .id(("divider", n))
                        .absolute()
                        .left(b.left() - left)
                        .top(b.top() - px(top))
                        .w(b.size.width)
                        .h(b.size.height)
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .bg(divider_color)
                                .when(divider.stacked, |d| d.w_full().h(px(1.)))
                                .when(!divider.stacked, |d| d.h_full().w(px(1.))),
                        )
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
        let root = root.child(panes);
        let mut status = div()
            .id("terminal-footer")
            .role(gpui::Role::Status)
            .aria_label(tr("状态栏"))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, _, cx| s.open_status_settings(cx)),
            )
            .h(px(options.height()))
            .flex_none()
            .px(px(14.))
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
        let mut reserved = 0.;
        if let Some(p) = self.current() {
            let remote = p.active_remote();
            let host = remote.map_or_else(|| tr("本地").to_owned(), Remote::endpoint);
            let path = p.active_remote_cwd();
            let path_label = path.map(|dir| {
                let home = if remote.is_none() {
                    dirs::home_dir()
                } else {
                    None
                };
                status::path_label(dir, home.as_deref())
            });
            let detail = match remote {
                Some(_) => format!("SSH  ·  {host}"),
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
                            .child(theme::dot(!p.exited).size(px(6.)).flex_none())
                            .child(
                                div()
                                    .max_w(px(if width < px(850.) { 138. } else { 215. }))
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
                        .when_some(
                            path.zip(path_label).filter(|_| options.shows(Item::Path)),
                            |d, (path, label)| {
                                d.tooltip(tabs::hint(path.display().to_string()))
                                    .when(options.shows(Item::Host), |d| {
                                        d.child(
                                            div()
                                                .w(px(1.))
                                                .h(px(12.))
                                                .mx(px(4.))
                                                .flex_none()
                                                .bg(theme::border()),
                                        )
                                    })
                                    .child(
                                        Icon::Folder
                                            .view(13.)
                                            .flex_none()
                                            .text_color(theme::text_muted()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_ellipsis_start()
                                            .child(label),
                                    )
                            },
                        ),
                );
            if !p.exited
                && !p.shell.busy
                && options.shows(Item::Command)
                && let Some(duration) = p.shell.last_duration
            {
                reserved += 80.;
                status = status.child(
                    div()
                        .id("last-command-duration")
                        .flex_none()
                        .text_color(theme::text_secondary())
                        .tooltip(tabs::hint(tf!("上一条命令耗时", "Last command duration")))
                        .child(status::elapsed_label(duration)),
                );
            }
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
        let mcp_badge = self.mcp_badge(cx);
        reserved += if mcp_badge.is_some() { 132. } else { 0. };
        if let Some(message) = self.status_message() {
            let persistent = self.terminal_error.is_some();
            let hint = message.to_owned();
            let label = if persistent && width < px(920.) {
                tf!("查看错误", "View error")
            } else {
                hint.clone()
            };
            let budget = if width < px(920.) { 92. } else { 180. };
            reserved += budget + 8.;
            status = status.child(
                div()
                    .id("status-message")
                    .role(gpui::Role::Button)
                    .aria_label(hint.clone())
                    .tooltip(tabs::hint(hint))
                    .flex_none()
                    .max_w(px(budget))
                    .truncate()
                    .cursor_pointer()
                    .text_color(if persistent {
                        theme::accent_red()
                    } else {
                        theme::text_primary()
                    })
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(label)
                    .on_click(cx.listener(|s, _, w, cx| s.show_status_message(w, cx))),
            );
        } else if self.copied.is_some() {
            reserved += 58.;
            status = status.child(
                div()
                    .flex_none()
                    .text_color(theme::accent_green())
                    .child(tf!("已复制", "Copied")),
            );
        }
        let show_font = options.shows(Item::Font)
            && self.status_message().is_none()
            && (!options.expanded || width >= px(1220.) || options.metrics().count() <= 2);
        if show_font {
            reserved += 115.;
        }
        if options.metrics().next().is_some()
            && let Some(p) = self.current().filter(|p| !p.exited)
        {
            status = status.child(self.charts(p, width - px(reserved), cx));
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
        root.child(status.children(mcp_badge))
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
        assert_eq!(p.appearance(), WindowBackgroundAppearance::Opaque);
        assert_eq!(p.background().a, 1.);
        p.transparency = 5;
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
