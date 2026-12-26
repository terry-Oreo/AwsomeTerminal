//! Both transports are request based. A listening endpoint alone says nothing
//! about whether a client has successfully reached the workspace.
use crate::{
    i18n::tr,
    terminal::{Workspace, tabs},
    theme,
};
use gpui::{Context, div, prelude::*, px};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const ACTIVE_FOR: Duration = Duration::from_secs(30);

#[derive(Default, Clone)]
pub(super) struct Activity {
    last: Rc<Cell<Option<Instant>>>,
    last_list: Rc<Cell<Option<Instant>>>,
}

impl Activity {
    pub(super) fn record(&self, listed: bool, cx: &mut Context<Workspace>) {
        let now = Instant::now();
        if listed {
            self.last_list.set(Some(now));
        }
        let previous = self.last.replace(Some(now));
        cx.notify();
        if previous.is_some_and(|t| t.elapsed() < ACTIVE_FOR) {
            return;
        }
        // A burst of requests needs just one expiry timer, even without cursor blinking.
        let last = Rc::downgrade(&self.last);
        cx.spawn(async move |this, cx| {
            loop {
                let Some(time) = last.upgrade().and_then(|v| v.get()) else {
                    break;
                };
                let Some(delay) = ACTIVE_FOR.checked_sub(time.elapsed()) else {
                    let _ = this.update(cx, |_, cx| cx.notify());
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
    pub(in crate::terminal) fn last_session_list(&self, http: bool) -> Option<Instant> {
        if http {
            self.mcp_http.as_ref()?.activity.last_list.get()
        } else {
            self.tabs
                .iter()
                .flat_map(|tab| &tab.panes)
                .find_map(|pane| pane.mcp.as_ref())?
                .server
                .activity
                .last_list
                .get()
        }
    }

    pub(in crate::terminal) fn mcp_status(&self) -> (State, usize, Option<&'static str>) {
        let mut shared = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|p| !p.exited)
            .filter_map(|p| p.mcp.as_ref());
        let stdio = shared
            .clone()
            .next()
            .and_then(|g| g.server.activity.last.get());
        let count = shared.by_ref().count();
        let http = self.mcp_http.as_ref().and_then(|ep| ep.activity.last.get());
        let transport = match (stdio, http) {
            (None, None) => None,
            _ if http > stdio => Some("HTTP"),
            _ => Some("stdio"),
        };
        let state = State::from_activity(
            count > 0 || self.mcp_http.is_some(),
            stdio.max(http).map(|t| t.elapsed()),
        );
        (state, count, transport)
    }

    pub(in crate::terminal) fn mcp_badge(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let (state, count, transport) = self.mcp_status();
        if state == State::Off {
            return None;
        }
        let color = state.color();
        let detail = tf!("已共享 {count} 个分屏", "{count} shared panes");
        let hint = format!(
            "{}  ·  {}  ·  {}",
            transport.unwrap_or("MCP"),
            detail,
            tr("打开 MCP 设置")
        );
        Some(
            div()
                .id("mcp-status")
                .role(gpui::Role::Button)
                .aria_label(format!("MCP {} · {}", state.label(), hint))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(22.))
                .px(px(5.))
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()))
                .text_color(theme::text_secondary())
                .child(div().size(px(6.)).rounded_full().bg(color))
                .child(format!("MCP {}", state.label()))
                .tooltip(tabs::hint(hint))
                .on_click(cx.listener(|s, _, _, cx| {
                    cx.stop_propagation();
                    s.open_mcp_settings(cx);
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
