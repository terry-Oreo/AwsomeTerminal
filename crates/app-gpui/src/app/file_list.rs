use super::*;

// The name column absorbs the remaining space. Even at the largest widths,
// metadata columns leave at least 100 pt for names in the 600 pt viewport.
#[derive(Clone, Copy)]
pub(super) struct ColumnWidths {
    size: Pixels,
    permissions: Pixels,
    modified: Pixels,
}

impl Default for ColumnWidths {
    fn default() -> Self {
        Self {
            size: px(110.),
            permissions: px(110.),
            modified: px(154.),
        }
    }
}

impl ColumnWidths {
    fn width(self, column: SortColumn) -> Pixels {
        match column {
            SortColumn::Size => self.size,
            SortColumn::Permissions => self.permissions,
            SortColumn::Modified => self.modified,
            SortColumn::Name => px(0.),
        }
    }

    pub(super) fn resize(&mut self, column: SortColumn, width: Pixels) {
        match column {
            SortColumn::Size => self.size = width.clamp(px(78.), px(140.)),
            SortColumn::Permissions => self.permissions = width.clamp(px(94.), px(146.)),
            SortColumn::Modified => self.modified = width.clamp(px(132.), px(182.)),
            SortColumn::Name => {}
        }
    }
}

fn entry_hint(entry: &FileEntry, show_permissions: bool) -> String {
    let mut details = Vec::new();
    if !entry.is_dir_or_link_to_dir()
        && let Some(bytes) = entry.metadata.size
    {
        details.push(format!("{bytes} B"));
    }
    if show_permissions && let Some(mode) = entry.metadata.permissions {
        details.push(mode.octal_string());
    }
    if let Some(time) = entry.metadata.mtime {
        details.push(time.format("%Y-%m-%d %H:%M:%S UTC").to_string());
    }
    if details.is_empty() {
        entry.path.to_string()
    } else {
        format!("{}\n{}", entry.path, details.join(" · "))
    }
}

impl MySftpApp {
    pub(super) fn connection_start(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        if let Some(failure) = &self.s3_failure {
            return failure.panel(&self.bookmarks.s3, cx);
        }
        let focus = self.quick_connect_input.focus_handle(cx);
        let focused = focus.is_focused(window);
        let suggestions = focused
            && !self.has_overlay()
            && !self.connecting
            && !self.quick_connect_input.read(cx).composing()
            && self.suggestions.visible();
        let address = div()
            .w_full()
            .mt(px(11.))
            .rounded(px(11.))
            .p(px(3.))
            .when(focused, |d| d.bg(theme::tint(theme::accent_cyan(), 0.13)))
            .child(
                div()
                    .id("quick-address")
                    .flex()
                    .items_center()
                    .h(px(46.))
                    .w_full()
                    .pl(px(14.))
                    .pr(px(6.))
                    .gap(px(12.))
                    .rounded(px(8.))
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(if focused {
                        theme::accent_cyan()
                    } else {
                        theme::border_strong()
                    })
                    .child(
                        Icon::Server
                            .view(16.)
                            .flex_none()
                            .text_color(theme::text_muted()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .cursor_text()
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                            .child(self.quick_connect_input.clone()),
                    )
                    .child(self.connect_button(false, cx)),
            );
        let content = div()
            .w_full()
            .max_w(px(642.))
            .flex()
            .flex_col()
            .child(
                div()
                    .ml(px(3.))
                    .text_size(px(22.))
                    .text_color(theme::text_primary())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr("连接到服务器")),
            )
            .child(address)
            .when(suggestions, |d| d.child(self.suggestion_list(cx)))
            .when(self.retry_after_connect.is_some() && !suggestions, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .child(tf!(
                            "为中断任务选择连接，传输前会再次确认。",
                            "Choose a connection. Confirm before retrying."
                        ))
                        .child(file_link(
                            "cancel-transfer-recovery",
                            Icon::Close,
                            tr("取消"),
                            cx.listener(|s, _, _, cx| {
                                s.retry_after_connect = None;
                                cx.notify();
                            }),
                        )),
                )
            })
            .when(!self.connecting, |d| {
                d.child(
                    div()
                        .when(suggestions, |d| d.invisible())
                        .mt(px(9.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(file_link(
                            "empty-open-bookmarks",
                            Icon::Bookmark,
                            tr("书签"),
                            cx.listener(|s, _, w, cx| s.command(FileCommand::Bookmarks, w, cx)),
                        ))
                        .child(file_link(
                            "empty-new-bookmark",
                            Icon::Plus,
                            tf!("新建书签", "New Bookmark"),
                            cx.listener(|s, _, w, cx| {
                                s.bookmark_category = BookmarkCategory::All;
                                s.toggle_bookmarks(cx);
                                s.open_bookmark_modal(w, ProtocolKind::Sftp, None, None, cx);
                            }),
                        ))
                        .child(file_link(
                            "open-volume",
                            Icon::Drive,
                            tf!("挂载卷", "Mounted Folder"),
                            cx.listener(|s, _, _, cx| s.pick_volume(false, cx)),
                        ))
                        .child(file_link(
                            "open-cryptomator",
                            Icon::Lock,
                            "Cryptomator",
                            cx.listener(|s, _, w, cx| s.cryptomator(w, cx)),
                        )),
                )
            })
            .when(
                !suggestions
                    && !self.status_message.is_empty()
                    && (!self.connecting || self.quick_connect_input.read(cx).value().is_empty()),
                |d| {
                    d.child(
                        div()
                            .w_full()
                            .mt(px(12.))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .child(self.operation_notice(cx)),
                    )
                },
            )
            .when(!self.connecting, |d| {
                d.child(
                    self.recent_connections(cx)
                        .when(suggestions, |e| e.invisible()),
                )
            });
        div().size_full().child(
            div()
                .id("connection-start")
                .size_full()
                .overflow_y_scroll()
                .child(
                    div()
                        .min_h(gpui::relative(1.))
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .px(px(24.))
                        .pt(px(16.))
                        .pb(px(if window.viewport_size().height > px(600.) {
                            90.
                        } else {
                            16.
                        }))
                        .child(content),
                ),
        )
    }

    pub(crate) fn file_status(&self) -> gpui::Div {
        let bar = div()
            .h(px(24.))
            .flex_none()
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(theme::bg_sidebar())
            .border_t_1()
            .border_color(theme::border())
            .text_size(px(12.))
            .text_color(theme::text_secondary());
        let Some((_, protocol, _)) = self.connection_info() else {
            return bar
                .child(Icon::Server.view(14.))
                .child(tr(if self.connecting {
                    "连接中…"
                } else {
                    "未连接"
                }))
                .child(div().flex_1());
        };
        let total = self.browser.visible_indices.len();
        let selected = self.browser.selected.len();
        let count = if selected > 0 {
            tf!(
                "已选 {selected} 项，共 {total} 项",
                "{selected} of {total} selected"
            )
        } else if total == 1 {
            tf!("1 项", "1 item")
        } else {
            tf!("{total} 项", "{total} items")
        };
        let summary = if self.loading.is_some() || (total == 0 && self.search.is_some()) {
            String::new()
        } else if self.search.is_some() {
            tf!(
                "正在搜索子目录，按 Esc 停止",
                "Searching subfolders. Esc to stop."
            )
        } else if self.browser.recursive() {
            tf!("含子目录 · {count}", "Including subfolders · {count}")
        } else if !self.browser.filter.is_empty() {
            tf!(
                "回车搜索子目录 · {count}",
                "Return to search subfolders · {count}"
            )
        } else {
            count
        };
        let label = if self.connecting {
            tr("连接中…").to_owned()
        } else {
            tf!("{protocol} · 已连接", "{protocol} · Connected")
        };
        bar.child(
            theme::dot(true)
                .flex_none()
                .when(self.connecting, |d| d.bg(theme::accent_amber())),
        )
        .child(
            div()
                .id("transfer-connection")
                .flex_none()
                .tooltip(crate::terminal::hint(self.address.clone()))
                .child(label),
        )
        .child(div().flex_1().min_w_0().truncate().child(summary))
    }

    pub(super) fn reveal_cursor(&self) {
        if let Some(row) = self.browser.cursor_row() {
            self.file_scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        } else {
            self.file_scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
        }
    }

    pub(super) fn clear_filter(&mut self, cx: &mut Context<Self>) {
        if let Some(task) = self.search.take() {
            task.abort();
            self.set_status("", false, cx);
        }
        self.filter_input.update(cx, |f, cx| f.clear(cx));
        self.browser.set_filter(String::new());
        self.context_menu = None;
        self.reveal_cursor();
        cx.notify();
    }

    pub(super) fn open_entry(&mut self, entry: &FileEntry, cx: &mut Context<Self>) {
        if entry.is_dir_or_link_to_dir() {
            self.navigate_to(entry.path.clone(), cx);
        } else if let Some(ed) = self.default_file_editor() {
            self.open_file_in_editor(entry.path.clone(), ed, cx);
        } else {
            self.quick_look(cx);
        }
    }

    fn empty_directory(&self, cx: &Context<Self>) -> gpui::Div {
        let filtered = !self.browser.filter.is_empty();
        let (icon, message) = if let Some(dir) = &self.loading {
            (Icon::Refresh, tf!("正在加载 {dir}…", "Loading {dir}…"))
        } else if self.search.is_some() {
            (
                Icon::Search,
                tf!("正在搜索子目录…", "Searching subfolders…"),
            )
        } else if filtered && crate::browser_state::pattern(&self.browser.filter).is_err() {
            (
                Icon::Search,
                tf!("请检查正则表达式", "Check the regular expression"),
            )
        } else if filtered {
            (Icon::Search, tf!("没有匹配的文件", "No matching files"))
        } else {
            (Icon::Folder, tf!("此文件夹为空", "This folder is empty"))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .text_size(px(14.))
            .text_color(theme::text_secondary())
            .child(icon.view(32.).text_color(theme::text_muted()))
            .child(
                div()
                    .max_w(gpui::relative(0.9))
                    .truncate()
                    .text_ellipsis_middle()
                    .child(message),
            )
            .when(filtered && self.loading.is_none(), |d| {
                d.child(small_btn(
                    "clear-filter-empty",
                    tf!("清除筛选", "Clear Filter"),
                    cx.listener(|s, _, w, cx| {
                        s.clear_filter(cx);
                        w.focus(&s.focus_handle, cx);
                    }),
                ))
            })
            .when(!filtered && self.can_command(FileCommand::Upload), |d| {
                d.child(action_btn(
                    "empty-upload",
                    tf!("上传…", "Upload…"),
                    theme::accent_cyan(),
                    cx.listener(|s, _, w, cx| s.command(FileCommand::Upload, w, cx)),
                ))
            })
    }

    fn path_bar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let bar = div()
            .id("file-path")
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(4.));
        let path = self.path_input.focus_handle(cx).is_focused(window);
        let address = self.quick_connect_input.focus_handle(cx).is_focused(window);
        if path || address {
            let input = if path {
                self.path_input.clone()
            } else {
                self.quick_connect_input.clone()
            };
            return bar
                .on_mouse_down_out(cx.listener(|s, _, w, cx| {
                    if s.path_input.focus_handle(cx).is_focused(w)
                        || s.quick_connect_input.focus_handle(cx).is_focused(w)
                    {
                        w.focus(&s.focus_handle, cx);
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(28.))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .px(px(9.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(theme::accent_cyan())
                        .bg(theme::bg_base())
                        .child(input),
                )
                .when(address, |d| d.child(self.connect_button(true, cx)))
                .when(path, |d| {
                    d.child(small_btn(
                        "path-go",
                        tr("前往目录"),
                        cx.listener(|s, _, w, cx| {
                            let value = s.path_input.read(cx).value().to_owned();
                            w.focus(&s.focus_handle, cx);
                            s.open_path(&value, cx);
                            cx.notify();
                        }),
                    ))
                })
                .child(small_btn(
                    "path-cancel",
                    tr("取消"),
                    cx.listener(|s, _, w, cx| {
                        w.focus(&s.focus_handle, cx);
                        cx.notify();
                    }),
                ));
        }

        let crumbs = self.browser.breadcrumbs();
        let depth = crumbs.len();
        let root_icon = if self.bridge.s3.get().is_some() {
            Icon::Cloud
        } else {
            Icon::Remote
        };
        let edit_hint = tf!("编辑目录", "Edit Path");
        let first = depth.saturating_sub(4).max(1);
        bar.child(
            div()
                .id("file-path-root")
                .flex_none()
                .size(px(26.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .role(gpui::Role::Button)
                .aria_label(tf!("根目录", "Root Folder"))
                .hover(|d| d.bg(theme::bg_hover()))
                .tooltip(crate::terminal::hint(if depth == 1 {
                    edit_hint.clone()
                } else {
                    tf!("根目录", "Root Folder")
                }))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if depth == 1 {
                        s.edit_location(w, cx)
                    } else {
                        s.navigate_to(RemotePath::root(), cx)
                    }
                }))
                .child(root_icon.view(15.).text_color(theme::text_secondary())),
        )
        .child(
            div()
                .id("path-crumbs")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(3.))
                .overflow_hidden()
                .cursor_text()
                .tooltip(crate::terminal::hint(edit_hint.clone()))
                .on_click(cx.listener(|s, _, w, cx| s.edit_location(w, cx)))
                .text_size(px(13.))
                .when(depth == 1, |d| d.child("/"))
                .when(first > 1, |d| {
                    d.child(div().text_color(theme::text_muted()).child("…"))
                })
                .children(
                    crumbs
                        .into_iter()
                        .enumerate()
                        .skip(first)
                        .map(|(i, (seg, path))| {
                            let current = i + 1 == depth;
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .child(div().flex_none().text_color(theme::text_muted()).child("›"))
                                .child(
                                    div()
                                        .id(("crumb", i))
                                        .min_w_0()
                                        .max_w(px(if current { 240. } else { 120. }))
                                        .truncate()
                                        .text_ellipsis_middle()
                                        .text_size(px(13.))
                                        .px(px(4.))
                                        .py(px(3.))
                                        .rounded(px(4.))
                                        .text_color(theme::text_secondary())
                                        .role(gpui::Role::Button)
                                        .aria_label(seg.clone())
                                        .when(!current, |d| {
                                            d.cursor_pointer()
                                                .hover(|d| d.bg(theme::bg_hover()))
                                                .tooltip(crate::terminal::hint(path.to_string()))
                                                .on_click(cx.listener(move |s, _, _, cx| {
                                                    cx.stop_propagation();
                                                    s.navigate_to(path.clone(), cx);
                                                }))
                                        })
                                        .when(current, |d| {
                                            d.font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .hover(|d| d.bg(theme::bg_hover()))
                                        })
                                        .child(seg),
                                )
                        }),
                ),
        )
        .when(self.browser.recursive(), |d| {
            d.child(tiny_btn(
                "return-from-search",
                tf!("返回目录", "Back to Folder"),
                cx.listener(|s, _, w, cx| {
                    s.clear_filter(cx);
                    w.focus(&s.focus_handle, cx);
                }),
            ))
        })
        .child(
            search_box(
                "filter-field",
                &self.filter_input,
                window,
                cx,
                cx.listener(|s, _, w, cx| {
                    s.clear_filter(cx);
                    w.focus(&s.focus_handle, cx);
                }),
            )
            .w(px(184.))
            .flex_none()
            .tooltip(crate::terminal::hint(tf!(
                "回车搜索子目录，re: 使用正则表达式",
                "Return to search subfolders. Use re: for regular expressions."
            ))),
        )
    }

    pub(super) fn render_file_browser(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let row_count = self.browser.visible_indices.len();
        let show_permissions = self.bridge.s3.get().is_none();
        let loading = self.loading.is_some();
        let active = window.is_window_active();
        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::bg_base())
            .overflow_hidden()
            .child(
                div()
                    .h(px(34.))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .bg(theme::bg_surface())
                    .children(
                        [
                            ("btn-up", FileCommand::Up, Icon::Up, tr("上级")),
                            (
                                "btn-refresh",
                                FileCommand::Refresh,
                                Icon::Refresh,
                                tr("刷新"),
                            ),
                        ]
                        .into_iter()
                        .map(|(id, cmd, icon, label)| {
                            let enabled = self.can_command(cmd);
                            div()
                                .id(id)
                                .role(gpui::Role::Button)
                                .aria_label(label)
                                .tooltip(crate::terminal::hint(label))
                                .size(px(28.))
                                .flex_none()
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_secondary())
                                .when(!enabled, |d| d.opacity(0.4))
                                .when(enabled, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover())
                                                .text_color(theme::text_primary())
                                        })
                                        .active(|s| s.bg(theme::bg_active()))
                                        .on_click(
                                            cx.listener(move |s, _, w, cx| s.command(cmd, w, cx)),
                                        )
                                })
                                .child(icon.view(15.))
                        }),
                    )
                    .child(div().w(px(5.)))
                    .child(self.path_bar(window, cx)),
            )
            .when(!loading && !self.status_message.is_empty(), |d| {
                d.child(self.operation_notice(cx))
            })
            .child(
                div()
                    .h(px(26.))
                    .flex_none()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .bg(theme::bg_base())
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .child(self.sort_header(tr("名称"), SortColumn::Name, cx))
                    .child(self.sort_header(tr("大小"), SortColumn::Size, cx))
                    .when(show_permissions, |d| {
                        d.child(self.sort_header(tr("权限"), SortColumn::Permissions, cx))
                    })
                    .child(self.sort_header(tr("修改时间 · UTC"), SortColumn::Modified, cx)),
            )
            .child(
                div()
                    .id("remote-directory")
                    .role(gpui::Role::ListBox)
                    .aria_label(tf!("远程目录", "Remote Folder"))
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &MouseDownEvent, w, cx| {
                            if this.loading.is_none() && this.bridge.current_session().is_some() {
                                w.focus(&this.focus_handle, cx);
                                this.context_menu = Some(ContextMenuState {
                                    position: ev.position,
                                    target: ContextTarget::CurrentDir,
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .when(row_count == 0 || loading, |d| {
                        d.child(self.empty_directory(cx))
                    })
                    .when(row_count > 0 && !loading, |el| {
                        el.child(
                            uniform_list(
                                "sftp-file-list",
                                row_count,
                                cx.processor(
                                    move |this, range: std::ops::Range<usize>, _window, cx| {
                                        range
                                            .filter_map(|row| {
                                                let entry =
                                                    this.browser.visible_entry(row)?.clone();
                                                Some(this.render_file_row(
                                                    row,
                                                    entry,
                                                    active,
                                                    show_permissions,
                                                    cx,
                                                ))
                                            })
                                            .collect()
                                    },
                                ),
                            )
                            .track_scroll(&self.file_scroll)
                            .size_full(),
                        )
                    }),
            )
    }

    fn sort_header(
        &self,
        label: &'static str,
        col: SortColumn,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.browser.sort_col == col;
        let icon = match self.browser.sort_order {
            SortOrder::Asc => Icon::ChevronUp,
            SortOrder::Desc => Icon::ChevronDown,
        };
        div()
            .relative()
            .h_full()
            .flex()
            .items_center()
            .when(col == SortColumn::Name, |d| d.flex_1().min_w_0())
            .when(col != SortColumn::Name, |d| {
                d.flex_none().w(self.columns.width(col))
            })
            .child(
                div()
                    .id(("hdr", col as usize))
                    .role(gpui::Role::Button)
                    .aria_label(if active && self.browser.sort_order == SortOrder::Asc {
                        tf!("{label}，升序", "{label}, ascending")
                    } else if active {
                        tf!("{label}，降序", "{label}, descending")
                    } else {
                        label.to_string()
                    })
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .when(
                        col == SortColumn::Size || col == SortColumn::Modified,
                        |d| d.justify_end(),
                    )
                    .when(col == SortColumn::Size, |d| d.pr(px(12.)))
                    .when(col == SortColumn::Permissions, |d| d.pl(px(10.)))
                    .when(active, |d| d.text_color(theme::text_primary()))
                    .hover(|s| s.text_color(theme::accent_cyan()))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.browser.toggle_sort(col);
                        s.reveal_cursor();
                        cx.notify();
                    }))
                    .child(label)
                    .when(active, |d| d.child(icon.view(12.))),
            )
            .when(col != SortColumn::Name, |d| {
                d.child(
                    div()
                        .id(("column-divider", col as usize))
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(8.))
                        .cursor(gpui::CursorStyle::ResizeColumn)
                        .flex()
                        .items_center()
                        .hover(|d| d.bg(theme::bg_hover()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if e.click_count == 2 {
                                    s.columns.resize(col, ColumnWidths::default().width(col));
                                    cx.notify();
                                } else {
                                    s.resizing = Some((col, e.position.x, s.columns.width(col)));
                                }
                            }),
                        )
                        .child(div().w(px(1.)).h(px(12.)).bg(theme::border())),
                )
            })
    }
    fn render_file_row(
        &self,
        row_idx: usize,
        entry: FileEntry,
        active: bool,
        show_permissions: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_selected = self.browser.is_selected(row_idx);
        let is_dir = entry.is_dir_or_link_to_dir();
        let (icon, badge_color) = if entry.kind == FileKind::Symlink {
            (Icon::Link, theme::badge_link())
        } else if is_dir {
            (Icon::Folder, theme::badge_dir())
        } else {
            (Icon::File, theme::text_secondary())
        };

        let name = if self.browser.recursive() {
            entry
                .path
                .as_str()
                .strip_prefix(self.browser.current_dir.as_str())
                .unwrap_or_else(|| entry.path.as_str())
                .trim_start_matches('/')
        } else {
            entry.name.as_str()
        };
        let display_name = match &entry.metadata.symlink_target {
            Some(t) => format!("{name} → {t}"),
            None => name.to_owned(),
        };
        let size_str = if is_dir {
            "—".to_string()
        } else {
            entry
                .metadata
                .size
                .map(theme::format_bytes)
                .unwrap_or_else(|| "—".into())
        };
        let perm_str = entry
            .metadata
            .permissions
            .map(|p| p.symbolic_string())
            .unwrap_or_else(|| "—".into());
        let mtime_str = entry
            .metadata
            .mtime
            .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "—".into());

        let entry_left = entry.clone();
        let entry_right = entry.clone();
        let detail = if show_permissions {
            format!("{display_name} · {size_str} · {perm_str} · {mtime_str}")
        } else {
            format!("{display_name} · {size_str} · {mtime_str}")
        };

        let activate = cx.listener(move |s, _: &(), w, cx| {
            w.focus(&s.focus_handle, cx);
            s.browser.select(row_idx, false, false);
            cx.notify();
        });
        div()
            .id(("file-row", row_idx))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                activate(&(), w, cx)
            })
            .w_full()
            .role(gpui::Role::ListBoxOption)
            .aria_label(detail)
            .aria_selected(is_selected)
            .tooltip(crate::terminal::hint(entry_hint(&entry, show_permissions)))
            .h(px(28.))
            .relative()
            .px(px(14.))
            .flex()
            .items_center()
            .when(is_selected && active, |el| el.bg(theme::bg_selected()))
            .when(is_selected && !active, |el| {
                el.bg(theme::tint(theme::text_primary(), 0.115))
            })
            .when(!is_selected, |el| {
                el.when(row_idx % 2 == 1, |d| {
                    d.bg(theme::tint(theme::text_primary(), 0.024))
                })
                .hover(|s| s.bg(theme::bg_hover()))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.context_menu = None;
                    let multi_select =
                        ev.modifiers.platform || cfg!(windows) && ev.modifiers.control;
                    let keep_group = this.browser.is_selected(row_idx)
                        && this.browser.selected.len() > 1
                        && !multi_select
                        && !ev.modifiers.shift;
                    if !keep_group {
                        this.browser
                            .select(row_idx, multi_select, ev.modifiers.shift);
                    }
                    this.drag_origin =
                        (ev.click_count == 1 && !multi_select && !ev.modifiers.shift)
                            .then_some((ev.position, row_idx));
                    if ev.click_count >= 2 {
                        this.open_entry(&entry_left, cx);
                    } else {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    w.focus(&this.focus_handle, cx);
                    if !this.browser.is_selected(row_idx) {
                        this.browser.select(row_idx, false, false);
                    }
                    this.context_menu = Some(ContextMenuState {
                        position: ev.position,
                        target: ContextTarget::Entry(entry_right.clone()),
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pr(px(12.))
                    .overflow_hidden()
                    .child(icon.view(16.).flex_none().text_color(badge_color))
                    .child(
                        div()
                            .text_size(px(13.))
                            .min_w_0()
                            .text_color(theme::text_primary())
                            .truncate()
                            .text_ellipsis_middle()
                            .when(is_selected, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                            .child(display_name),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .w(self.columns.size)
                    .pr(px(12.))
                    .truncate()
                    .text_right()
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_secondary())
                    .child(size_str),
            )
            .when(show_permissions, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(self.columns.permissions)
                        .pl(px(10.))
                        .truncate()
                        .text_size(px(12.))
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .when(entry.metadata.permissions.is_none(), |d| {
                            d.text_color(theme::text_muted())
                        })
                        .child(perm_str),
                )
            })
            .child(
                div()
                    .flex_none()
                    .w(self.columns.modified)
                    .truncate()
                    .text_right()
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_muted())
                    .child(mtime_str),
            )
            .into_any_element()
    }
}

#[test]
fn hints_keep_exact_sizes_permissions_and_time_zone_out_of_narrow_columns() {
    let mut entry = FileEntry {
        path: RemotePath::new("/data/报告.txt"),
        name: "报告.txt".into(),
        kind: FileKind::File,
        metadata: Default::default(),
        resolved_kind: None,
    };
    assert_eq!(entry_hint(&entry, true), "/data/报告.txt");
    entry.metadata.size = Some(1025);
    entry.metadata.permissions = Some(core_model::PosixPermissions(0o640));
    entry.metadata.mtime = chrono::DateTime::from_timestamp(0, 0);
    assert_eq!(
        entry_hint(&entry, true),
        "/data/报告.txt\n1025 B · 640 · 1970-01-01 00:00:00 UTC"
    );
    assert!(!entry_hint(&entry, false).contains("640"));
    entry.kind = FileKind::Directory;
    assert!(!entry_hint(&entry, true).contains("1025 B"));
}

#[test]
fn resizing_preserves_name_width_at_minimum_viewport() {
    let mut columns = ColumnWidths::default();
    for col in [
        SortColumn::Size,
        SortColumn::Permissions,
        SortColumn::Modified,
    ] {
        columns.resize(col, px(-10.));
        assert!(columns.width(col) >= px(78.));
        columns.resize(col, px(2000.));
    }
    assert!(px(600.) - px(32.) - columns.size - columns.permissions - columns.modified >= px(100.));
}
