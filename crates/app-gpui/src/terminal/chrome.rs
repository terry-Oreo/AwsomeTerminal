//! Window controls shared by the terminal and file workspaces.
use super::*;
use crate::app::FileCommand;

// A fixed, shared row keeps the PTY and files in place as tabs and Find appear.
pub(super) const BAR_HEIGHT: f32 = 38.;

pub(super) fn icon_control(
    id: &'static str,
    icon: Icon,
    help: String,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .accessibility_id(id)
        .aria_label(help.clone())
        .group("chrome-control")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(5.))
        .cursor_pointer()
        .when(active, |d| d.bg(theme::bg_selected()))
        .hover(|d| d.bg(theme::bg_hover()))
        .active(|d| d.opacity(0.7))
        .tooltip(hint(help))
        .child(
            icon.view(16.)
                .text_color(if active {
                    theme::accent_cyan()
                } else {
                    theme::text_secondary()
                })
                .group_hover("chrome-control", |i| i.text_color(theme::accent_cyan())),
        )
}

impl Workspace {
    pub(super) fn refresh_transfer_count(&mut self, cx: &mut Context<Self>) {
        let Some(bridge) = self.bridge.get() else {
            return;
        };
        let count = bridge.manager.activity_counts();
        if count != self.transfer_count {
            self.transfer_count = count;
            cx.notify();
        }
    }

    fn workspace_switch(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut modes = div()
            .id("workspace-modes")
            .role(gpui::Role::TabList)
            .aria_label(tf!("工作区", "Workspace"))
            .flex_none()
            .flex()
            .items_center()
            .mr(px(12.))
            .gap(px(2.));
        for (files, id, title, short) in [
            (false, "terminal", tr("终端"), tr("终端").to_owned()),
            (true, "files", tr("文件传输"), tf!("文件", "Files")),
        ] {
            let selected = files == self.show_files;
            modes = modes.child(
                div()
                    .id(id)
                    .role(gpui::Role::Tab)
                    .aria_label(title)
                    .aria_selected(selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(26.))
                    .min_w(px(46.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .when(selected, |d| {
                        d.bg(theme::control_surface())
                            .text_color(theme::text_primary())
                    })
                    .when(!selected, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
                            .on_click(cx.listener(|s, _, w, cx| s.action(Action::Files, w, cx)))
                    })
                    .tooltip(hint(if selected {
                        title.to_owned()
                    } else {
                        self.prefs.shortcuts.hint("files", title)
                    }))
                    .child(short),
            );
        }
        modes
    }

    fn new_tab_control(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        icon_control(
            "new",
            Icon::Plus,
            self.prefs.shortcuts.hint("tab", tr("新建标签")),
            false,
        )
        .on_click(cx.listener(|s, _, w, cx| s.action(Action::Tab, w, cx)))
    }

    fn find_bar(
        &self,
        search: &input::SearchState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let count = if search.invalid_regex {
            Some(("!".to_owned(), tr("正则无效").to_owned()))
        } else if search.query.is_empty() {
            None
        } else if search.match_count == 0 {
            Some(("0".to_owned(), tr("没有匹配项").to_owned()))
        } else if search.match_count >= 500 {
            Some(("500+".to_owned(), tf!("500 项以上", "500+ matches")))
        } else {
            Some((
                search.match_count.to_string(),
                tf!("{} 项", "{} items", search.match_count),
            ))
        };
        let mut bar = div()
            .id("terminal-find")
            .role(gpui::Role::Group)
            .aria_label(tr("终端内查找"))
            .flex()
            .flex_initial()
            .min_w(px(286.))
            .w(px(440.))
            .h(px(30.))
            .items_center()
            .rounded(px(6.))
            .bg(theme::bg_base())
            .pl(px(9.))
            .pr(px(2.))
            .gap(px(2.))
            .text_size(px(12.))
            .border_1()
            .border_color(if search.input.focus_handle(cx).is_focused(window) {
                theme::accent_cyan()
            } else {
                theme::border_strong()
            })
            .when(window.viewport_size().width >= px(1100.), |d| {
                d.child(Icon::Search.view(14.).text_color(theme::accent_cyan()))
            })
            .child(
                div()
                    .id("find-input")
                    .flex_1()
                    .min_w_0()
                    .px(px(3.))
                    .child(search.input.clone()),
            )
            .child(self.search_options(Some(search), cx))
            .when_some(count, |d, (text, help)| {
                d.child(
                    div()
                        .id("find-count")
                        .aria_label(help.clone())
                        .tooltip(hint(help))
                        .flex_none()
                        .text_color(if search.invalid_regex {
                            theme::accent_red()
                        } else {
                            theme::text_secondary()
                        })
                        .child(text),
                )
            });
        for (id, icon, label, direction) in [
            (
                "find-previous",
                Icon::ChevronUp,
                tf!("上一个匹配项", "Previous match"),
                Some(false),
            ),
            (
                "find-next",
                Icon::ChevronDown,
                tf!("下一个匹配项", "Next match"),
                Some(true),
            ),
            (
                "find-close",
                Icon::Close,
                tf!("关闭查找", "Close Find"),
                None,
            ),
        ] {
            let command = match direction {
                Some(true) => "find_next",
                Some(false) => "find_previous",
                None => "find_close",
            };
            let label = self.prefs.shortcuts.hint(command, &label);
            bar = bar.child(icon_control(id, icon, label, false).size(px(25.)).on_click(
                cx.listener(move |s, _, w, cx| {
                    if let Some(forward) = direction {
                        s.find(forward, true);
                    } else {
                        s.search = None;
                        s.marked.clear();
                    }
                    s.focus_page(w, cx);
                    cx.notify();
                }),
            ));
        }
        bar
    }

    fn current_title(&self, title: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (i, _) = self.visible_tab_selection();
        div()
            .id("current-tab")
            .role(gpui::Role::Button)
            .aria_label(title.clone())
            .aria_expanded(self.tab_menu.is_some())
            .flex()
            .items_center()
            .gap(px(5.))
            .min_w_0()
            .max_w(px(320.))
            .h(px(28.))
            .px(px(7.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|d| d.bg(theme::bg_hover()))
            .tooltip(hint(self.tab_help(i, &title, cx)))
            .when_some(self.tab_icon(i, cx), |d, icon| {
                d.child(icon.view(15.).text_color(theme::accent_green()))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                Icon::ChevronDown
                    .view(12.)
                    .text_color(theme::text_secondary()),
            )
            .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                if e.click_count() == 2 {
                    s.begin_rename(i, w, cx);
                } else {
                    s.open_tab_menu(i, e.position().x, w, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                    s.open_tab_menu(i, e.position.x, w, cx)
                }),
            )
    }

    fn drag_space() -> gpui::Div {
        div()
            .flex_1()
            .h_full()
            .min_w(px(24.))
            .on_mouse_down(MouseButton::Left, |e, w, _| {
                if e.click_count == 2 {
                    w.zoom_window()
                } else {
                    w.start_window_move()
                }
            })
    }

    /// Contextual tools stay in a stable order. Capability checks on the current
    /// tab also drive the native menu, including read-only and disconnected tabs.
    fn context_tools(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut tools = div().flex_none().flex().items_center().gap(px(4.));
        if self.show_files {
            let file = self.files[self.file_index].file.read(cx);
            if file.connection_info().is_none() {
                return tools;
            }
            for (id, cmd, icon, label) in [
                (
                    "bookmarks",
                    FileCommand::Bookmarks,
                    Icon::Bookmark,
                    tr("连接书签"),
                ),
                ("upload", FileCommand::Upload, Icon::Upload, tr("上传")),
                (
                    "download",
                    FileCommand::Download,
                    Icon::Download,
                    tr("下载"),
                ),
                (
                    "more",
                    FileCommand::More,
                    Icon::More,
                    tf!("更多操作", "More Actions").as_str(),
                ),
            ] {
                let enabled = file.can_command(cmd);
                if cmd == FileCommand::Download && !enabled {
                    continue;
                }
                tools = tools.child(
                    icon_control(id, icon, self.prefs.shortcuts.hint(id, label), false)
                        .when(!enabled, |d| d.opacity(0.4).cursor_default())
                        .when(enabled, |d| {
                            d.on_click(cx.listener(move |s, _, w, cx| s.file_command(cmd, w, cx)))
                        }),
                );
            }
        } else {
            if self
                .current()
                .is_some_and(|p| p.active_remote().is_some() && !p.exited)
            {
                tools = tools.child(
                    icon_control(
                        "remote-files",
                        Icon::Folder,
                        self.prefs
                            .shortcuts
                            .hint("remote_files", tr("打开远端目录")),
                        false,
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.action(Action::RemoteFiles, w, cx))),
                );
            }
            if self.search.is_none() {
                tools = tools.child(
                    icon_control(
                        "find",
                        Icon::Search,
                        self.prefs.shortcuts.hint("find", tr("终端内查找")),
                        false,
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.action(Action::Find, w, cx))),
                );
            }
        }
        tools
    }

    pub(super) fn toolbar(
        &self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (i, count) = self.visible_tab_selection();
        let titles = self.navigation_titles(cx);
        let title = titles.get(i).cloned().unwrap_or_else(|| "OreoTerm".into());
        let native_title = format!("{title} — OreoTerm");
        if w.window_title() != native_title {
            w.set_window_title(&native_title);
        }
        let mut bar = div()
            .id("workspace-toolbar")
            .role(gpui::Role::Toolbar)
            .aria_label("OreoTerm")
            .h(px(BAR_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(if cfg!(target_os = "macos") && !w.is_fullscreen() {
                88.
            } else {
                11.
            }))
            .pr(px(10.))
            .gap(px(4.))
            .bg(theme::bg_sidebar())
            .text_size(px(13.))
            .whitespace_nowrap()
            .child(
                icon_control(
                    "ssh-sidebar",
                    Icon::Sidebar,
                    self.prefs
                        .shortcuts
                        .hint("sidebar", &tf!("SSH 侧栏", "SSH sidebar")),
                    self.ssh_sidebar.is_some(),
                )
                .on_click(cx.listener(|s, _, w, cx| s.action(Action::Sidebar, w, cx))),
            )
            .child(
                div()
                    .flex_none()
                    .mx(px(6.))
                    .w(px(1.))
                    .h(px(14.))
                    .bg(theme::border()),
            )
            .child(self.workspace_switch(cx));
        if count > 1 || self.rename.is_some() {
            bar = bar.child(self.tab_strip(titles, cx));
        } else {
            bar = bar.child(self.current_title(title, cx));
        }
        bar = bar.child(self.new_tab_control(cx));
        if count > 1 {
            bar = bar.child(
                icon_control(
                    "all-tabs",
                    Icon::ChevronDown,
                    tf!("显示全部标签", "Show All Tabs"),
                    self.tab_menu.is_some_and(|m| m.is_picker()),
                )
                .on_click(cx.listener(|s, e: &gpui::ClickEvent, w, cx| {
                    s.open_tab_picker(e.position().x, w, cx)
                })),
            );
        }
        bar = bar.child(Self::drag_space());
        if let Some(find) = self.search.as_ref().filter(|_| !self.show_files) {
            bar = bar.child(self.find_bar(find, w, cx));
        }
        let (pending, failed) = self.transfer_count;
        let mut progress = self.prefs.shortcuts.hint("progress", tr("传输进度"));
        if pending + failed > 0 {
            progress.push_str(&tf!(
                " · 进行中 {pending} 项，待处理失败 {failed} 项",
                " · {pending} active, {failed} unresolved failures"
            ));
        }
        bar.child(self.context_tools(cx))
            .child(
                icon_control(
                    "progress",
                    Icon::Transfer,
                    progress,
                    self.activity.is_some(),
                )
                .relative()
                .when(pending > 0 || failed > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .right(px(2.))
                            .size(px(6.))
                            .rounded_full()
                            .bg(if failed > 0 {
                                theme::accent_red()
                            } else {
                                theme::accent_cyan()
                            }),
                    )
                })
                .on_click(cx.listener(|s, _, w, cx| s.action(Action::Progress, w, cx))),
            )
            .when(cfg!(windows), |d| {
                d.child(
                    icon_control(
                        "settings",
                        Icon::Sliders,
                        self.prefs.shortcuts.hint("settings", tr("设置")),
                        false,
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.action(Action::Settings, w, cx))),
                )
            })
            .when_some(self.debug.as_ref(), |d, debug| {
                d.child(crate::debug::toolbar_pill(
                    debug,
                    w.viewport_size().width < px(1300.) || count > 1 || self.search.is_some(),
                    cx,
                ))
            })
    }

    pub(super) fn file_command(
        &mut self,
        cmd: FileCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_files
            && let Some(tab) = self.files.get(self.file_index)
        {
            tab.file.update(cx, |file, cx| file.command(cmd, w, cx));
        }
    }
}
