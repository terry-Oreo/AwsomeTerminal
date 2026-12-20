//! A single SSH launcher for both workspace pages. The bookmark popup owns edits.
use super::*;
use crate::app::tiny_btn;
use core_model::SftpProfile;

pub(super) const WIDTH: f32 = 252.;

pub(super) struct Hosts {
    saved: Vec<SftpProfile>,
    aliases: Vec<SftpProfile>,
}

impl Hosts {
    fn read(bridge: &BackendBridge) -> Self {
        let saved = bridge
            .list_bookmarks()
            .into_iter()
            .filter(|p| !p.is_s3())
            .collect();
        let aliases = bridge
            .discover_ssh_config_hosts()
            .into_iter()
            .map(|host| {
                let mut p = SftpProfile::new(host.alias);
                p.username = host.user;
                p.port = host.port;
                p
            })
            .collect();
        Self { saved, aliases }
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

    pub(super) fn host_list(
        &self,
        hosts: &Hosts,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut items = div().id("ssh-hosts").flex_1().min_h_0().overflow_y_scroll();
        for (name, profiles) in [("SFTP", &hosts.saved), ("~/.ssh/config", &hosts.aliases)] {
            items = items.child(
                div()
                    .p(px(6.))
                    .text_size(px(11.))
                    .text_color(theme::accent_cyan())
                    .child(format!("{name}  ·  {}", profiles.len())),
            );
            for (index, p) in profiles.iter().enumerate() {
                let id = format!("{name}-{index}");
                let ssh = p.clone();
                let files = p.clone();
                let mut addr = p.host.clone();
                if let Some(user) = &p.username {
                    addr = format!("{user}@{addr}");
                }
                if let Some(port) = p.port {
                    addr = format!("{addr}:{port}");
                }
                items = items.child(
                    div()
                        .p(px(6.))
                        .rounded(px(6.))
                        .hover(|s| s.bg(theme::bg_hover()))
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .items_center()
                                .child(div().flex_1().truncate().child(p.nickname.clone()))
                                .child(tiny_btn(
                                    gpui::SharedString::from(format!("term-{id}")),
                                    "SSH",
                                    cx.listener(move |s, _, w, cx| {
                                        let cwd = ssh
                                            .default_path
                                            .as_deref()
                                            .filter(|d| d.starts_with('/'))
                                            .unwrap_or("/");
                                        s.action(
                                            Action::Ssh(
                                                terminal_args(&ssh),
                                                Remote::from_profile(&ssh),
                                                cwd.into(),
                                            ),
                                            w,
                                            cx,
                                        );
                                    }),
                                ))
                                .child(tiny_btn(
                                    gpui::SharedString::from(format!("files-{id}")),
                                    "SFTP",
                                    cx.listener(move |s, _, w, cx| {
                                        s.open_files(Some(files.clone()), w, cx)
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .truncate()
                                .text_color(theme::text_secondary())
                                .child(addr),
                        ),
                );
            }
        }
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
