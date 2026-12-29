use super::client_setup::{Client, Plan};
use super::*;

#[derive(Default)]
pub(super) enum Setup {
    #[default]
    Idle,
    Pending(uuid::Uuid),
    Confirm(Plan),
    Installed(Client),
    Removed,
    Error(&'static str),
}

impl Workspace {
    fn setup_client(&mut self, client: Client, confirmed: Option<Plan>, cx: &mut Context<Self>) {
        let Some(st) = &mut self.settings else { return };
        if matches!(st.setup, Setup::Pending(_)) {
            return;
        }
        let id = uuid::Uuid::new_v4();
        st.setup = Setup::Pending(id);
        st.mcp_copied = None;
        st.mcp_client = match client {
            Client::Codex => Config::Toml,
            Client::Antigravity => Config::Json,
        };
        let task = cx.background_executor().spawn(async move {
            let Some(plan) = confirmed else {
                return client
                    .detect()
                    .map(Setup::Confirm)
                    .unwrap_or_else(Setup::Error);
            };
            match plan.apply(!plan.installed) {
                Ok(()) if plan.installed => Setup::Removed,
                Ok(()) => Setup::Installed(client),
                Err(e) => Setup::Error(e),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(st) = &mut s.settings
                    && matches!(st.setup,Setup::Pending(n) if n==id)
                {
                    st.setup = result;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn setup_row(state: &Setup, cx: &mut Context<Self>) -> gpui::Div {
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_wrap()
            .child(tr("一键配置"));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(theme::text_secondary());
        if matches!(state, Setup::Pending(_)) {
            return body.child(tr("正在处理客户端配置…"));
        }
        for (client, label) in [
            (Client::Codex, "Codex"),
            (Client::Antigravity, "Antigravity"),
        ] {
            row = row.child(
                control(
                    client.name(),
                    label,
                    matches!(state,Setup::Confirm(p) if p.client==client)
                        || matches!(state,Setup::Installed(c) if *c==client),
                )
                .on_click(cx.listener(move |s, _, _, cx| s.setup_client(client, None, cx))),
            );
        }
        let body = body.child(row);
        match state {
            Setup::Confirm(p) => {
                let plan = p.clone();
                let label = if p.installed {
                    tr("确认移除")
                } else {
                    tr("确认写入")
                };
                let path = |id: &'static str, label: &'static str, value: String| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().w(px(78.)).flex_none().child(label))
                        .child(
                            div()
                                .id(id)
                                .flex_1()
                                .min_w_0()
                                .overflow_x_scroll()
                                .tooltip(crate::terminal::hint(value.clone()))
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_primary())
                                        .child(value),
                                ),
                        )
                };
                let badge = if p.installed {
                    tr("已配置")
                } else {
                    tr("等待确认")
                };
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(theme::bg_base())
                        .border_1()
                        .border_color(theme::border())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(Icon::User.view(15.).text_color(theme::accent_cyan()))
                                .child(div().flex_1().text_color(theme::text_primary()).child(
                                    format!(
                                        "{} {} · {} · oreoterm · stdio",
                                        p.client.name(),
                                        p.version,
                                        tr("当前用户")
                                    ),
                                ))
                                .child(
                                    div()
                                        .text_color(if p.installed {
                                            theme::accent_green()
                                        } else {
                                            theme::accent_amber()
                                        })
                                        .child(badge),
                                ),
                        )
                        .child(path(
                            "mcp-destination",
                            tr("配置文件"),
                            p.target.display().to_string(),
                        ))
                        .child(path(
                            "mcp-command",
                            tr("启动命令"),
                            format!("{} --mcp", p.exe.display()),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            control("setup-confirm", label, !p.installed)
                                .when(p.installed, |d| d.text_color(theme::accent_red()))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if matches!(
                                        s.settings.as_ref().map(|st| &st.setup),
                                        Some(Setup::Confirm(_))
                                    ) {
                                        s.setup_client(plan.client, Some(plan.clone()), cx);
                                    }
                                })),
                        )
                        .child(
                            control(
                                "setup-cancel",
                                if p.installed {
                                    tr("保留配置")
                                } else {
                                    tr("取消")
                                },
                                false,
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(st) = &mut s.settings
                                    && let Setup::Confirm(plan) = &st.setup
                                {
                                    st.setup = if plan.installed {
                                        Setup::Installed(plan.client)
                                    } else {
                                        Setup::Idle
                                    };
                                }
                                cx.notify();
                            })),
                        )
                        .child(tr("不会自动共享分屏。")),
                )
            }
            Setup::Installed(_) => body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded(px(7.))
                    .p(px(9.))
                    .bg(theme::tint(theme::accent_green(), 0.09))
                    .child(Icon::Check.view(16.).text_color(theme::accent_green()))
                    .child(
                        div()
                            .flex_1()
                            .text_color(theme::text_primary())
                            .child(tr("已配置。请重载客户端，在向导中验证连接。")),
                    ),
            ),
            Setup::Removed => body.child(tr("已移除，请重载客户端。")),
            Setup::Error(text) => body.child(div().text_color(theme::accent_amber()).child(*text)),
            _ => body,
        }
    }
}

use crate::terminal::mcp::{Access, Config};
use std::time::Instant;

fn card() -> gpui::Div {
    section().gap(px(9.)).p(px(12.))
}

fn heading(icon: Icon, label: impl Into<gpui::SharedString>) -> gpui::Div {
    let label = label.into();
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
    button_base(div().id(id), label)
        .border_color(theme::border())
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

#[derive(Clone, Copy)]
pub(super) enum Guide {
    Client,
    Permissions,
    Verify { since: Instant, copied: bool },
}

impl Guide {
    pub(super) fn index(self) -> usize {
        match self {
            Self::Client => 0,
            Self::Permissions => 1,
            Self::Verify { .. } => 2,
        }
    }
}

fn verified(since: Instant, listed: Option<Instant>, shared: usize) -> bool {
    shared > 0 && listed.is_some_and(|time| time >= since)
}

#[derive(Clone, Copy)]
pub(in crate::terminal) enum McpCommand {
    Start,
    Previous,
    Next,
    Exit,
    PreviewCodex,
    PreviewAntigravity,
    Select(Config),
    Manual,
    Copy,
    CopyTest,
    StopHttp,
}

const TEST_PROMPT: &str =
    "请仅调用 OreoTerm 的 list_sessions 列出已共享分屏，不读取屏幕，不发送输入。";

fn guide_button(
    id: &'static str,
    label: &'static str,
    command: McpCommand,
    primary: bool,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    control(id, label, primary).on_click(cx.listener(move |s, _, _, cx| s.mcp_command(command, cx)))
}

fn copyable_config(config: Config, http_running: bool) -> bool {
    match config {
        Config::Token => false,
        Config::Url => http_running,
        Config::Json | Config::VsCode | Config::Toml | Config::Path => true,
    }
}

impl Workspace {
    fn copy_client_config(&mut self, kind: Config, cx: &mut Context<Self>) {
        match kind.copy_text(self.mcp_http.as_ref()) {
            Ok(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                if let Some(st) = &mut self.settings {
                    st.mcp_copied = Some(kind);
                }
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub(in crate::terminal) fn mcp_command(&mut self, command: McpCommand, cx: &mut Context<Self>) {
        use McpCommand::*;
        let Some(st) = self.settings.as_ref().filter(|s| s.page == Page::Mcp) else {
            return;
        };
        let kind = st.mcp_client;
        let http = kind == Config::Url;
        let ready = !http || self.mcp_http.is_some();
        let guide = st.guide;
        let next = match command {
            // Only the visible confirmation button can supply a plan for writing.
            PreviewCodex | PreviewAntigravity => {
                let client = if matches!(command, PreviewCodex) {
                    Client::Codex
                } else {
                    Client::Antigravity
                };
                if !matches!(guide, None | Some(Guide::Client)) {
                    return;
                }
                return self.setup_client(client, None, cx);
            }
            StopHttp => {
                // Repeating Stop must never start a new server.
                self.mcp_http = None;
                guide
            }
            Select(Config::Token) => return,
            Select(_) | Manual => {
                if matches!(st.setup, Setup::Pending(_)) {
                    return;
                }
                if let Some(st) = self.settings.as_mut() {
                    st.setup = Setup::Idle;
                    if let Select(config) = command {
                        st.mcp_client = config;
                    }
                }
                guide.map(|_| Guide::Client)
            }
            Copy => {
                if matches!(guide, None | Some(Guide::Client))
                    && matches!(st.setup, Setup::Idle | Setup::Error(_))
                    && copyable_config(kind, self.mcp_http.is_some())
                {
                    self.copy_client_config(kind, cx);
                }
                return;
            }
            CopyTest => {
                if let Some(Guide::Verify { since, .. }) = guide
                    && !verified(since, self.last_session_list(http), self.mcp_status().1)
                {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        tr(TEST_PROMPT).to_owned(),
                    ));
                    Some(Guide::Verify {
                        since,
                        copied: true,
                    })
                } else {
                    return;
                }
            }
            Start => Some(Guide::Client),
            Exit => None,
            Previous => match guide {
                Some(Guide::Permissions) => Some(Guide::Client),
                Some(Guide::Verify { .. }) => Some(Guide::Permissions),
                _ => return,
            },
            Next if ready => match guide {
                Some(Guide::Client)
                    if !matches!(
                        st.setup,
                        Setup::Pending(_) | Setup::Confirm(_) | Setup::Removed
                    ) =>
                {
                    Some(Guide::Permissions)
                }
                Some(Guide::Permissions) if self.mcp_status().1 > 0 => Some(Guide::Verify {
                    since: Instant::now(),
                    copied: false,
                }),
                Some(Guide::Verify { since, .. })
                    if verified(since, self.last_session_list(http), self.mcp_status().1) =>
                {
                    None
                }
                _ => return,
            },
            Next => return,
        };
        if let Some(st) = self.settings.as_mut() {
            if !matches!(command, CopyTest | StopHttp) {
                st.scroll.set_offset(Default::default());
            }
            st.guide = next;
            st.mcp_copied = None;
        }
        self.error = None;
        cx.notify();
    }

    pub(super) fn mcp_settings(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let (state, count, last) = self.mcp_status();
        let mut summary = heading(Icon::Network, tf!("请求活动", "Request activity"))
            .child(div().size(px(7.)).rounded_full().bg(state.color()))
            .child(div().text_color(state.color()).child(state.label()))
            .when_some(last, |d, mode| {
                d.child(div().text_color(theme::text_secondary()).child(mode))
            })
            .child(
                div()
                    .border_l_1()
                    .border_color(theme::border_strong())
                    .pl(px(10.))
                    .text_color(theme::text_secondary())
                    .child(tf!("已共享 {count} 个分屏", "{count} shared panes")),
            );
        if self.mcp_http.is_some() {
            summary = summary.child(Self::http_toggle(true, cx));
        }
        let mut body = div().flex().flex_col().gap(px(10.));
        let Some(step) = settings.guide else {
            return body
                .child(summary.child(guide_button(
                    "guide",
                    tr("配置向导"),
                    McpCommand::Start,
                    true,
                    cx,
                )))
                .child(self.access_card(cx))
                .child(self.client_card(settings, cx));
        };
        summary = summary.child(guide_button(
            "leave-guide",
            tr("退出向导"),
            McpCommand::Exit,
            false,
            cx,
        ));
        let mut progress = div().flex().gap(px(6.));
        for (i, label) in [tr("配置客户端"), tr("授权分屏"), tr("验证连接")]
            .into_iter()
            .enumerate()
        {
            progress = progress.child(
                div()
                    .flex_1()
                    .rounded(px(6.))
                    .py(px(7.))
                    .text_center()
                    .text_size(px(12.))
                    .bg(theme::bg_base())
                    .text_color(theme::text_secondary())
                    .when(i == step.index(), |d| {
                        d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                    })
                    .child(format!("0{}   {label}", i + 1)),
            );
        }
        body = body.child(summary).child(progress);
        let http = settings.mcp_client == Config::Url;
        let mut nav = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .flex_none();
        match step {
            Guide::Client => {
                body = body.child(self.client_card(settings, cx));
                if matches!(
                    settings.setup,
                    Setup::Pending(_) | Setup::Confirm(_) | Setup::Removed
                ) {
                    return body;
                }
                let hint = match settings.mcp_client {
                    _ if matches!(settings.setup, Setup::Installed(_)) => {
                        tr("无需手动合并。下一步只授权测试分屏。")
                    }
                    Config::Toml => tr("在 Codex 的 config.toml 中合并 oreoterm 配置段。"),
                    Config::VsCode => {
                        tr("将 oreoterm 添加到 VS Code 的 mcp.json 的 servers 对象。")
                    }
                    Config::Json => tr("将 oreoterm 添加到客户端的 mcpServers 对象。"),
                    Config::Path => tr("在客户端中新建 stdio 服务，再填写上方三个字段。"),
                    _ => tr("在本机客户端中添加 URL 和 Bearer 令牌，令牌请单独填写。"),
                };
                nav = nav.child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(hint),
                );
                if !http || self.mcp_http.is_some() {
                    nav = nav.child(guide_button(
                        "permissions",
                        tr("下一步"),
                        McpCommand::Next,
                        true,
                        cx,
                    ));
                }
            }
            Guide::Permissions => {
                body = body.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(tr(
                            "建议先选一个不含敏感信息的分屏并设为「只读」。验证连接无需读写权限。",
                        )),
                );
                nav = nav.child(guide_button(
                    "back-client",
                    tr("上一步"),
                    McpCommand::Previous,
                    false,
                    cx,
                ));
                if count > 0 && (!http || self.mcp_http.is_some()) {
                    nav = nav.child(guide_button(
                        "verify",
                        tr("下一步"),
                        McpCommand::Next,
                        true,
                        cx,
                    ));
                } else if http && self.mcp_http.is_none() {
                    nav = nav.child(tr("请返回第一步开启 HTTP 服务。"));
                } else {
                    nav = nav.child(tr("请先授权一个分屏。"));
                }
                // Keep the navigation reachable even with many sessions.
                return body.child(nav).child(self.access_card(cx));
            }
            Guide::Verify { since, copied } => {
                let success = verified(since, self.last_session_list(http), count);
                let transport = if http { "HTTP" } else { "stdio" };
                let prompt = tr(TEST_PROMPT);
                let message = if success {
                    tf!(
                        "已收到 {transport} 的 list_sessions 请求，验证成功。",
                        "Verified via a new {transport} list_sessions request."
                    )
                } else if http && self.mcp_http.is_none() {
                    tr("请返回第一步开启 HTTP 服务。").to_owned()
                } else if count == 0 {
                    tr("请先授权一个分屏。").to_owned()
                } else {
                    tf!(
                        "等待客户端通过 {transport} 调用 list_sessions…",
                        "Waiting for list_sessions over {transport}…"
                    )
                };
                body=body.child(card().child(heading(if success {Icon::Check} else {Icon::Network},tr("验证连接")))
                    .child(div().text_color(if success {theme::accent_green()} else {theme::accent_cyan()}).child(message))
                    .when(!success, |d| d.child(tr("在已配置的客户端中发送下方提示，收到新请求后此页自动更新。"))
                    .child(div().rounded(px(7.)).p(px(10.)).bg(theme::bg_base()).child(prompt))
                    .child(div().flex().child(control("copy-test",if copied {tr("已复制")} else {tr("复制验证提示")},true)
                        .on_click(cx.listener(|s,_,_,cx|s.mcp_command(McpCommand::CopyTest,cx)))))
                    .child(div().text_size(px(12.)).text_color(theme::text_secondary()).child(
                        if http {tr("若一直等待，请核对本次启动的 URL 和令牌。")} else {tr("若一直等待，请检查命令路径与 --mcp 参数并重新加载服务。")}
                    ))));
                nav = nav
                    .child(guide_button(
                        "back-permissions",
                        tr("上一步"),
                        McpCommand::Previous,
                        false,
                        cx,
                    ))
                    .when(success, |d| {
                        d.child(guide_button(
                            "finish-guide",
                            tr("完成配置"),
                            McpCommand::Next,
                            true,
                            cx,
                        ))
                    });
            }
        }
        body.child(nav)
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
        .on_click(cx.listener(move |s, _, _, cx| {
            if enabled {
                return s.mcp_command(McpCommand::StopHttp, cx);
            }
            if s.mcp_http.is_some() {
                return;
            }
            s.error = s.toggle_mcp_http(cx).err().map(|e| format!("MCP · {e}"));
            if let Some(st) = &mut s.settings {
                st.mcp_copied = None;
            }
            cx.notify();
        }))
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
            .on_click(cx.listener(move |s, _, _, cx| s.copy_client_config(kind, cx)))
        };
        let mut options = div().flex().items_center().gap(px(5.)).flex_wrap().when(
            selected != Config::Url,
            |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(tr("手动配置")),
                )
            },
        );
        for (kind, label) in [
            (Config::Json, tr("通用 JSON")),
            (Config::VsCode, "VS Code"),
            (Config::Toml, "Codex TOML"),
            (Config::Path, tr("手动填写")),
            (Config::Url, "HTTP"),
        ] {
            options = options.child(
                control(label, label, kind == selected)
                    .role(gpui::Role::RadioButton)
                    .aria_toggled((kind == selected).into())
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.mcp_command(McpCommand::Select(kind), cx)),
                    ),
            );
        }
        let http = selected == Config::Url;
        let mut top = heading(Icon::Connect, tr("客户端配置")).child(
            div()
                .font_family(theme::mono_font())
                .text_size(px(11.))
                .text_color(theme::text_secondary())
                .child(if http { "Streamable HTTP" } else { "stdio" }),
        );
        if !http && !matches!(settings.setup, Setup::Idle | Setup::Error(_)) {
            if !matches!(settings.setup, Setup::Pending(_)) {
                top = top
                    .child(control("setup-manual", tr("手动配置"), false).on_click(
                        cx.listener(|s, _, _, cx| s.mcp_command(McpCommand::Manual, cx)),
                    ));
            }
            return card()
                .child(top)
                .child(Self::setup_row(&settings.setup, cx));
        }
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
        let mut body = card()
            .child(top)
            .when(!http, |d| d.child(Self::setup_row(&settings.setup, cx)))
            .child(options);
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
                        button_base(
                            div().id(label),
                            format!("{}.{} · {target} · {label}", ti + 1, pi + 1),
                        )
                        .role(gpui::Role::RadioButton)
                        .aria_toggled((access == current).into())
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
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
                        .child(
                            Icon::Check
                                .view(13.)
                                .when(access != current, |d| d.opacity(0.)),
                        )
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.error = s
                                .set_mcp_access(id, access, cx)
                                .err()
                                .map(|e| format!("MCP · {e}"));
                            cx.notify();
                        })),
                    );
                }
                body = body.child(line);
            }
        }
        body.when(count == 0, |d| d.child(tr("没有运行中的终端会话")))
            .when(
                self.tabs
                    .iter()
                    .flat_map(|t| &t.panes)
                    .any(|p| p.mcp.is_some() && !p.exited),
                |d| {
                    d.child(caption(tr(
                        "仅本次共享。关闭分屏或退出应用后，需重新授权。",
                    )))
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_never_copy_credentials_or_an_inactive_url() {
        for running in [false, true] {
            assert!(!copyable_config(Config::Token, running));
            assert_eq!(copyable_config(Config::Url, running), running);
            for kind in [Config::Json, Config::VsCode, Config::Toml, Config::Path] {
                assert!(copyable_config(kind, running));
            }
        }
    }
    #[test]
    fn guide_requires_a_new_list_call_and_live_grant() {
        let start = Instant::now();
        assert!(!verified(start, None, 1));
        assert!(!verified(
            start,
            Some(start - std::time::Duration::from_millis(1)),
            1
        ));
        assert!(!verified(start, Some(start), 0));
        assert!(verified(start, Some(start), 1));
    }
}
