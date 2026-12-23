use super::*;

impl MySftpApp {
    pub(super) fn connection_start(&self, cx: &mut Context<Self>) -> gpui::Div {
        if let Some(failure) = &self.s3_failure {
            return failure.panel(&self.bookmarks.s3, cx);
        }
        let protocols = [
            (
                "new-sftp",
                "SFTP",
                BookmarkCategory::Sftp,
                ProtocolKind::Sftp,
            ),
            (
                "new-ftp",
                "FTP / FTPS",
                BookmarkCategory::Ftp,
                ProtocolKind::Ftps,
            ),
            ("new-s3", "S3", BookmarkCategory::S3, ProtocolKind::S3),
        ];
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(24.))
            .pb(px(24.))
            .child(Icon::Remote.view(44.).text_color(theme::accent_cyan()))
            .child(
                div()
                    .mt(px(16.))
                    .text_size(px(22.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr("连接到服务器")),
            )
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(13.))
                    .text_color(theme::text_secondary())
                    .child(tf!(
                        "输入主机名、SSH 别名或完整地址，按回车连接。",
                        "Enter a hostname, SSH alias or URL and press Return."
                    )),
            )
            .child(
                div()
                    .mt(px(22.))
                    .w_full()
                    .max_w(px(574.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.quick_connect_input.clone()),
                    )
                    .child(self.connect_button(false, cx)),
            )
            .child(
                div()
                    .mt(px(14.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .text_color(theme::text_secondary())
                    .child(small_btn(
                        "empty-open-bookmarks",
                        tr("打开书签"),
                        cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus_handle, cx);
                            s.toggle_bookmarks(cx);
                        }),
                    ))
                    .child(tool_separator())
                    .child(
                        div()
                            .ml(px(8.))
                            .text_color(theme::text_muted())
                            .child(tf!("新建书签", "New bookmark")),
                    )
                    .children(
                        protocols
                            .into_iter()
                            .map(|(id, label, category, protocol)| {
                                small_btn(
                                    id,
                                    label,
                                    cx.listener(move |s, _, w, cx| {
                                        cx.stop_propagation();
                                        s.bookmark_category = category;
                                        s.toggle_bookmarks(cx);
                                        s.open_bookmark_modal(w, protocol, None, None, cx);
                                    }),
                                )
                            }),
                    ),
            )
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        if let Some(task) = self.search.take() {
            task.abort();
            self.set_status(tr("已取消"), false, cx);
        }
        self.filter_input.update(cx, |f, cx| f.clear(cx));
        self.browser.set_filter(String::new());
        cx.notify();
    }

    fn empty_directory(&self, cx: &Context<Self>) -> gpui::Div {
        let filtered = !self.browser.filter.trim().is_empty();
        let message = if filtered {
            tf!("没有匹配的文件", "No matching files")
        } else {
            tf!("此文件夹为空", "This folder is empty")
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
            .child(Icon::Folder.view(32.).text_color(theme::text_muted()))
            .child(message)
            .when(filtered, |d| {
                d.child(small_btn(
                    "clear-filter-empty",
                    tf!("清除筛选", "Clear filter"),
                    cx.listener(|s, _, _, cx| s.clear_filter(cx)),
                ))
            })
            .when(
                !filtered
                    && self
                        .bridge
                        .current_capabilities()
                        .contains(Capabilities::WRITE),
                |d| {
                    d.child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::text_muted())
                            .child(tf!(
                                "拖入文件或文件夹即可上传",
                                "Drop files or folders here to upload"
                            )),
                    )
                },
            )
    }

    fn path_bar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let bar = div()
            .id("file-path")
            .flex_1()
            .min_w_0()
            .mr(px(10.))
            .h(px(32.));
        if self.path_input.focus_handle(cx).is_focused(window) {
            return bar
                .on_mouse_down_out(cx.listener(|s, _, w, cx| {
                    if s.path_input.focus_handle(cx).is_focused(w) {
                        w.focus(&s.focus_handle, cx);
                    }
                }))
                .child(self.path_input.clone());
        }

        let crumbs = self.browser.breadcrumbs();
        let depth = crumbs.len();
        bar.flex()
            .items_center()
            .gap(px(4.))
            .px(px(9.))
            .rounded(px(7.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(theme::border())
            .hover(|s| s.border_color(theme::border_glow()))
            .cursor_text()
            .tooltip(crate::terminal::hint(tf!(
                "点击编辑路径，回车前往，Esc 取消",
                "Click to edit the path, Return to go, Esc to cancel"
            )))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    w.prevent_default();
                    s.edit_location(w, cx);
                }),
            )
            .child(Icon::Folder.view(16.).text_color(theme::accent_cyan()))
            .child(
                div()
                    .id("path-crumbs")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_x_scroll()
                    .children(crumbs.into_iter().enumerate().map(|(i, (seg, path))| {
                        div()
                            .id(("crumb", i))
                            .flex_none()
                            .max_w(px(232.))
                            .truncate()
                            .px(px(5.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .text_size(px(13.))
                            .text_color(theme::text_secondary())
                            .when(i + 1 < depth, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .tooltip(crate::terminal::hint(path.to_string()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |s, _, _, cx| {
                                            cx.stop_propagation();
                                            s.navigate_to(path.clone(), cx);
                                        }),
                                    )
                            })
                            .when(i + 1 == depth, |d| {
                                d.cursor_text()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                            })
                            .child(if i < 2 { seg } else { format!("/ {seg}") })
                    })),
            )
            .child(Icon::Edit.view(14.).text_color(theme::text_muted()))
    }

    pub(super) fn render_file_browser(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let row_count = self.browser.visible_indices.len();

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::bg_base())
            .overflow_hidden()
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .px(px(14.))
                    .pb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(small_btn(
                        "btn-up",
                        tr("上级"),
                        cx.listener(|s, _, _, cx| s.go_up_dir(cx)),
                    ))
                    .child(small_btn(
                        "btn-refresh",
                        tr("刷新"),
                        cx.listener(|s, _, _, cx| s.refresh_current(cx)),
                    ))
                    .child(tool_separator())
                    .child(self.path_bar(window, cx))
                    .child(
                        div()
                            .w(px(220.))
                            .flex_none()
                            .relative()
                            .child(self.filter_input.clone())
                            .when(!self.browser.filter.is_empty(), |d| {
                                d.child(div().absolute().top(px(3.)).right(px(4.)).child(tiny_btn(
                                    "clear-filter",
                                    "×",
                                    cx.listener(|s, _, _, cx| s.clear_filter(cx)),
                                )))
                            }),
                    ),
            )
            // Column headers
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .bg(theme::bg_sidebar())
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_secondary())
                    .child(self.sort_header(tr("名称"), SortColumn::Name, true, cx))
                    .child(
                        div()
                            .flex_none()
                            .w(px(110.))
                            .pr(px(16.))
                            .text_right()
                            .child(self.sort_header(tr("大小"), SortColumn::Size, false, cx)),
                    )
                    .child(div().flex_none().w(px(110.)).child(self.sort_header(
                        tr("权限"),
                        SortColumn::Permissions,
                        false,
                        cx,
                    )))
                    .child(
                        div()
                            .flex_none()
                            .w(px(160.))
                            .text_right()
                            .child(self.sort_header(
                                tr("修改时间"),
                                SortColumn::Modified,
                                false,
                                cx,
                            )),
                    ),
            )
            // Virtualized File List
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            if this.bridge.current_session().is_some() {
                                this.context_menu = Some(ContextMenuState {
                                    position: ev.position,
                                    target: ContextTarget::CurrentDir,
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .when(row_count == 0, |d| d.child(self.empty_directory(cx)))
                    .when(row_count > 0, |el| {
                        el.child(
                            uniform_list(
                                "sftp-file-list",
                                row_count,
                                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                                    range
                                        .filter_map(|row_idx| {
                                            let entry =
                                                this.browser.visible_entry(row_idx)?.clone();
                                            let is_selected = this.browser.is_selected(row_idx);
                                            Some(this.render_file_row(
                                                row_idx,
                                                entry,
                                                is_selected,
                                                cx,
                                            ))
                                        })
                                        .collect()
                                }),
                            )
                            .size_full(),
                        )
                    }),
            )
    }

    fn sort_header(
        &self,
        label: &'static str,
        col: SortColumn,
        flex_grow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let arrow = if self.browser.sort_col == col {
            match self.browser.sort_order {
                SortOrder::Asc => " ▲",
                SortOrder::Desc => " ▼",
            }
        } else {
            ""
        };
        let mut d = div()
            .id(("hdr", col as usize))
            .when(!arrow.is_empty(), |d| d.text_color(theme::accent_cyan()))
            .cursor_pointer()
            .hover(|s| s.text_color(theme::text_primary()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.browser.toggle_sort(col);
                    cx.notify();
                }),
            )
            .child(format!("{label}{arrow}"));
        if flex_grow {
            d = d.flex_1();
        }
        d
    }

    fn render_file_row(
        &self,
        row_idx: usize,
        entry: FileEntry,
        is_selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_dir = entry.is_dir_or_link_to_dir();
        let (icon, badge_color) = if entry.kind == FileKind::Symlink {
            (Icon::Link, theme::badge_link())
        } else if is_dir {
            (Icon::Folder, theme::badge_dir())
        } else {
            (Icon::File, theme::text_secondary())
        };

        let display_name = match &entry.metadata.symlink_target {
            Some(t) => format!("{} -> {t}", entry.name),
            None => entry.name.clone(),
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
        let default_file_ed = self.default_file_editor();

        div()
            .id(("file-row", row_idx))
            .w_full()
            .h(px(36.))
            .relative()
            .px(px(16.))
            .flex()
            .items_center()
            .cursor_pointer()
            .when(is_selected, |el| {
                el.bg(theme::bg_selected()).child(selection_bar())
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
                    let keep_group = this.browser.is_selected(row_idx)
                        && this.browser.selected.len() > 1
                        && !ev.modifiers.platform
                        && !ev.modifiers.shift;
                    if !keep_group {
                        this.browser
                            .select(row_idx, ev.modifiers.platform, ev.modifiers.shift);
                    }
                    this.drag_origin =
                        (ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift)
                            .then_some((ev.position, row_idx));
                    if ev.click_count >= 2 {
                        if entry_left.is_dir_or_link_to_dir() {
                            this.navigate_to(entry_left.path.clone(), cx);
                        } else if let Some(ed) = default_file_ed.clone() {
                            this.open_file_in_editor(entry_left.path.clone(), ed, cx);
                        }
                    } else {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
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
                    .gap(px(10.))
                    .pr(px(12.))
                    .overflow_hidden()
                    .child(icon.view(17.).text_color(badge_color))
                    .child(
                        div()
                            .text_size(px(13.))
                            .min_w_0()
                            .text_color(theme::text_primary())
                            .truncate()
                            .when(is_selected, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                            .child(display_name),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(110.))
                    .pr(px(16.))
                    .text_right()
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_secondary())
                    .child(size_str),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(110.))
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_secondary())
                    .when(entry.metadata.permissions.is_none(), |d| {
                        d.text_color(theme::text_muted())
                    })
                    .child(perm_str),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(160.))
                    .text_right()
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_muted())
                    .child(mtime_str),
            )
            .into_any_element()
    }
}
