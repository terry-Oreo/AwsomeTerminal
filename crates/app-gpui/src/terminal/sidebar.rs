//! A single SSH launcher for both workspace pages. The bookmark popup owns edits.
use super::*;
use crate::text_input::TextInput;
use core_model::SftpProfile;

pub(super) const WIDTH: f32 = 216.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HostCommand {
    Search,
    Clear,
    Refresh,
    Manage,
    Add,
    Previous,
    Next,
    Ssh,
    Sftp,
    Tmux,
}

enum Row {
    Section(gpui::SharedString),
    Host {
        profile: SftpProfile,
        title: gpui::SharedString,
        address: gpui::SharedString,
    },
}

#[derive(Default)]
pub(super) struct Hosts {
    rows: Vec<Row>,
    visible: Vec<usize>,
    selected: Option<usize>,
    filter: Option<Entity<TextInput>>,
    scroll: gpui::UniformListScrollHandle,
    pressed: Option<usize>,
}

impl Hosts {
    fn read(bridge: &BackendBridge) -> Self {
        let catalog = bridge.store.bookmark_groups().unwrap_or_default();
        let mut saved = std::collections::HashMap::<_, Vec<_>>::new();
        for profile in bridge
            .list_bookmarks()
            .into_iter()
            .filter(|p| p.protocol == core_model::ProtocolKind::Sftp)
        {
            saved
                .entry(catalog.members.get(&profile.id).copied())
                .or_default()
                .push(profile);
        }
        let aliases = bridge.discover_ssh_config_hosts().into_iter().map(|host| {
            let mut p = SftpProfile::new(host.alias);
            p.username = host.user;
            p.port = host.port;
            p
        });
        let mut hosts = Self::default();
        let sessions = tf!("会话", "Sessions");
        for (id, name) in catalog.names {
            if let Some(items) = saved.remove(&Some(id)) {
                hosts.extend(&format!("{sessions}  /  {name}"), items.into_iter());
            }
        }
        if hosts.rows.is_empty() || saved.contains_key(&None) {
            let label = if hosts.rows.is_empty() {
                sessions.as_str()
            } else {
                tr("未分组")
            };
            hosts.extend(label, saved.remove(&None).unwrap_or_default().into_iter());
        }
        hosts.extend("SSH Config", aliases);
        hosts
    }

    fn extend(&mut self, section: &str, profiles: impl Iterator<Item = SftpProfile>) {
        let start = self.rows.len();
        self.rows.push(Row::Section("".into()));
        self.rows.extend(profiles.map(|p| {
            let mut address = p.host.clone();
            if let Some(user) = &p.username {
                address = format!("{user}@{address}");
            }
            if let Some(port) = p.port {
                address = format!("{address}:{port}");
            }
            let title = if p.nickname.is_empty() {
                &p.host
            } else {
                &p.nickname
            };
            Row::Host {
                title: title.clone().into(),
                address: address.into(),
                profile: p,
            }
        }));
        self.rows[start] = Row::Section(section.to_owned().into());
    }

    fn filter(&mut self, query: &str) {
        // Preserve original row indices so a filtered selection can never resolve
        // to a different host when the list is scrolled or narrowed.
        let query = query.trim().to_lowercase();
        self.pressed = None;
        self.visible.clear();
        let mut section = None;
        for (i, row) in self.rows.iter().enumerate() {
            match row {
                Row::Section(_) => section = Some(i),
                Row::Host { title, address, .. } => {
                    if !query.is_empty()
                        && !title.to_lowercase().contains(&query)
                        && !address.to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    self.visible.extend(section.take());
                    self.visible.push(i);
                }
            }
        }
        self.selected = self
            .visible
            .iter()
            .copied()
            .find(|i| self.profile(*i).is_some());
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
    }

    fn move_selection(&mut self, up: bool) {
        let Some(index) = self
            .selected
            .and_then(|i| self.visible.binary_search(&i).ok())
        else {
            return;
        };
        let host = |i: &usize| self.profile(self.visible[*i]).is_some();
        let next = if up {
            (0..index).rev().find(host)
        } else {
            (index + 1..self.visible.len()).find(host)
        };
        if let Some(next) = next {
            self.selected = Some(self.visible[next]);
            self.pressed = None;
            self.scroll
                .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        }
    }

    fn selected_host(&self) -> Option<usize> {
        self.selected
            .filter(|i| self.visible.binary_search(i).is_ok() && self.profile(*i).is_some())
    }

    fn is_empty(&self) -> bool {
        !self.rows.iter().any(|row| matches!(row, Row::Host { .. }))
    }

    // A fast scroll may replace the row under a stationary pointer between presses.
    fn press(
        &mut self,
        index: usize,
        clicks: usize,
        button: Option<bool>,
        files: bool,
    ) -> Option<bool> {
        let previous = self.pressed.take();
        if button.is_none() {
            if clicks == 1 {
                self.pressed = Some(index);
            } else if previous != Some(index) {
                return None;
            }
        }
        launch_target(clicks, button, files)
    }

    fn profile(&self, index: usize) -> Option<&SftpProfile> {
        match self.rows.get(index)? {
            Row::Host { profile, .. } => Some(profile),
            Row::Section(_) => None,
        }
    }
}

// Explicit buttons act on the first press. The row acts on a double-click only.
fn launch_target(clicks: usize, button: Option<bool>, showing_files: bool) -> Option<bool> {
    match (clicks, button) {
        (1, Some(files)) => Some(files),
        (2, None) => Some(showing_files),
        _ => None,
    }
}

fn terminal_args(p: &SftpProfile) -> Vec<String> {
    proto_sftp::ssh_config::terminal_args(p, p.default_path.as_deref())
}

impl Workspace {
    pub(super) fn load_hosts(&mut self, cx: &mut Context<Self>) {
        if let Some(bridge) = self.backend(cx) {
            let mut hosts = Hosts::read(&bridge);
            let filter = self
                .ssh_sidebar
                .as_ref()
                .and_then(|h| h.filter.clone())
                .unwrap_or_else(|| {
                    let owner = cx.weak_entity();
                    cx.new(|cx| {
                        TextInput::new(tf!("搜索主机", "Search hosts"), cx)
                            .embedded()
                            .on_change(move |query, _, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    if let Some(hosts) = &mut s.ssh_sidebar {
                                        hosts.filter(query);
                                        cx.notify();
                                    }
                                });
                            })
                    })
                });
            hosts.filter(filter.read(cx).value());
            hosts.filter = Some(filter);
            self.ssh_sidebar = Some(hosts);
            cx.notify();
        }
    }

    pub(super) fn toggle_sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(hosts) = self.ssh_sidebar.take() {
            if hosts
                .filter
                .is_some_and(|f| f.focus_handle(cx).is_focused(w))
            {
                self.focus_page(w, cx);
            }
        } else {
            self.load_hosts(cx);
            if let Some(hosts) = &self.ssh_sidebar
                && !hosts.is_empty()
                && let Some(filter) = &hosts.filter
            {
                w.focus(&filter.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    pub(super) fn host_command(
        &mut self,
        cmd: HostCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use HostCommand::*;
        if self.operations.is_some() || self.file_overlay(cx) {
            return;
        }
        if cmd == Search && self.ssh_sidebar.is_none() {
            self.load_hosts(cx);
        }
        let Some(hosts) = &mut self.ssh_sidebar else {
            return;
        };
        if hosts
            .filter
            .as_ref()
            .is_some_and(|field| field.read(cx).composing())
        {
            return;
        }
        match cmd {
            Search | Clear | Previous | Next => {
                let Some(field) = hosts.filter.clone().filter(|_| !hosts.is_empty()) else {
                    return;
                };
                match cmd {
                    Search => field.update(cx, |input, cx| input.focus_and_select(None, w, cx)),
                    Clear => {
                        field.update(cx, |input, cx| input.clear(cx));
                        hosts.filter("");
                    }
                    _ => hosts.move_selection(cmd == Previous),
                }
                w.focus(&field.focus_handle(cx), cx);
            }
            Refresh => self.load_hosts(cx),
            Manage | Add => {
                self.open_files(None, w, cx);
                if cmd == Add
                    && let Some(tab) = self.files.get(self.file_index)
                {
                    tab.file.update(cx, |app, cx| app.new_ssh_bookmark(w, cx));
                }
            }
            Ssh | Sftp | Tmux => {
                let Some(index) = hosts.selected_host() else {
                    return;
                };
                if cmd == Tmux {
                    let profile = hosts.profile(index).cloned();
                    self.tmux_panel(profile, w, cx);
                } else {
                    self.launch_host(index, 1, Some(cmd == Sftp), w, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn sidebar_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hosts) = &mut self.ssh_sidebar else {
            return false;
        };
        let Some(filter) = hosts
            .filter
            .clone()
            .filter(|f| f.focus_handle(cx).is_focused(w))
        else {
            return false;
        };
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        if filter.read(cx).composing() {
            return true;
        }
        // Leave editing shortcuts and ordinary keystrokes to TextInput, never
        // to a PTY. Command shortcuts outside editing are still workspace-wide.
        if ks.modifiers.platform {
            return crate::text_input::editing_shortcut(ks);
        }
        match key {
            "up" | "down" => hosts.move_selection(key == "up"),
            "enter" => {
                if let Some(index) = hosts.selected_host().filter(|_| !event.is_held) {
                    self.launch_host(index, 1, Some(self.show_files), w, cx);
                }
            }
            "escape" if !filter.read(cx).value().is_empty() => {
                filter.update(cx, |input, cx| input.clear(cx));
                hosts.filter("");
            }
            "escape" => self.focus_page(w, cx),
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn open_files(&mut self, profile: Option<SftpProfile>, w: &mut Window, cx: &mut Context<Self>) {
        if profile.is_some() || self.files.is_empty() {
            self.add_file_tab(w, cx);
        }
        let Some(file) = self.files.get(self.file_index) else {
            return;
        };
        file.file.update(cx, |file, cx| match profile {
            Some(p) => file.connect_profile(p, cx),
            None => file.manage_ssh(cx),
        });
        self.search = None;
        self.global_search = None;
        self.tool = None;
        self.show_files = true;
        self.focus_page(w, cx);
    }

    fn launch_host(
        &mut self,
        index: usize,
        clicks: usize,
        button: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hosts) = &mut self.ssh_sidebar else {
            return;
        };
        if button.is_none() && clicks == 1 {
            hosts.selected = Some(index);
            if let Some(filter) = &hosts.filter {
                w.focus(&filter.focus_handle(cx), cx);
            }
            cx.notify();
        }
        let Some(files) = hosts.press(index, clicks, button, self.show_files) else {
            return;
        };
        let Some(profile) = self
            .ssh_sidebar
            .as_ref()
            .and_then(|hosts| hosts.profile(index))
        else {
            return;
        };
        if files {
            self.open_files(Some(profile.clone()), w, cx);
        } else {
            let cwd = profile
                .default_path
                .as_deref()
                .filter(|d| d.starts_with('/'))
                .map(PathBuf::from);
            self.action(
                Action::Ssh(terminal_args(profile), Arc::new(profile.clone()), cwd, None),
                w,
                cx,
            );
        }
    }

    fn host_row(
        index: usize,
        row: &Row,
        selected: bool,
        files: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // Keep section and host rows the same height for the virtual list.
        let line = div()
            .id(("ssh-row", index))
            .h(px(40.))
            .w_full()
            .flex()
            .px(px(8.));
        match row {
            Row::Section(label) => line
                .role(gpui::Role::Heading)
                .items_end()
                .pb(px(7.))
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_secondary())
                .child(div().truncate().child(label.clone())),
            Row::Host { title, address, .. } => {
                let detail = if title == address {
                    title.to_string()
                } else {
                    format!("{title}  ·  {address}")
                };
                let open = if files {
                    tr("双击打开 SFTP")
                } else {
                    tr("双击打开 SSH")
                };
                let owner = cx.weak_entity();
                line.role(gpui::Role::ListBoxOption)
                    .aria_label(detail.clone())
                    .aria_description(open)
                    .aria_selected(selected)
                    .items_center()
                    .gap(px(7.))
                    .rounded(px(6.))
                    .tooltip(hint(format!("{detail}\n{open}")))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(theme::bg_selected()))
                    .when(!selected, |s| s.hover(|s| s.bg(theme::bg_hover())))
                    .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                        let _ =
                            owner.update(cx, |s, cx| s.launch_host(index, 1, Some(files), w, cx));
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                            s.launch_host(index, e.click_count, None, w, cx)
                        }),
                    )
                    .child(Icon::Server.view(15.).text_color(if selected {
                        theme::accent_cyan()
                    } else {
                        theme::text_muted()
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .line_height(px(16.))
                            .child(
                                div()
                                    .truncate()
                                    .when(selected, |s| s.font_weight(gpui::FontWeight::MEDIUM))
                                    .child(title.clone()),
                            )
                            .when(title != address, |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(theme::text_secondary())
                                        .child(address.clone()),
                                )
                            }),
                    )
            }
        }
    }

    pub(super) fn host_list(
        &self,
        hosts: &Hosts,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let items = gpui::uniform_list(
            "ssh-hosts",
            hosts.visible.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(hosts) = &s.ssh_sidebar else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        let index = *hosts.visible.get(i)?;
                        Some(Self::host_row(
                            index,
                            hosts.rows.get(index)?,
                            hosts.selected == Some(index),
                            s.show_files,
                            cx,
                        ))
                    })
                    .collect()
            }),
        )
        .track_scroll(&hosts.scroll)
        .flex_1()
        .min_h_0();
        let toolbar_icon = |id: &'static str, icon: Icon, tip: &'static str| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(tip)
                .size(px(25.))
                .flex_none()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(hint(tip))
                .text_color(theme::text_secondary())
                .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
                .active(|d| d.bg(theme::bg_selected()))
                .child(icon.view(15.))
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(38.))
            .flex_none()
            .px(px(8.))
            .child(
                div()
                    .flex_1()
                    .ml(px(4.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tf!("SSH 主机", "SSH Hosts")),
            )
            .child(
                toolbar_icon("ssh-manage", Icon::Bookmark, tr("管理连接")).on_click(
                    cx.listener(|s, _, w, cx| s.host_command(HostCommand::Manage, w, cx)),
                ),
            )
            .child(
                toolbar_icon("ssh-refresh", Icon::Refresh, tr("刷新")).on_click(
                    cx.listener(|s, _, w, cx| s.host_command(HostCommand::Refresh, w, cx)),
                ),
            )
            .child(
                toolbar_icon("ssh-close", Icon::Close, tr("关闭"))
                    .on_click(cx.listener(|s, _, w, cx| s.action(Action::Sidebar, w, cx))),
            );
        let sidebar = div()
            .id("ssh-sidebar")
            .role(gpui::Role::Navigation)
            .aria_label(tf!("SSH 侧栏", "SSH sidebar"))
            .w(px(WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::bg_sidebar())
            .when(self.prefs.ssh_sidebar_right, |d| d.border_l_1())
            .when(!self.prefs.ssh_sidebar_right, |d| d.border_r_1())
            .border_color(theme::border())
            .text_size(px(13.))
            .child(header);
        if hosts.is_empty() {
            return sidebar.child(Self::empty_host_list(cx));
        }
        sidebar
            .when_some(hosts.filter.clone(), |d, field| {
                let clear = cx.listener(|s, _, w, cx| s.host_command(HostCommand::Clear, w, cx));
                d.child(
                    crate::app::search_box("host-search", &field, window, cx, clear)
                        .mx(px(10.))
                        .flex_none(),
                )
            })
            .child(
                div()
                    .id("ssh-host-list")
                    .role(gpui::Role::ListBox)
                    .aria_label(tf!("SSH 主机", "SSH Hosts"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .px(px(8.))
                    .when(hosts.visible.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(18.))
                                .text_center()
                                .text_color(theme::text_secondary())
                                .child(tf!("没有匹配的主机", "No matching hosts")),
                        )
                    })
                    .child(items),
            )
            .when_some(hosts.selected_host(), |d, _| {
                let primary = if self.show_files { "SFTP" } else { "SSH" };
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .py(px(5.))
                        .border_t_1()
                        .border_color(theme::border())
                        .text_size(px(12.))
                        .children(
                            [
                                ("SSH", HostCommand::Ssh),
                                ("SFTP", HostCommand::Sftp),
                                ("tmux", HostCommand::Tmux),
                            ]
                            .into_iter()
                            .map(|(label, cmd)| {
                                div()
                                    .id(label)
                                    .role(gpui::Role::Button)
                                    .aria_label(label)
                                    .flex_1()
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .text_color(theme::text_secondary())
                                    .when(label == primary, |d| {
                                        d.text_color(theme::accent_cyan())
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                    })
                                    .hover(|d| d.bg(theme::bg_hover()))
                                    .active(|d| d.bg(theme::bg_selected()))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.host_command(cmd, w, cx);
                                    }))
                                    .child(label)
                            }),
                        ),
                )
            })
    }

    fn empty_host_list(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(38.))
            .gap(px(4.))
            .text_color(theme::text_secondary())
            .child(tf!("暂无主机", "No hosts"))
            .child(
                div()
                    .id("ssh-first-bookmark")
                    .role(gpui::Role::Button)
                    .aria_label(tr("新建主机书签"))
                    .tooltip(hint(tr(
                        "一个书签可用于 SSH 和 SFTP。也可以在 ~/.ssh/config 添加别名后刷新。",
                    )))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .h(px(28.))
                    .rounded(px(6.))
                    .gap(px(4.))
                    .text_color(theme::accent_cyan())
                    .cursor_pointer()
                    .hover(|b| b.bg(theme::bg_selected()))
                    .child(Icon::Plus.view(14.))
                    .child(tf!("添加主机…", "Add Host…"))
                    .on_click(cx.listener(|s, _, w, cx| s.host_command(HostCommand::Add, w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_requires_a_visible_host_and_never_opens_a_section() {
        let mut hosts = Hosts::default();
        hosts.extend("SFTP", ["a", "b"].map(SftpProfile::new).into_iter());
        hosts.filter("b");
        assert_eq!(hosts.selected_host(), Some(2));
        for stale in [0, 1, 3] {
            hosts.selected = Some(stale);
            assert_eq!(hosts.selected_host(), None);
        }
        hosts.filter("missing");
        assert_eq!(hosts.selected_host(), None);
    }

    #[test]
    fn double_click_follows_page_and_buttons_launch_once() {
        for files in [false, true] {
            assert_eq!(launch_target(1, None, files), None);
            assert_eq!(launch_target(2, None, files), Some(files));
            assert_eq!(launch_target(3, None, files), None);
            assert_eq!(launch_target(1, Some(!files), files), Some(!files));
            assert_eq!(launch_target(2, Some(!files), files), None);
        }
    }

    #[test]
    fn double_click_never_launches_a_different_row_after_scroll() {
        let mut hosts = Hosts::default();
        assert_eq!(hosts.press(1, 1, None, false), None);
        assert_eq!(hosts.press(42, 2, None, false), None);
        assert_eq!(hosts.press(42, 1, None, true), None);
        assert_eq!(hosts.press(42, 2, None, true), Some(true));
        assert_eq!(hosts.press(42, 1, Some(false), true), Some(false));
        assert_eq!(hosts.press(42, 2, None, true), None);
    }

    #[test]
    fn virtual_rows_keep_section_offsets_and_connection_details() {
        let mut hosts = Hosts::default();
        assert!(hosts.is_empty());
        hosts.extend(
            "SFTP",
            (0..1000).map(|i| SftpProfile::new(format!("host-{i}"))),
        );
        hosts.extend("config", std::iter::once(SftpProfile::new("alias")));
        assert!(!hosts.is_empty());
        assert!(hosts.profile(0).is_none());
        assert_eq!(hosts.profile(1000).unwrap().host, "host-999");
        assert!(hosts.profile(1001).is_none());
        assert_eq!(hosts.profile(1002).unwrap().host, "alias");
        assert!(hosts.profile(1003).is_none());
    }

    #[test]
    fn search_keeps_only_matching_group_headers_and_enter_targets() {
        let mut hosts = Hosts::default();
        let mut dev = SftpProfile::new("dev-01");
        dev.nickname = "开发机".into();
        dev.username = Some("alice".into());
        hosts.extend("SFTP", [dev, SftpProfile::new("demo")].into_iter());
        hosts.extend("SSH Config", std::iter::once(SftpProfile::new("dev-02")));
        hosts.filter("开发");
        assert_eq!(hosts.visible, [0, 1]);
        assert_eq!(hosts.selected, Some(1));
        hosts.filter(" ALICE@ ");
        assert_eq!(hosts.visible, [0, 1]);
        hosts.filter("DEV-0");
        assert_eq!(hosts.visible, [0, 1, 3, 4]);
        hosts.move_selection(false);
        assert_eq!(hosts.selected, Some(4));
        hosts.move_selection(true);
        assert_eq!(hosts.selected, Some(1));
        hosts.filter("absent");
        assert_eq!(hosts.selected, None);
        assert!(hosts.visible.is_empty());
    }

    #[test]
    fn ssh_keeps_alias_identity_and_quotes_directory() {
        let mut p = SftpProfile::new("lab");
        assert_eq!(terminal_args(&p), ["-t", "--", "lab"]);
        p.identity_file = Some("/keys/a b".into());
        p.port = Some(2222);
        p.username = Some("alice".into());
        p.proxy_jump = Some("bastion".into());
        p.default_path = Some("/tmp/a b".into());
        assert_eq!(
            terminal_args(&p),
            [
                "-t",
                "-p",
                "2222",
                "-l",
                "alice",
                "-i",
                "/keys/a b",
                "-J",
                "bastion",
                "--",
                "lab",
                "cd '/tmp/a b' && exec \"$SHELL\" -l"
            ]
        );
    }
    #[test]
    fn sidebar_side_migrates_and_round_trips() {
        let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert!(!prefs.ssh_sidebar_right);
        prefs.ssh_sidebar_right = true;
        let reloaded: Preferences =
            serde_json::from_value(serde_json::to_value(prefs).unwrap()).unwrap();
        assert!(reloaded.ssh_sidebar_right);
    }
}
