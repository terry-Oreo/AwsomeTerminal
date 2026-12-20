//! A single SSH launcher for both workspace pages. The bookmark popup owns edits.
use super::*;
use crate::app::tiny_btn;
use core_model::SftpProfile;

pub(super) const WIDTH: f32 = 252.;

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
    pressed: Option<usize>,
}

impl Hosts {
    fn read(bridge: &BackendBridge) -> Self {
        let catalog = bridge.store.bookmark_groups().unwrap_or_default();
        let mut saved = std::collections::HashMap::<_, Vec<_>>::new();
        for profile in bridge.list_bookmarks().into_iter().filter(|p| p.protocol == core_model::ProtocolKind::Sftp) {
            saved.entry(catalog.members.get(&profile.id).copied()).or_default().push(profile);
        }
        let aliases = bridge.discover_ssh_config_hosts().into_iter().map(|host| {
            let mut p = SftpProfile::new(host.alias);
            p.username = host.user;
            p.port = host.port;
            p
        });
        let mut hosts = Self::default();
        for (id,name) in catalog.names {
            if let Some(items) = saved.remove(&Some(id)) {
                hosts.extend(&format!("SFTP  /  {name}"), items.into_iter());
            }
        }
        if hosts.rows.is_empty() || saved.contains_key(&None) {
            let label = if hosts.rows.is_empty() { "SFTP" } else { tr("未分组") };
            hosts.extend(label, saved.remove(&None).unwrap_or_default().into_iter());
        }
        hosts.extend("~/.ssh/config", aliases);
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
        self.rows[start] = Row::Section(format!("{section}  ·  {}", self.rows.len() - start - 1).into());
    }

    fn is_empty(&self) -> bool {
        !self.rows.iter().any(|row| matches!(row, Row::Host { .. }))
    }

    // A fast scroll may replace the row under a stationary pointer between presses.
    fn press(&mut self, index: usize, clicks: usize, button: Option<bool>, files: bool) -> Option<bool> {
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
            self.ssh_sidebar = Some(Hosts::read(&bridge));
            cx.notify();
        }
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
        let Some(hosts) = &mut self.ssh_sidebar else { return; };
        let Some(files) = hosts.press(index, clicks, button, self.show_files) else { return; };
        let Some(profile) = self.ssh_sidebar.as_ref().and_then(|hosts| hosts.profile(index)) else { return; };
        if files {
            self.open_files(Some(profile.clone()), w, cx);
        } else {
            let cwd = profile
                .default_path
                .as_deref()
                .filter(|d| d.starts_with('/'))
                .unwrap_or("/");
            self.action(
                Action::Ssh(
                    terminal_args(profile),
                    Remote::from_profile(profile),
                    cwd.into(),
                ),
                w,
                cx,
            );
        }
    }

    fn host_row(index: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // GPUI stores hover state by element ID and notifies on enter/leave.
        let line = div()
            .id(("ssh-row", index))
            .h(px(48.))
            .w_full()
            .flex()
            .flex_col()
            .justify_center()
            .px(px(6.));
        match row {
            Row::Section(label) => line
                .truncate()
                .text_size(px(11.))
                .text_color(theme::accent_cyan())
                .child(label.clone()),
            Row::Host { title, address, .. } => line
                .rounded(px(6.))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                        s.launch_host(index, e.click_count, None, w, cx)
                    }),
                )
                .hover(|s| s.bg(theme::bg_hover()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                        .child(tiny_btn(
                            ("term", index),
                            "SSH",
                            cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                                s.launch_host(index, e.click_count, Some(false), w, cx)
                            }),
                        ))
                        .child(tiny_btn(
                            ("files", index),
                            "SFTP",
                            cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                                s.launch_host(index, e.click_count, Some(true), w, cx)
                            }),
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .truncate()
                        .text_color(theme::text_secondary())
                        .child(address.clone()),
                ),
        }
    }

    pub(super) fn host_list(
        &self,
        hosts: &Hosts,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let items = gpui::uniform_list(
            "ssh-hosts",
            hosts.rows.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(hosts) = &s.ssh_sidebar else {
                    return vec![];
                };
                range
                    .filter_map(|i| Some(Self::host_row(i, hosts.rows.get(i)?, cx)))
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0();
        let toolbar_icon = |id: &'static str, icon: Icon, tip: &'static str| {
            div()
                .id(id).group("sidebar-tool")
                .size(px(26.))
                .flex_none()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(hint(tip.to_string()))
                .text_color(theme::text_secondary())
                .hover(|d| d.bg(theme::bg_hover()).text_color(theme::accent_cyan()))
                .active(|d| d.bg(theme::bg_selected()))
                .child(icon.view(15.).group_hover("sidebar-tool", |i| i.text_color(theme::accent_cyan())))
        };
        let empty = hosts.is_empty();
        let (icon, target) = if self.show_files {
            (Icon::Folder, tr("双击打开 SFTP"))
        } else {
            (Icon::Terminal, tr("双击打开 SSH"))
        };
        div()
            .w(px(WIDTH)).flex_none().flex().flex_col()
            .bg(theme::bg_sidebar())
            .when(self.prefs.ssh_sidebar_right, |d|d.border_l_1())
            .when(!self.prefs.ssh_sidebar_right, |d|d.border_r_1())
            .border_color(theme::border())
            .text_size(px(13.))
            .child(
                div().flex().items_center().gap(px(4.)).h(px(40.)).flex_none()
                    .px(px(10.)).border_b_1().border_color(theme::border())
                    .child(Icon::Server.view(15.).text_color(theme::accent_cyan()))
                    .child(div().flex_1().ml(px(3.)).font_weight(gpui::FontWeight::SEMIBOLD).child("SSH"))
                    .child(div().id("ssh-manage").flex().items_center().gap(px(5.)).h(px(26.)).px(px(7.))
                        .rounded(px(6.)).text_size(px(12.)).text_color(theme::accent_cyan())
                        .cursor_pointer().hover(|d| d.bg(theme::bg_selected())).active(|d| d.opacity(0.8))
                        .child(Icon::Bookmark.view(14.).text_color(theme::accent_cyan())).child(tr("管理连接"))
                        .on_mouse_down(MouseButton::Left,cx.listener(|s,_,w,cx|s.open_files(None,w,cx))))
                    .child(toolbar_icon("ssh-refresh",Icon::Refresh,tr("刷新"))
                        .on_mouse_down(MouseButton::Left,cx.listener(|s,_,_,cx|s.load_hosts(cx))))
                    .child(toolbar_icon("ssh-close",Icon::Close,tr("关闭 SSH 侧栏 · ⌥⌘S"))
                        .on_mouse_down(MouseButton::Left,cx.listener(|s,_,w,cx|s.action(Action::Sidebar,w,cx))))
            )
            .when(empty, |d|d.child(
                div().mx(px(12.)).mt(px(16.)).p(px(14.)).rounded(px(10.))
                    .border_1().border_color(theme::border()).bg(theme::bg_surface())
                    .flex().flex_col().gap(px(10.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(Icon::Terminal.view(17.).text_color(theme::accent_cyan()))
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(tr("添加第一台主机"))))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(theme::text_secondary())
                        .child(tr("一个书签可用于 SSH 和 SFTP。也可以在 ~/.ssh/config 添加别名后刷新。")))
                    .child(div().id("ssh-first-bookmark").flex().items_center().justify_center().h(px(30.))
                        .rounded(px(6.)).gap(px(5.)).text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::bg_base()).bg(theme::accent_cyan()).cursor_pointer()
                        .hover(|b|b.opacity(0.9)).active(|b|b.opacity(0.75))
                        .child(Icon::Plus.view(15.).text_color(theme::bg_base())).child(tr("新建主机书签"))
                        .on_click(cx.listener(|s,_,w,cx|{
                            s.open_files(None,w,cx);
                            if let Some(tab)=s.files.get(s.file_index) {
                                tab.file.update(cx,|app,cx|app.new_ssh_bookmark(w,cx));
                            }
                        })))
            ))
            .when(!empty, |d|d.child(div().flex().flex_col().flex_1().min_h_0().px(px(6.)).child(items))
                .child(div().h(px(28.)).flex_none().px(px(12.)).flex().items_center().gap(px(6.))
                    .border_t_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::text_secondary())
                    .child(icon.view(14.).text_color(theme::accent_cyan())).child(target)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
