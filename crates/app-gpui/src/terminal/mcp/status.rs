//! Both transports are request based. A listening endpoint alone says nothing
//! about whether a client has successfully reached the workspace.
use super::sessions::Scope;
use crate::{
    i18n::tr,
    icons::Icon,
    terminal::{Tab, Workspace, settings::switch_control, tabs},
    theme,
};
use gpui::{App, Context, div, prelude::*, px};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const ACTIVE_FOR: Duration = Duration::from_secs(30);

#[derive(Default, Clone)]
pub(super) struct Activity {
    last: Rc<Cell<Option<Instant>>>,
    last_list: Rc<Cell<Option<Instant>>>,
}

impl Activity {
    pub(super) fn record(&self, listed: bool, cx: &mut gpui::App) {
        let now = Instant::now();
        if listed {
            self.last_list.set(Some(now));
        }
        let previous = self.last.replace(Some(now));
        cx.refresh_windows();
        if previous.is_some_and(|t| t.elapsed() < ACTIVE_FOR) {
            return;
        }
        // A burst of requests needs just one expiry timer, even without cursor blinking.
        let last = Rc::downgrade(&self.last);
        cx.spawn(async move |cx| {
            loop {
                let Some(time) = last.upgrade().and_then(|v| v.get()) else {
                    break;
                };
                let Some(delay) = ACTIVE_FOR.checked_sub(time.elapsed()) else {
                    cx.update(|cx| cx.refresh_windows());
                    break;
                };
                cx.background_executor().timer(delay).await;
            }
        })
        .detach();
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::terminal) enum State {
    Off,
    Ready,
    Active,
    Idle,
}

impl State {
    fn from_activity(enabled: bool, age: Option<Duration>) -> Self {
        match (enabled, age) {
            (false, _) => Self::Off,
            (_, None) => Self::Ready,
            (_, Some(age)) if age < ACTIVE_FOR => Self::Active,
            _ => Self::Idle,
        }
    }

    pub(in crate::terminal) fn label(self) -> &'static str {
        tr(match self {
            Self::Off => "未开启",
            Self::Ready => "待请求",
            Self::Active => "活跃",
            Self::Idle => "空闲",
        })
    }

    pub(in crate::terminal) fn color(self) -> gpui::Rgba {
        match self {
            Self::Off => theme::text_muted(),
            Self::Ready => theme::accent_cyan(),
            Self::Active => theme::accent_green(),
            Self::Idle => theme::text_secondary(),
        }
    }
}

impl Workspace {
    pub(in crate::terminal) fn last_session_list(
        &self,
        http: bool,
        cx: &gpui::App,
    ) -> Option<Instant> {
        let (local, remote) = super::sessions::activities(cx)?;
        if http { remote } else { local }.last_list.get()
    }

    pub(in crate::terminal) fn mcp_status(&self, cx: &gpui::App) -> (State, Option<&'static str>) {
        let Some((stdio, http)) = super::sessions::activities(cx) else {
            return (State::Off, None);
        };
        let (stdio, http) = (stdio.last.get(), http.last.get());
        let transport = match (stdio, http) {
            (None, None) => None,
            _ if http > stdio => Some("HTTP"),
            _ => Some("stdio"),
        };
        let state = State::from_activity(true, stdio.max(http).map(|t| t.elapsed()));
        (state, transport)
    }

    fn visit_mcp_tabs(&self, cx: &App, mut visit: impl FnMut(usize, usize, &Tab)) {
        // The currently rendering entity cannot be borrowed through its own handle.
        let mut index = 0;
        let mut add = |workspace: &Workspace| {
            index += 1;
            for (i, tab) in workspace.tabs.iter().enumerate() {
                if tab.panes.iter().any(|p| !p.exited) {
                    visit(index, i + 1, tab);
                }
            }
        };
        add(self);
        for window in cx.windows() {
            if window != self.main_window
                && let Some(handle) = window.downcast::<Workspace>()
                && let Ok(other) = handle.read(cx)
            {
                add(other);
            }
        }
    }

    fn mcp_counts(&self, cx: &App) -> (usize, usize) {
        let scope = cx.global::<Scope>();
        let (mut granted, mut total) = (0, 0);
        self.visit_mcp_tabs(cx, |_, _, tab| {
            total += 1;
            if tab.panes.iter().any(|p| scope.allows(tab, p)) {
                granted += 1;
            }
        });
        (granted, total)
    }

    pub(in crate::terminal) fn mcp_access_summary(&self, cx: &App) -> String {
        let (n, total) = self.mcp_counts(cx);
        if cx.global::<Scope>().0.is_none() {
            tf!(
                "全部标签 · 当前 {total} 个，包括之后新建的标签和分屏。",
                "All tabs ({total}), including future tabs and splits."
            )
        } else if n == 0 {
            tf!(
                "尚无匹配的授权。请从终端底栏的 MCP 重新选择标签。",
                "No matching grants. Select tabs in MCP on the terminal status bar."
            )
        } else {
            tf!(
                "指定标签 · {n}/{total} 个。新增或重开的分屏需要重新授权。",
                "Selected tabs · {n}/{total}. New or restarted panes require approval."
            )
        }
    }

    fn update_mcp_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.prefs.mcp_tabs.clone_from(&scope.0);
        cx.set_global(scope);
        self.error = None;
        self.save(cx, None);
        cx.refresh_windows();
    }

    fn grant_tab(&mut self, id: Uuid, sessions: &[Uuid], cx: &mut Context<Self>) {
        let Some(mut tabs) = cx.global::<Scope>().0.clone() else {
            return;
        };
        if sessions.is_empty() {
            tabs.remove(&id);
        } else {
            tabs.insert(id, sessions.to_vec());
        }
        self.update_mcp_scope(Scope(Some(tabs)), cx);
    }

    fn mcp_tab_row(&self, wi: usize, ti: usize, tab: &Tab, cx: &Context<Self>) -> gpui::Div {
        let id = tab.mcp_id;
        let scope = cx.global::<Scope>();
        let sessions: Vec<Uuid> = tab
            .panes
            .iter()
            .filter(|p| !p.exited)
            .map(|p| p.mcp_id)
            .collect();
        let count = tab.panes.iter().filter(|p| scope.allows(tab, p)).count();
        let total = sessions.len();
        let full = count == total;
        let partial = count > 0 && !full;
        let p = &tab.panes[tab.active];
        let name = tab
            .name
            .clone()
            .or_else(|| p.active_remote().map(|r| r.nickname.clone()))
            .or_else(|| {
                p.active_remote_cwd()?
                    .file_name()
                    .map(|d| d.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| p.title.clone());
        let prefix = if wi == 1 {
            tf!("本窗口 · {ti}", "Here · {ti}")
        } else {
            tf!("窗口 {wi} · {ti}", "Window {wi} · {ti}")
        };
        let expanded = self.mcp_expanded == Some(id);
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(32.))
            .flex_none();
        if scope.0.is_some() {
            // A mixed checkbox must revoke the remaining permissions in one
            // click. Extending them to new panes is a separate explicit action.
            let to_grant = if count == 0 {
                sessions.clone()
            } else {
                Vec::new()
            };
            let toggle = div()
                .id(gpui::SharedString::from(format!("grant-{id}")))
                .role(gpui::Role::CheckBox)
                .aria_label(format!("{prefix} · {name}"))
                .aria_toggled(if partial {
                    accesskit::Toggled::Mixed
                } else {
                    full.into()
                })
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|d| d.bg(theme::bg_hover()))
                .child(
                    div()
                        .size(px(15.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .rounded(px(4.))
                        .border_color(theme::border_strong())
                        .when(count > 0, |d| {
                            d.bg(theme::accent_cyan())
                                .border_color(theme::accent_cyan())
                                .text_color(theme::on_accent())
                        })
                        .when(full, |d| {
                            d.child(Icon::Check.view(12.).text_color(theme::on_accent()))
                        })
                        .when(partial, |d| {
                            d.child(div().w(px(8.)).h(px(2.)).bg(theme::on_accent()))
                        }),
                )
                .on_click(cx.listener(move |s, _, _, cx| s.grant_tab(id, &to_grant, cx)));
            row = row.child(toggle);
        }
        let detail = if partial {
            format!("{count}/{total}")
        } else if total == 1 {
            tf!("1 分屏", "1 pane")
        } else {
            tf!("{total} 分屏", "{total} panes")
        };
        let arrow = if expanded {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        };
        let info = div()
            .id(gpui::SharedString::from(format!("detail-{id}")))
            .role(gpui::Role::Button)
            .aria_label(format!("{prefix} · {name} · {detail}"))
            .aria_expanded(expanded)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(7.))
            .h(px(29.))
            .px(px(5.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|d| d.bg(theme::bg_hover()))
            .tooltip(tabs::hint(name.clone()))
            .child(div().text_color(theme::text_secondary()).child(prefix))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(div().text_color(theme::text_secondary()).child(detail))
            .child(arrow.view(12.).text_color(theme::text_secondary()))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.mcp_expanded = (!expanded).then_some(id);
                cx.notify();
            }));
        row = row.child(info);
        if partial {
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!("update-{id}")))
                    .role(gpui::Role::Button)
                    .cursor_pointer()
                    .text_color(theme::accent_cyan())
                    .px(px(4.))
                    .child(tf!("补全授权", "Grant all"))
                    .on_click(cx.listener(move |s, _, _, cx| s.grant_tab(id, &sessions, cx))),
            );
        }
        let mut item = div().flex().flex_col().flex_none().child(row);
        if expanded {
            for (i, pane) in tab.panes.iter().enumerate().filter(|(_, p)| !p.exited) {
                let host = pane
                    .active_remote()
                    .map_or_else(|| tr("本地").to_owned(), |r| r.endpoint());
                let path = pane.active_remote_cwd().map_or_else(
                    || tf!("路径未知", "Path unknown"),
                    |d| d.display().to_string(),
                );
                let index = i + 1;
                let allowed = scope.allows(tab, pane);
                let label = if !self.prefs.mcp_enabled {
                    tf!("已关闭", "Off")
                } else if allowed {
                    tf!("可读写", "Read/write")
                } else {
                    tf!("未授权", "Private")
                };
                item = item.child(
                    div()
                        .id(gpui::SharedString::from(format!("pane-{}", pane.mcp_id)))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(5.))
                        .px(px(10.))
                        .mb(px(3.))
                        .rounded(px(5.))
                        .bg(theme::bg_sidebar())
                        .text_color(theme::text_secondary())
                        .tooltip(tabs::hint(format!("{host}\n{path}")))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(format!("{index} · {host}")))
                                .child(div().truncate().child(path)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .when(allowed && self.prefs.mcp_enabled, |d| {
                                    d.text_color(theme::accent_green())
                                })
                                .child(label),
                        ),
                );
            }
        }
        item
    }

    pub(in crate::terminal) fn mcp_panel(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.mcp_open {
            return None;
        }
        let (state, transport) = self.mcp_status(cx);
        let enabled = state != State::Off;
        let title = if enabled {
            tr("关闭 MCP")
        } else {
            tr("开启 MCP")
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .child(Icon::Network.view(16.).text_color(theme::accent_cyan()))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("MCP"),
            )
            .child(div().size(px(6.)).rounded_full().bg(state.color()))
            .child(
                div()
                    .flex_1()
                    .text_color(theme::text_secondary())
                    .child(format!("{} {}", state.label(), transport.unwrap_or(""))),
            )
            .child(
                switch_control("mcp-access-toggle", title, enabled).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.set_mcp_enabled(!enabled, cx);
                    },
                )),
            );
        let restricted = cx.global::<Scope>().0.is_some();
        let mut modes = div()
            .flex()
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(7.))
            .bg(theme::bg_sidebar());
        for (specific, label) in [
            (false, tf!("全部标签", "All tabs")),
            (true, tf!("指定标签", "Selected tabs")),
        ] {
            let selected = specific == restricted;
            modes = modes.child(
                div()
                    .id(if specific { "mcp-selected" } else { "mcp-all" })
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .aria_toggled(selected.into())
                    .flex_1()
                    .py(px(5.))
                    .text_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(theme::bg_elevated())
                            .text_color(theme::accent_cyan())
                            .shadow_sm()
                    })
                    .when(!selected, |d| d.hover(|d| d.bg(theme::bg_hover())))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !selected {
                            s.update_mcp_scope(Scope(specific.then(Default::default)), cx);
                        }
                    })),
            );
        }
        let mut rows = Vec::new();
        self.visit_mcp_tabs(cx, |wi, ti, tab| {
            rows.push(self.mcp_tab_row(wi, ti, tab, cx))
        });
        let body = div()
            .absolute()
            .right(px(10.))
            .bottom(px(34.))
            .occlude()
            .rounded(px(12.))
            .shadow_lg()
            .w(px(392.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_size(px(12.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg_elevated())
            .text_color(theme::text_primary())
            .child(head)
            .child(modes)
            .when(!rows.is_empty(), |d| {
                d.child(
                    div()
                        .id("mcp-grant-list")
                        .flex()
                        .flex_col()
                        .max_h(px(192.))
                        .overflow_y_scroll()
                        .children(rows),
                )
            })
            .child(
                div()
                    .min_h(px(34.))
                    .text_color(theme::text_secondary())
                    .child(self.mcp_access_summary(cx)),
            )
            .when_some(
                self.error.as_ref().filter(|e| e.starts_with("MCP")),
                |d, e| d.child(div().text_color(theme::accent_red()).child(e.clone())),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(theme::border())
                    .pt(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().text_color(theme::text_secondary()).child(
                        if restricted {
                            tf!("允许读取和执行命令", "Read output and send commands")
                        } else {
                            tf!("允许操作整个应用", "Full application access")
                        },
                    ))
                    .child(
                        div()
                            .id("mcp-settings-link")
                            .role(gpui::Role::Button)
                            .cursor_pointer()
                            .text_color(theme::accent_cyan())
                            .child(tr("打开 MCP 设置"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.mcp_open = false;
                                s.open_mcp_settings(cx);
                                cx.notify();
                            })),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_any_mouse_down(cx.listener(|s, _, _, cx| {
                            cx.stop_propagation();
                            s.mcp_open = false;
                            cx.notify();
                        })),
                )
                .child(body),
        )
    }

    pub(in crate::terminal) fn mcp_badge(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let (state, transport) = self.mcp_status(cx);
        let label = if state == State::Off {
            tf!("MCP 关闭", "MCP Off")
        } else {
            let (n, total) = self.mcp_counts(cx);
            if cx.global::<Scope>().0.is_some() {
                format!("MCP · {n}/{total}")
            } else {
                tf!("MCP 全部 · {total}", "MCP All · {total}")
            }
        };
        let hint = format!(
            "{} · {}\n{}",
            transport.unwrap_or("MCP"),
            state.label(),
            self.mcp_access_summary(cx)
        );
        Some(
            div()
                .id("mcp-status")
                .role(gpui::Role::Button)
                .aria_label(hint.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(22.))
                .px(px(5.))
                .rounded(px(5.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()))
                .text_color(theme::text_secondary())
                .child(div().size(px(6.)).rounded_full().bg(state.color()))
                .child(label)
                .tooltip(tabs::hint(hint))
                .on_click(cx.listener(|s, _, _, cx| {
                    cx.stop_propagation();
                    s.mcp_open = !s.mcp_open;
                    cx.notify();
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn listening_is_distinct_from_client_activity_and_expiry() {
        assert_eq!(State::from_activity(false, None), State::Off);
        assert_eq!(State::from_activity(true, None), State::Ready);
        assert_eq!(
            State::from_activity(true, Some(Duration::ZERO)),
            State::Active
        );
        assert_eq!(State::from_activity(true, Some(ACTIVE_FOR)), State::Idle);
        assert_eq!(
            State::from_activity(false, Some(Duration::ZERO)),
            State::Off
        );
    }
}
