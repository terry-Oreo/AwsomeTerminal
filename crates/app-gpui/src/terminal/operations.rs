//! Explicit session operations. A broadcast is a single reviewed submission,
//! never a persistent keyboard fan-out or an MCP grant.
use super::*;
use crate::{app::tiny_btn, text_input::TextInput};
use core_model::SftpProfile;
use restore::Snapshot;
use std::{collections::BTreeMap, io};
use uuid::Uuid;

type Layouts = BTreeMap<String, Vec<Snapshot>>;

fn layouts_path() -> PathBuf {
    Preferences::path().with_file_name("named-workspaces.json")
}

fn read_layouts(path: &std::path::Path) -> anyhow::Result<Layouts> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Layouts::new()),
        Err(e) => Err(e.into()),
    }
}

fn address(user: Option<&str>, host: &str, port: Option<u16>) -> String {
    let user = user.map(|u| format!("{u}@")).unwrap_or_default();
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    format!("{user}{host}{port}").replace(char::is_control, "")
}

pub(super) fn tmux_args(profile: &SftpProfile, name: &str) -> io::Result<Vec<String>> {
    if name.is_empty()
        || name.len() > 64
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            tf!(
                "名称限 1–64 个英文字母、数字、下划线或短横线，不能以短横线开头。",
                "Use 1–64 letters, digits, underscores or hyphens. No leading hyphen."
            ),
        ));
    }
    let mut args = proto_sftp::ssh_config::terminal_args(profile, None);
    // Always request a terminal. Do not disconnect clients already attached elsewhere.
    args.push(format!("exec tmux new-session -A -s {name}"));
    Ok(args)
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Target {
    session: Uuid,
    label: String,
    shell_host: Option<(String, String)>,
}

fn target_for(tab: usize, index: usize, pane: &Pane) -> Target {
    let endpoint = pane
        .active_remote()
        .map(|p| address(p.username.as_deref(), &p.host, p.port))
        .unwrap_or_else(|| tr("本地终端").to_owned());
    Target {
        session: pane.session.id,
        label: format!(
            "{}.{}   {endpoint}   ·   {}",
            tab + 1,
            index + 1,
            pane.title
        ),
        shell_host: pane.shell.host.clone(),
    }
}

fn broadcast_bytes(command: &str) -> Option<Vec<u8>> {
    if command.trim().is_empty() || command.len() > 4096 || command.chars().any(char::is_control) {
        return None;
    }
    let mut data = command.as_bytes().to_vec();
    data.push(b'\r');
    Some(data)
}

fn validate_targets(selected: &[Target], live: &[Target]) -> bool {
    !selected.is_empty()
        && selected.iter().enumerate().all(|(i, t)| {
            live.contains(t) && !selected[..i].iter().any(|other| other.session == t.session)
        })
}

fn send_selected<'a>(
    sessions: impl Iterator<Item = &'a Session>,
    selected: &[Target],
    bytes: &[u8],
) -> usize {
    sessions
        .filter(|p| selected.iter().any(|t| t.session == p.id))
        .filter(|p| p.try_send_bytes(bytes).is_ok())
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OperationCommand {
    Previous,
    Next,
    ToggleTarget,
    Save,
    Open,
    Delete,
    Submit,
    Cancel,
}

fn adjacent_row(current: Option<usize>, len: usize, previous: bool) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(if previous {
        current.map_or(last, |i| i.saturating_sub(1))
    } else {
        current.map_or(0, |i| (i + 1).min(last))
    })
}

fn toggle_target(selected: &mut Vec<Target>, target: &Target) {
    let on = selected.contains(target);
    selected.retain(|t| t.session != target.session);
    if !on {
        selected.push(target.clone());
    }
}

enum Mode {
    Named(Vec<(String, usize)>),
    Broadcast(Vec<Target>),
    Tmux(Arc<SftpProfile>),
}

pub(super) struct Panel {
    mode: Mode,
    // Keep the actual target: a closed pane can shift every index below it.
    cursor: Option<Target>,
    scroll: gpui::ScrollHandle,
    pub(super) input: Entity<TextInput>,
    message: String,
}

impl Workspace {
    fn panel(
        &mut self,
        mode: Mode,
        hint: String,
        initial: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| TextInput::new(hint, cx).with_value(initial));
        self.tab_menu = None;
        self.picker = None;
        self.rename = None;
        self.marked.clear();
        w.focus(&input.focus_handle(cx), cx);
        self.operations = Some(Panel {
            mode,
            cursor: None,
            scroll: Default::default(),
            input,
            message: String::new(),
        });
        cx.notify();
    }

    pub(super) fn operation_command(
        &mut self,
        cmd: OperationCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use OperationCommand::*;
        let Some(panel) = &self.operations else {
            return;
        };
        if panel.input.read(cx).composing() {
            return;
        }
        match cmd {
            Cancel => self.dismiss_operations(w, cx),
            Submit => self.submit_operation(w, cx),
            Save if matches!(panel.mode, Mode::Named(_)) => self.submit_operation(w, cx),
            Open | Delete => {
                let Mode::Named(rows) = &panel.mode else {
                    return;
                };
                let name = panel.input.read(cx).value().trim();
                if rows.iter().any(|(n, _)| n == name) {
                    self.select_layout(name.to_owned(), cmd == Delete, w, cx);
                } else {
                    self.panel_message(
                        tf!("请输入已有的工作区名称", "Enter an existing workspace name"),
                        cx,
                    );
                }
            }
            Previous | Next => {
                let previous = cmd == Previous;
                match &panel.mode {
                    Mode::Named(rows) => {
                        let name = panel.input.read(cx).value().trim();
                        let current = rows.iter().position(|(n, _)| n == name);
                        let Some(i) = adjacent_row(current, rows.len(), previous) else {
                            return;
                        };
                        panel.scroll.scroll_to_item(i);
                        panel.input.update(cx, |input, cx| {
                            input.focus_and_select(Some(&rows[i].0), w, cx)
                        });
                    }
                    Mode::Broadcast(_) => {
                        let targets = self.live_targets();
                        let current = targets
                            .iter()
                            .position(|t| Some(t) == panel.cursor.as_ref());
                        let Some(i) = adjacent_row(current, targets.len(), previous) else {
                            return;
                        };
                        panel.scroll.scroll_to_item(i);
                        if let Some(panel) = self.operations.as_mut() {
                            panel.cursor = Some(targets[i].clone());
                        }
                    }
                    Mode::Tmux(_) => return,
                }
                cx.notify();
            }
            ToggleTarget => {
                let Some(target) = panel.cursor.clone() else {
                    return;
                };
                self.toggle_broadcast_target(&target, cx);
            }
            _ => {}
        }
    }

    fn toggle_broadcast_target(&mut self, target: &Target, cx: &mut Context<Self>) {
        if !self.live_targets().contains(target) {
            return;
        }
        if let Some(Panel {
            mode: Mode::Broadcast(chosen),
            cursor,
            message,
            ..
        }) = &mut self.operations
        {
            toggle_target(chosen, target);
            *cursor = Some(target.clone());
            message.clear();
            cx.notify();
        }
    }

    pub(super) fn dismiss_operations(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.operations = None;
        self.focus_page(w, cx);
    }

    fn panel_message(&mut self, message: impl ToString, cx: &mut Context<Self>) {
        if let Some(panel) = self.operations.as_mut() {
            panel.message = message.to_string();
        } else {
            self.error = Some(message.to_string());
        }
        cx.notify();
    }

    pub(super) fn named_layouts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match read_layouts(&layouts_path()) {
            Ok(layouts) => self.panel(
                Mode::Named(layouts.into_iter().map(|(n, l)| (n, l.len())).collect()),
                tf!("工作区名称", "Workspace name"),
                String::new(),
                w,
                cx,
            ),
            Err(e) => self.panel_message(e, cx),
        }
    }

    pub(super) fn reject_command_paste(&mut self, cx: &mut Context<Self>) -> bool {
        if matches!(
            &self.operations,
            Some(Panel {
                mode: Mode::Broadcast(_),
                ..
            })
        ) && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            && text.chars().any(char::is_control)
        {
            self.panel_message(
                tf!(
                    "已拒绝粘贴含换行或控制字符的命令。",
                    "Cannot paste commands containing line breaks or control characters."
                ),
                cx,
            );
            return true;
        }
        false
    }

    pub(super) fn broadcast_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.panel(
            Mode::Broadcast(Vec::new()),
            tf!(
                "单行命令 · 不会自动发送",
                "Single command · review before sending"
            ),
            String::new(),
            w,
            cx,
        );
    }

    pub(super) fn tmux_panel(
        &mut self,
        profile: Option<SftpProfile>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut name = "oreoterm".to_string();
        let profile = if let Some(p) = profile {
            p
        } else {
            let Some(remote) = self.current().and_then(|p| p.remote.clone()) else {
                self.ssh_sidebar = None;
                self.load_hosts(cx);
                self.error = Some(tf!(
                    "请在 SSH 侧栏选择主机，再点底部的 tmux",
                    "Select a host in the SSH sidebar, then choose tmux at the bottom"
                ));
                cx.notify();
                return;
            };
            let Some(bridge) = self.backend(cx) else {
                return;
            };
            if let Some(n) = &remote.tmux {
                name = n.clone();
            }
            remote.profile(&bridge)
        };
        self.panel(
            Mode::Tmux(Arc::new(profile)),
            tf!("远端 tmux 会话名", "Remote tmux session"),
            name,
            w,
            cx,
        );
    }

    fn confirm_operation(
        &self,
        question: String,
        detail: String,
        w: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(panel) = &self.operations else {
            return;
        };
        let id = panel.input.entity_id();
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            &question,
            Some(&detail),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new(tr("继续")),
            ],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update_in(cx, |s, w, cx| {
                    if s.operations
                        .as_ref()
                        .is_some_and(|p| p.input.entity_id() == id)
                    {
                        run(s, w, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn store_layout(&mut self, name: String, delete: bool, w: &mut Window, cx: &mut Context<Self>) {
        let result = (|| -> anyhow::Result<()> {
            let path = layouts_path();
            let mut layouts = read_layouts(&path)?;
            if delete {
                layouts.remove(&name);
            } else {
                let mut snapshots = Vec::new();
                if !self.tabs.is_empty() {
                    snapshots.push(self.capture_layout(w));
                }
                for handle in cx.windows() {
                    if handle == self.main_window {
                        continue;
                    }
                    if let Some(win) = handle.downcast::<Self>()
                        && let Some(snapshot) = win.update(cx, |s, w, _| {
                            (!s.tabs.is_empty()).then(|| s.capture_layout(w))
                        })?
                    {
                        snapshots.push(snapshot);
                    }
                }
                anyhow::ensure!(!snapshots.is_empty(), "{}", tr("没有运行中的终端会话"));
                for s in &mut snapshots {
                    s.as_template();
                }
                layouts.insert(name, snapshots);
            }
            appearance::write_json(path, &layouts)
        })();
        match result {
            Ok(()) => self.named_layouts(w, cx),
            Err(e) => self.panel_message(e, cx),
        }
    }

    fn select_layout(
        &mut self,
        name: String,
        delete: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delete {
            self.confirm_operation(
                tf!("删除工作区「{name}」？", "Delete workspace “{name}”?"),
                tf!("现有窗口将保持打开。", "Open windows are unaffected."),
                w,
                cx,
                move |s, w, cx| s.store_layout(name, true, w, cx),
            );
            return;
        }
        let mut snapshots = match read_layouts(&layouts_path()) {
            Ok(mut data) => data.remove(&name).unwrap_or_default(),
            Err(e) => {
                self.panel_message(e, cx);
                return;
            }
        };
        if snapshots.is_empty() || !snapshots.iter().all(Snapshot::valid) {
            self.panel_message(
                tf!("工作区不存在或布局无效", "Workspace missing or invalid"),
                cx,
            );
            return;
        }
        let mut detail = tf!(
            "新开 {} 个窗口，保留当前会话。",
            "Open {} new windows and keep current sessions.",
            snapshots.len()
        );
        for snapshot in &mut snapshots {
            snapshot.as_template();
            for r in snapshot.targets() {
                detail.push_str(&format!(
                    "\nSSH   {}  {}",
                    address(r.username.as_deref(), &r.host, r.port),
                    r.tmux
                        .as_ref()
                        .map(|n| format!("tmux · {n}"))
                        .unwrap_or_default()
                ));
            }
        }
        self.confirm_operation(
            tf!("打开工作区「{name}」？", "Open workspace “{name}”?"),
            detail,
            w,
            cx,
            move |s, w, cx| {
                s.dismiss_operations(w, cx);
                for snapshot in snapshots {
                    let mut b = snapshot.bounds();
                    if !cx.displays().iter().any(|d| {
                        d.bounds()
                            .contains(&gpui::point(b.left() + px(80.), b.top() + px(16.)))
                    }) {
                        b = Bounds::centered(None, w.viewport_size(), cx);
                    }
                    let bridge = s.bridge.clone();
                    let prefs = s.prefs.clone();
                    let task =
                        cx.open_window(crate::workspace_options(&prefs, b), move |window, cx| {
                            cx.new(|cx| Self::new(bridge, prefs, Some(snapshot), window, cx))
                        });
                    cx.spawn(async move |owner, cx| {
                        if let Err(e) = task.await {
                            let _ = owner.update(cx, |s, cx| s.panel_message(e, cx));
                        }
                    })
                    .detach();
                }
            },
        );
    }

    fn clear_targets(&mut self) {
        if let Some(Panel {
            mode: Mode::Broadcast(selected),
            ..
        }) = &mut self.operations
        {
            selected.clear();
        }
    }

    fn live_targets(&self) -> Vec<Target> {
        self.tabs
            .iter()
            .enumerate()
            .flat_map(|(t, tab)| {
                tab.panes
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| !p.exited)
                    .map(move |(i, p)| target_for(t, i, p))
            })
            .collect()
    }

    fn submit_operation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.operations.as_ref() else {
            return;
        };
        if panel.input.read(cx).composing() {
            return;
        }
        let value = panel.input.read(cx).value().to_owned();
        let name = value.trim().to_owned();
        match &panel.mode {
            Mode::Named(_) => {
                let layouts = match read_layouts(&layouts_path()) {
                    Ok(layouts) => layouts,
                    Err(e) => {
                        self.panel_message(e, cx);
                        return;
                    }
                };
                if name.is_empty()
                    || name.chars().count() > 80
                    || name.chars().any(char::is_control)
                {
                    self.panel_message(
                        tf!(
                            "请输入 1–80 个字符的工作区名称",
                            "Enter a workspace name of 1–80 characters"
                        ),
                        cx,
                    );
                } else if layouts.contains_key(&name) {
                    self.confirm_operation(
                        tf!("替换工作区「{name}」？", "Replace workspace “{name}”?"),
                        tf!(
                            "保存所有终端窗口的当前布局。",
                            "Save the current layout of all terminal windows."
                        ),
                        w,
                        cx,
                        move |s, w, cx| s.store_layout(name, false, w, cx),
                    );
                } else {
                    self.store_layout(name, false, w, cx);
                }
            }
            Mode::Tmux(profile) => match tmux_args(profile, &name) {
                Ok(args) => {
                    let action = Action::Ssh(args, profile.clone(), None, Some(name));
                    self.dismiss_operations(w, cx);
                    self.action(action, w, cx);
                }
                Err(e) => self.panel_message(e, cx),
            },
            Mode::Broadcast(selected) => {
                let Some(bytes) = broadcast_bytes(&value) else {
                    self.panel_message(
                        tf!(
                            "请输入单行命令，最多 4096 字节",
                            "Enter a single command of at most 4096 bytes"
                        ),
                        cx,
                    );
                    return;
                };
                let selected = selected.clone();
                if !validate_targets(&selected, &self.live_targets()) {
                    self.clear_targets();
                    self.panel_message(
                        tf!(
                            "请选择运行中的分屏，目标变化时请重新选择",
                            "Select live panes again if targets have changed"
                        ),
                        cx,
                    );
                    return;
                }
                let labels = selected
                    .iter()
                    .map(|t| t.label.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.confirm_operation(
                    tf!(
                        "向 {} 个分屏发送命令并回车？",
                        "Send command and Return to {} panes?",
                        selected.len()
                    ),
                    tf!(
                        "{value}\n\n{labels}\n\n请确认目标停在空白命令提示符。",
                        "{value}\n\n{labels}\n\nCheck for empty shell prompts before continuing."
                    ),
                    w,
                    cx,
                    move |s, w, cx| {
                        if !validate_targets(&selected, &s.live_targets()) {
                            s.clear_targets();
                            s.panel_message(
                                tf!("目标已变化，未发送命令", "Target changed. No command sent."),
                                cx,
                            );
                            return;
                        }
                        let count = send_selected(
                            s.tabs.iter().flat_map(|t| &t.panes).map(|p| &p.session),
                            &selected,
                            &bytes,
                        );
                        s.dismiss_operations(w, cx);
                        s.panel_message(
                            tf!(
                                "命令已排队 {count}/{} · 请核对各分屏输出",
                                "Queued {count}/{} · Check output in each pane",
                                selected.len()
                            ),
                            cx,
                        );
                    },
                );
            }
        }
    }

    pub(super) fn operations_view(
        &self,
        panel: &Panel,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut list = div()
            .id("session-targets")
            .track_scroll(&panel.scroll)
            .max_h(px(256.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.));
        let (icon, title, help, submit) = match &panel.mode {
            Mode::Named(rows) => {
                for (i, (name, count)) in rows.iter().enumerate() {
                    let open = name.clone();
                    let delete = name.clone();
                    list = list.child(
                        div()
                            .id(("layout-row", i))
                            .when(name == panel.input.read(cx).value().trim(), |d| {
                                d.bg(theme::bg_selected())
                            })
                            .h(px(38.))
                            .px(px(8.))
                            .rounded(px(7.))
                            .hover(|d| d.bg(theme::bg_hover()))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(Icon::Split.view(15.))
                            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme::text_secondary())
                                    .child(tf!("{count} 个窗口", "{count} windows")),
                            )
                            .child(tiny_btn(
                                ("layout-open", i),
                                tf!("打开", "Open"),
                                cx.listener(move |s, _, w, cx| {
                                    s.select_layout(open.clone(), false, w, cx)
                                }),
                            ))
                            .child(
                                div()
                                    .id(("layout-delete", i))
                                    .group("delete-layout")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(24.))
                                    .rounded(px(5.))
                                    .cursor_pointer()
                                    .tooltip(tabs::hint(tr("删除")))
                                    .hover(|d| d.bg(theme::tint(theme::accent_red(), 0.10)))
                                    .child(
                                        Icon::Trash.view(15.).group_hover("delete-layout", |i| {
                                            i.text_color(theme::accent_red())
                                        }),
                                    )
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.select_layout(delete.clone(), true, w, cx)
                                    })),
                            ),
                    );
                }
                (
                    Icon::Split,
                    tr("命名工作区…"),
                    tf!(
                        "保存所有终端窗口、标签、分屏和 SSH 目标。打开时创建新会话。",
                        "Save terminal windows, tabs, panes and SSH targets. Opening starts new sessions."
                    ),
                    tf!("保存当前布局", "Save current layout"),
                )
            }
            Mode::Broadcast(selected) => {
                let live = self.live_targets();
                if live.is_empty() {
                    list = list.child(
                        div()
                            .py(px(12.))
                            .text_color(theme::text_muted())
                            .child(tf!("没有运行中的终端分屏", "No running terminal panes")),
                    );
                }
                for (i, target) in live.into_iter().enumerate() {
                    let on = selected.contains(&target);
                    list = list.child(
                        div()
                            .id(("broadcast-target", i))
                            .border_1()
                            .border_color(if panel.cursor.as_ref() == Some(&target) {
                                theme::accent_cyan()
                            } else {
                                gpui::rgba(0)
                            })
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(7.))
                            .px(px(10.))
                            .h(px(34.))
                            .tooltip(tabs::hint(target.label.clone()))
                            .cursor_pointer()
                            .when(on, |d| d.bg(theme::bg_selected()))
                            .when(!on, |d| d.hover(|d| d.bg(theme::bg_hover())))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(15.))
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(on, |d| {
                                        d.bg(theme::accent_cyan()).child(
                                            Icon::Check.view(13.).text_color(theme::on_accent()),
                                        )
                                    })
                                    .when(!on, |d| d.border_1().border_color(theme::text_muted())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(target.label.clone()),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, _, _, cx| {
                                    s.toggle_broadcast_target(&target, cx);
                                }),
                            ),
                    );
                }
                (
                    Icon::Network,
                    tr("批量命令广播…"),
                    tf!(
                        "仅发送一次。请先确认各分屏的主机和前台程序，勿输入密码。",
                        "Send once. Check each host and foreground program. Do not enter passwords."
                    ),
                    tf!(
                        "核对命令与目标 ({})",
                        "Review command and targets ({})",
                        selected.len()
                    ),
                )
            }
            Mode::Tmux(p) => {
                let host = address(p.username.as_deref(), &p.host, p.port);
                list = list.child(
                    div()
                        .id("tmux-host")
                        .flex()
                        .gap(px(8.))
                        .items_center()
                        .tooltip(tabs::hint(host.clone()))
                        .child(Icon::Server.view(15.))
                        .child(div().min_w_0().truncate().child(host)),
                );
                (
                    Icon::Terminal,
                    tr("SSH 与 tmux…"),
                    tf!(
                        "需要远端已安装 tmux。断线后在同一主机输入相同会话名即可重新连接。",
                        "Requires tmux on the remote host. Reconnect with the same host and session name."
                    ),
                    tf!("新建或重新连接", "Create or reattach"),
                )
            }
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::modal_backdrop())
            .child(
                div()
                    .w(px(554.))
                    .p(px(22.))
                    .rounded(px(14.))
                    .bg(theme::bg_surface())
                    .shadow_lg()
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .text_size(px(13.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child(icon.view(19.).text_color(theme::accent_cyan()))
                            .child(div().flex_1().child(title.trim_end_matches('…')))
                            .child(
                                crate::icons::popup_close("exit-operation").on_click(
                                    cx.listener(|s, _, w, cx| s.dismiss_operations(w, cx)),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .line_height(px(20.))
                            .text_color(theme::text_secondary())
                            .child(help),
                    )
                    .when(
                        !matches!(&panel.mode, Mode::Named(rows) if rows.is_empty()),
                        |d| d.child(list),
                    )
                    .child(panel.input.clone())
                    .when(!panel.message.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(theme::accent_amber())
                                .child(panel.message.clone()),
                        )
                    })
                    .child(
                        div().flex().items_center().justify_end().mt(px(4.)).child(
                            div()
                                .id("session-submit")
                                .px(px(14.))
                                .h(px(30.))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .rounded(px(7.))
                                .bg(theme::accent_cyan())
                                .text_color(theme::on_accent())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .hover(|d| d.opacity(0.85))
                                .child(submit)
                                .on_click(cx.listener(|s, _, w, cx| s.submit_operation(w, cx))),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operation_shortcuts_require_an_explicit_live_row() {
        assert_eq!(adjacent_row(None, 0, false), None);
        assert_eq!(adjacent_row(None, 3, true), Some(2));
        assert_eq!(adjacent_row(None, 3, false), Some(0));
        assert_eq!(adjacent_row(Some(0), 3, true), Some(0));
        assert_eq!(adjacent_row(Some(1), 3, false), Some(2));
        let target = Target {
            session: Uuid::new_v4(),
            label: "dev".into(),
            shell_host: None,
        };
        let changed = Target {
            label: "prod".into(),
            ..target.clone()
        };
        let mut selected = vec![];
        toggle_target(&mut selected, &target);
        assert!(!validate_targets(&selected, std::slice::from_ref(&changed)));
        toggle_target(&mut selected, &changed);
        assert_eq!(selected, [changed.clone()]);
        toggle_target(&mut selected, &changed);
        assert!(selected.is_empty());
    }

    #[test]
    fn broadcast_requires_stable_unique_live_targets_and_one_command() {
        let first = Target {
            session: Uuid::new_v4(),
            label: "1.1 staging".into(),
            shell_host: None,
        };
        let other = Target {
            session: Uuid::new_v4(),
            ..first.clone()
        };
        let selected = std::slice::from_ref(&first);
        assert!(validate_targets(selected, &[first.clone(), other.clone()]));
        assert!(!validate_targets(selected, &[other]));
        assert!(!validate_targets(&[], selected));
        assert!(!validate_targets(&[first.clone(), first.clone()], selected));
        assert!(!validate_targets(
            selected,
            &[Target {
                shell_host: Some(("user".into(), "changed".into())),
                ..first.clone()
            }]
        ));
        for text in ["", "  ", "pwd\rdate", "a\nb", "a\u{1b}b", &"x".repeat(4097)] {
            assert!(broadcast_bytes(text).is_none());
        }
        assert_eq!(
            broadcast_bytes("echo 中文").unwrap(),
            "echo 中文\r".as_bytes()
        );
    }
    #[test]
    fn broadcast_queues_one_frame_only_for_selected_sessions() {
        use std::{
            io::{Read, Write},
            os::unix::net::UnixStream,
            time::Duration,
        };
        let mut pipes = Vec::new();
        let mut sessions = Vec::new();
        for _ in 0..3 {
            let (mut pipe, client) = UnixStream::pair().unwrap();
            pipe.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            pipe.write_all(&[0; 4]).unwrap();
            let (session, _rx) = Session::connect(Uuid::new_v4(), client, false, 1000).unwrap();
            let mut keep = [0];
            pipe.read_exact(&mut keep).unwrap();
            assert_eq!(keep, [4]);
            sessions.push(session);
            pipes.push(pipe);
        }
        let chosen = [0, 2].map(|i| Target {
            session: sessions[i].id,
            label: i.to_string(),
            shell_host: None,
        });
        assert_eq!(
            send_selected(sessions.iter(), &chosen, &broadcast_bytes("pwd").unwrap()),
            2
        );
        for (i, (session, mut pipe)) in sessions.iter().zip(pipes).enumerate() {
            session.close();
            let mut frame = vec![0; if i == 1 { 1 } else { 8 }];
            pipe.read_exact(&mut frame).unwrap();
            if i == 1 {
                assert_eq!(frame, [0]);
            } else {
                assert_eq!(&frame, b"\x01\x00\x04pwd\r\x00");
            }
        }
    }
    #[test]
    fn tmux_uses_ssh_options_and_validates_session_name() {
        let mut p = SftpProfile::new("lab");
        p.username = Some("alice".into());
        p.proxy_jump = Some("edge".into());
        p.set_ssh_key_only(true);
        let a = tmux_args(&p, "work_2-a").unwrap();
        assert_eq!(
            a,
            [
                "-t",
                "-l",
                "alice",
                "-oPreferredAuthentications=publickey",
                "-J",
                "edge",
                "--",
                "lab",
                "exec tmux new-session -A -s work_2-a"
            ]
        );
        for name in [
            "",
            "-d",
            "a.b",
            "a:b",
            "a b",
            "x;ls",
            "a\n",
            &"a".repeat(65),
        ] {
            assert!(tmux_args(&p, name).is_err());
        }
    }
    #[test]
    fn named_layouts_do_not_reattach_or_save_credentials() {
        let id = Uuid::new_v4();
        let mut snap:Snapshot=serde_json::from_value(serde_json::json!({
            "active":0,"width":1000,"height":700,"x":5,"y":6,
            "tabs":[{"layout":{"Pane":0},"profile":1,"active":0,"name":"build",
                "panes":[{"id":id,"cwd":"/tmp","remote":{"id":Uuid::new_v4(),"host":"lab","nickname":"server","tmux":"jobs","key_only":true}}]}]
        })).unwrap();
        assert!(snap.valid());
        snap.as_template();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let layouts = Layouts::from([("研发".into(), vec![snap])]);
        appearance::write_json(path.clone(), &layouts).unwrap();
        let data = std::fs::read_to_string(&path).unwrap();
        assert!(!data.contains(&id.to_string()) && !data.contains("password"));
        let named = read_layouts(&path).unwrap();
        let remote = named["研发"][0].targets().next().unwrap();
        assert_eq!(remote.tmux.as_deref(), Some("jobs"));
        assert!(remote.key_only);
        std::fs::write(&path, b"broken").unwrap();
        assert!(read_layouts(&path).is_err());
    }
}
