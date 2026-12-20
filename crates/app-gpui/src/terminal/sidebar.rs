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

pub(super) struct Hosts(Vec<Row>);

impl Hosts {
    fn read(bridge: &BackendBridge) -> Self {
        let saved = bridge.list_bookmarks().into_iter().filter(|p| !p.is_s3());
        let aliases = bridge.discover_ssh_config_hosts().into_iter().map(|host| {
            let mut p = SftpProfile::new(host.alias);
            p.username = host.user;
            p.port = host.port;
            p
        });
        let mut hosts = Self(Vec::new());
        hosts.extend("SFTP", saved);
        hosts.extend("~/.ssh/config", aliases);
        hosts
    }

    fn extend(&mut self, section: &str, profiles: impl Iterator<Item = SftpProfile>) {
        let start = self.0.len();
        self.0.push(Row::Section("".into()));
        self.0.extend(profiles.map(|p| {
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
        self.0[start] = Row::Section(format!("{section}  ·  {}", self.0.len() - start - 1).into());
    }

    fn profile(&self, index: usize) -> Option<&SftpProfile> {
        match self.0.get(index)? {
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
    let mut args = vec!["-t".to_string()];
    if !p.use_ssh_config {
        args.extend(["-F".into(), "/dev/null".into()]);
    } else if let Some(path) = &p.ssh_config_path {
        args.extend(["-F".into(), path.to_string_lossy().into_owned()]);
    }
    if let Some(port) = p.port {
        args.extend(["-p".into(), port.to_string()]);
    }
    if let Some(user) = p.username.as_ref().filter(|u| !u.is_empty()) {
        args.extend(["-l".into(), user.clone()]);
    }
    if let Some(key) = &p.identity_file {
        args.extend(["-i".into(), key.to_string_lossy().into_owned()]);
    }
    if p.identities_only {
        args.push("-oIdentitiesOnly=yes".into());
    }
    if !p.use_ssh_agent {
        args.push("-oIdentityAgent=none".into());
    }
    if let Some(jump) = &p.proxy_jump {
        args.extend(["-J".into(), jump.clone()]);
    }
    args.extend(["--".into(), p.host.clone()]);
    if let Some(dir) = p.default_path.as_ref().filter(|d| d.starts_with('/')) {
        args.push(format!(
            "cd {} && exec \"$SHELL\" -l",
            core_model::shell_quote_str(dir)
        ));
    }
    args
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
        let Some(files) = launch_target(clicks, button, self.show_files) else {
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
            hosts.0.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(hosts) = &s.ssh_sidebar else {
                    return vec![];
                };
                range
                    .filter_map(|i| Some(Self::host_row(i, hosts.0.get(i)?, cx)))
                    .collect()
            }),
        )
        .flex_1()
        .min_h_0();
        div()
            .w(px(WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::bg_sidebar())
            .p(px(8.))
            .gap(px(6.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(Icon::Server.view(15.).text_color(theme::accent_cyan()))
                    .child(div().flex_1().child("SSH"))
                    .child(theme::kbd_chip("⌥⌘S"))
                    .child(tiny_btn(
                        "ssh-manage",
                        tr("管理连接"),
                        cx.listener(|s, _, w, cx| s.open_files(None, w, cx)),
                    ))
                    .child(tiny_btn(
                        "ssh-refresh",
                        "↻",
                        cx.listener(|s, _, _, cx| s.load_hosts(cx)),
                    ))
                    .child(tiny_btn(
                        "ssh-close",
                        "×",
                        cx.listener(|s, _, w, cx| s.action(Action::Sidebar, w, cx)),
                    )),
            )
            .child(items)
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
    fn virtual_rows_keep_section_offsets_and_connection_details() {
        let mut hosts = Hosts(Vec::new());
        hosts.extend(
            "SFTP",
            (0..1000).map(|i| SftpProfile::new(format!("host-{i}"))),
        );
        hosts.extend("config", std::iter::once(SftpProfile::new("alias")));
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
