use super::*;
use crate::terminal::mcp::{Access, Config};

fn card() -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(9.))
        .p(px(12.))
        .rounded(px(10.))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border())
}

fn heading(icon: Icon, label: &'static str) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(13.))
        .child(icon.view(16.).text_color(theme::accent_cyan()))
        .child(
            div()
                .flex_1()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(label),
        )
}

fn control(id: &'static str, label: &'static str, selected: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(10.))
        .py(px(5.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(theme::text_secondary())
        .bg(theme::bg_elevated())
        .when(selected, |d| {
            d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
        })
        .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .child(label)
}

impl Workspace {
    pub(super) fn mcp_settings(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let (state, count, last) = self.mcp_status();
        let mut summary = heading(Icon::Network, tr("终端共享"))
            .child(div().size(px(7.)).rounded_full().bg(state.color()))
            .child(div().text_color(state.color()).child(state.label()))
            .when_some(last, |d, mode| {
                d.child(div().text_color(theme::text_secondary()).child(mode))
            })
            .child(
                div()
                    .text_color(theme::text_secondary())
                    .child(tf!("已共享 {count} 个分屏", "{count} shared panes")),
            );
        if self.mcp_http.is_some() {
            summary = summary.child(Self::http_toggle(true, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(summary)
            .child(self.client_card(settings, cx))
            .child(self.access_card(cx))
    }

    fn http_toggle(enabled: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        control(
            "mcp-http",
            if enabled {
                tr("停止 HTTP")
            } else {
                tr("开启本机服务")
            },
            !enabled,
        )
        .when(enabled, |d| d.text_color(theme::accent_amber()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|s, _, _, cx| {
                s.error = s.toggle_mcp_http(cx).err().map(|e| format!("MCP · {e}"));
                if let Some(st) = &mut s.settings {
                    st.mcp_copied = None;
                }
                cx.notify();
            }),
        )
    }

    fn client_card(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let selected = settings.mcp_client;
        let copy = |kind: Config, label: &'static str| {
            control(
                label,
                if settings.mcp_copied == Some(kind) {
                    tr("已复制")
                } else {
                    label
                },
                true,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    match kind.copy_text(s.mcp_http.as_ref()) {
                        Ok(text) => {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            if let Some(st) = &mut s.settings {
                                st.mcp_copied = Some(kind);
                            }
                            s.error = None;
                        }
                        Err(e) => s.error = Some(e.to_string()),
                    }
                    cx.notify();
                }),
            )
        };
        let mut options = div().flex().items_center().gap(px(5.)).flex_wrap();
        for (kind, label) in [
            (Config::Json, tr("通用 JSON")),
            (Config::VsCode, "VS Code"),
            (Config::Toml, "Codex TOML"),
            (Config::Path, tr("手动填写")),
            (Config::Url, "HTTP"),
        ] {
            options = options.child(control(label, label, kind == selected).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if let Some(st) = &mut s.settings {
                        st.mcp_client = kind;
                        st.mcp_copied = None;
                    }
                    cx.notify();
                }),
            ));
        }
        let http = selected == Config::Url;
        let mut top = heading(Icon::Connect, tr("客户端配置")).child(
            div()
                .font_family(theme::mono_font())
                .text_size(px(11.))
                .text_color(theme::text_secondary())
                .child(if http { "Streamable HTTP" } else { "stdio" }),
        );
        if !http {
            top = top.child(copy(
                selected,
                if selected == Config::Path {
                    tr("复制路径")
                } else {
                    tr("复制配置")
                },
            ));
        } else if self.mcp_http.is_some() {
            top = top
                .child(copy(Config::Url, tr("复制 URL")))
                .child(copy(Config::Token, tr("复制令牌")));
        } else {
            top = top.child(Self::http_toggle(false, cx));
        }
        let mut body = card().child(top).child(options);
        if !http || self.mcp_http.is_some() {
            let snippet = selected
                .preview(self.mcp_http.as_ref())
                .unwrap_or_else(|e| e.to_string());
            body = body.child(
                div()
                    .id("mcp-preview")
                    .bg(theme::bg_base())
                    .rounded(px(6.))
                    .px(px(10.))
                    .py(px(7.))
                    .font_family(theme::mono_font())
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(theme::text_primary())
                    .overflow_x_scroll()
                    .child(div().whitespace_nowrap().child(snippet)),
            );
        }
        let hint = match selected {
            Config::Url | Config::Token => tr(
                "仅限本机。请求头使用 Authorization: Bearer <令牌>。每次开启都会更换地址和令牌。",
            ),
            Config::Path => tr("名称填 oreoterm，命令填复制的路径，参数单独填 --mcp。"),
            _ => tr("将片段合并到客户端配置，保留已有服务。保存并重新加载客户端。"),
        };
        body.child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child(hint),
        )
    }

    fn access_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut body = card()
            .child(heading(Icon::Lock, tr("选择允许 AI 访问的终端分屏")))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_secondary())
                    .child(tr(
                        "共享后，本机同一用户的程序可以读取屏幕和回滚记录，包括共享前的内容。",
                    )),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::accent_amber())
                    .child(tr(
                        "读写允许直接执行命令，包括在 SSH 会话中。请仅共享可信分屏。",
                    )),
            );
        let mut count = 0;
        for (ti, tab) in self.tabs.iter().enumerate() {
            for (pi, pane) in tab.panes.iter().enumerate().filter(|(_, p)| !p.exited) {
                count += 1;
                let id = pane.id;
                let current = pane.mcp.as_ref().map_or(Access::Off, |g| g.access);
                let target = pane
                    .active_remote()
                    .map(|r| format!("SSH · {}", r.host))
                    .unwrap_or_else(|| tr("本地").into());
                let title = tab.name.as_deref().unwrap_or(&pane.title);
                let mut line = div()
                    .id(("mcp", id))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(36.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .bg(theme::bg_base())
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .text_color(if ti == self.active && pi == tab.active {
                                theme::accent_cyan()
                            } else {
                                theme::text_secondary()
                            })
                            .child(format!("{}.{}", ti + 1, pi + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{title}   ·   {target}")),
                    );
                for (access, label) in [
                    (Access::Off, tr("不共享")),
                    (Access::ReadOnly, tr("只读")),
                    (Access::ReadWrite, tr("读写")),
                ] {
                    line = line.child(
                        div()
                            .id(label)
                            .cursor_pointer()
                            .rounded(px(5.))
                            .px(px(9.))
                            .py(px(5.))
                            .text_color(theme::text_secondary())
                            .when(access == current, |d| {
                                if access == Access::ReadWrite {
                                    d.bg(theme::tint(theme::accent_amber(), 0.14))
                                        .text_color(theme::accent_amber())
                                } else {
                                    d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                                }
                            })
                            .hover(|d| d.bg(theme::bg_hover()))
                            .child(label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, _, _, cx| {
                                    s.error = s
                                        .set_mcp_access(id, access, cx)
                                        .err()
                                        .map(|e| format!("MCP · {e}"));
                                    cx.notify();
                                }),
                            ),
                    );
                }
                body = body.child(line);
            }
        }
        body.when(count == 0, |d| d.child(tr("没有运行中的终端会话")))
    }
}
