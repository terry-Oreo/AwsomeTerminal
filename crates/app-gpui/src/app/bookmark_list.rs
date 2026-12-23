use super::*;

impl MySftpApp {
    fn render_protocol_header(
        &self,
        id: &'static str,
        title: &'static str,
        count: usize,
        icon: Icon,
        add_protocol: Option<ProtocolKind>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .px(px(10.))
            .h(px(32.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(theme::text_secondary())
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(icon.view(16.))
            .child(title)
            .child(
                div()
                    .text_color(theme::text_muted())
                    .font_weight(gpui::FontWeight::NORMAL)
                    .child(count.to_string()),
            )
            .child(div().mx(px(4.)).flex_1().h(px(1.)).bg(theme::border()))
            .when_some(add_protocol, |el, proto| {
                el.child(tiny_btn(
                    id,
                    tr("+ 新建"),
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_bookmark_modal(window, proto, None, None, cx);
                    }),
                ))
            })
    }

    fn select_bookmark(
        &mut self,
        target: BookmarkTarget,
        clicks: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_delete.take().is_some() {
            self.selected_bookmark = None;
        } else if clicks == 2 && self.selected_bookmark == Some(target) {
            self.connect_selected(cx);
        } else {
            w.focus(&self.focus_handle, cx);
            self.selected_bookmark = Some(target);
        }
        cx.notify();
    }

    pub(super) fn connect_selected(&mut self, cx: &mut Context<Self>) {
        let profile = match self.selected_bookmark.take() {
            Some(BookmarkTarget::Saved(id)) => self
                .bookmarks
                .sftp
                .iter()
                .chain(&self.bookmarks.s3)
                .chain(&self.bookmarks.ftp)
                .find(|p| p.id == id)
                .map(|p| (**p).clone()),
            Some(BookmarkTarget::Alias(i)) => {
                self.ssh_hosts.get(i).map(|h| SftpProfile::new(&h.alias))
            }
            None => None,
        };
        if let Some(profile) = profile {
            self.connect_profile(profile, cx);
        }
    }

    fn render_bookmark_row(
        &self,
        bm: Arc<SftpProfile>,
        current_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let base_title = if bm.nickname.is_empty() {
            bm.host.clone()
        } else {
            bm.nickname.clone()
        };
        let tag = if bm.protocol == ProtocolKind::Ftp {
            "FTP"
        } else if bm.protocol.is_ftp() {
            "FTPS"
        } else if bm.is_s3() {
            "S3"
        } else {
            "SFTP"
        };
        let active = current_id == Some(bm.id);
        let sub = if bm.is_s3() {
            let s3 = bm.s3_options();
            match &s3.bucket {
                Some(b) => format!("{}/{b} · {}", bm.host, s3.region),
                None => format!("{}:{} · {}", bm.host, bm.effective_port(), s3.region),
            }
        } else {
            bookmark::sftp_address(&bm)
        };
        let group_name = self
            .groups
            .catalog
            .members
            .get(&bm.id)
            .and_then(|id| self.groups.catalog.names.iter().find(|(key, _)| key == id))
            .map(|(_, name)| name.clone());
        let target = BookmarkTarget::Saved(bm.id);
        let bm_id = bm.id;
        div()
            .id(SharedString::from(format!("bm-{bm_id}")))
            .w_full()
            .px(px(10.))
            .h(px(52.))
            .rounded(px(8.))
            .flex_none()
            .relative()
            .cursor_pointer()
            .when(self.selected_bookmark == Some(target), |d| {
                d.bg(theme::bg_selected())
            })
            .when(self.selected_bookmark != Some(target), |d| {
                d.hover(|s| s.bg(theme::bg_hover()))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    this.select_bookmark(target, e.click_count, w, cx);
                }),
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                theme::dot(active)
                    .flex_none()
                    .when(!active, |d| d.opacity(0.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(2.))
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().min_w_0().truncate().child(base_title))
                            .when(bm.ssh_key_only() || bm.ssh_login.is_some(), |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("bm-key-{bm_id}")))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .tooltip(crate::terminal::hint(
                                            tr(if bm.ssh_key_only() {
                                                "仅密钥 / 证书"
                                            } else {
                                                "已记住 SSH 密码"
                                            })
                                            .to_owned(),
                                        ))
                                        .child(
                                            (if bm.ssh_key_only() {
                                                Icon::Key
                                            } else {
                                                Icon::Lock
                                            })
                                            .view(13.)
                                            .text_color(theme::text_muted()),
                                        ),
                                )
                            })
                            .when_some(group_name, |d, name| {
                                d.child(
                                    div()
                                        .max_w(px(112.))
                                        .truncate()
                                        .text_color(theme::text_muted())
                                        .text_size(px(12.))
                                        .child(name),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .text_color(theme::text_secondary())
                            .child(
                                div()
                                    .flex_none()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if bm.protocol == ProtocolKind::Ftp {
                                        theme::accent_amber()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .child(tag),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::mono_font())
                                    .child(sub),
                            ),
                    ),
            )
            .child(self.bookmark_actions(bm, cx))
    }

    fn render_ssh_host_row(
        &self,
        i: usize,
        h: SshConfigHost,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let target = BookmarkTarget::Alias(i);
        let host_for_save = h.clone();
        let sub = match (&h.user, &h.hostname) {
            (Some(u), Some(hn)) => format!("{u}@{hn}"),
            (_, Some(hn)) => hn.clone(),
            (Some(u), None) => format!("{u}@{}", h.alias),
            (None, None) => "SSH Alias".into(),
        };
        div()
            .id(("ssh-host", i))
            .px(px(10.))
            .h(px(52.))
            .flex_none()
            .relative()
            .rounded(px(8.))
            .cursor_pointer()
            .when(self.selected_bookmark == Some(target), |d| {
                d.bg(theme::bg_selected())
            })
            .when(self.selected_bookmark != Some(target), |d| {
                d.hover(|s| s.bg(theme::bg_hover()))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    this.select_bookmark(target, e.click_count, w, cx);
                }),
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                theme::dot(active)
                    .flex_none()
                    .when(!active, |d| d.opacity(0.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .truncate()
                            .child(h.alias),
                    )
                    .child(
                        div()
                            .text_color(theme::text_secondary())
                            .font_family(theme::mono_font())
                            .text_size(px(12.))
                            .truncate()
                            .child(sub),
                    ),
            )
            .child(tiny_btn(
                SharedString::from(format!("save-ssh-{i}")),
                tr("收藏"),
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_bookmark_modal(
                        window,
                        ProtocolKind::Sftp,
                        None,
                        Some(&host_for_save),
                        cx,
                    );
                }),
            ))
    }

    pub(super) fn render_bookmarks(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ftp_count = self.bookmarks.ftp.len();
        let sftp_count = self.bookmarks.sftp.len();
        let s3_count = self.bookmarks.s3.len();
        let mounts = self.mounts.clone();
        let watches = self.editor_watches.clone();
        let default_ed = self.default_folder_editor();
        let popup_height = (window.viewport_size().height - px(140.)).clamp(px(340.), px(580.));

        let current = self.bridge.active_profile();
        let current_id = current.as_ref().map(|p| p.id);
        let current_host = current.as_ref().map(|p| p.host.clone());
        let category = self.bookmark_category;
        let ssh_count = if self.groups.filter == groups::Filter::All
            || category == BookmarkCategory::SshConfig
        {
            self.ssh_hosts.len()
        } else {
            0
        };
        let total_count = sftp_count + ftp_count + s3_count + ssh_count;
        let add_default_proto = match category {
            BookmarkCategory::Ftp => ProtocolKind::Ftps,
            BookmarkCategory::S3 => ProtocolKind::S3,
            BookmarkCategory::Sftp | BookmarkCategory::SshConfig => ProtocolKind::Sftp,
            BookmarkCategory::All => current
                .as_ref()
                .map(|p| p.protocol)
                .unwrap_or(ProtocolKind::Sftp),
        };

        let mut groups = vec![
            (BookmarkCategory::Sftp, sftp_count),
            (BookmarkCategory::Ftp, ftp_count),
            (BookmarkCategory::S3, s3_count),
            (BookmarkCategory::SshConfig, ssh_count),
        ];
        groups.retain(|&(group, n)| {
            group == category || (category == BookmarkCategory::All && n > 0)
        });
        let row_count = groups.iter().map(|(_, n)| n + 1).sum();
        let list = if row_count == 0 {
            div()
                .p(px(18.))
                .flex_1()
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap(px(14.))
                .child(Icon::Bookmark.view(32.).text_color(theme::accent_cyan()))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme::text_secondary())
                        .child(tr("还没有书签。新建连接，或导入 JSON、CSV、.duck 文件。")),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(small_btn(
                            "empty-add-sftp",
                            tr("+ 新建 SFTP 书签"),
                            cx.listener(|this, _, window, cx| {
                                this.open_bookmark_modal(
                                    window,
                                    ProtocolKind::Sftp,
                                    None,
                                    None,
                                    cx,
                                );
                            }),
                        ))
                        .child(small_btn(
                            "empty-add-ftp",
                            tr("+ 新建 FTP 书签"),
                            cx.listener(|this, _, w, cx| {
                                this.open_bookmark_modal(w, ProtocolKind::Ftps, None, None, cx)
                            }),
                        ))
                        .child(small_btn(
                            "empty-add-s3",
                            tr("+ 新建 S3 书签"),
                            cx.listener(|this, _, window, cx| {
                                this.open_bookmark_modal(window, ProtocolKind::S3, None, None, cx);
                            }),
                        )),
                )
                .into_any_element()
        } else if groups.len() == 1 && groups[0].1 == 0 {
            let message = match category {
                BookmarkCategory::Ftp => tr("暂无 FTP 书签。点击「+ 新建」添加 FTP 或 FTPS 连接。"),
                BookmarkCategory::Sftp => {
                    tr("暂无 SFTP 书签。点击右上角「+ 新建」添加，或从 SSH Config 收藏。")
                }
                BookmarkCategory::S3 => {
                    tr("暂无 S3 书签。点击右上角「+ 新建」配置 AWS S3 或兼容对象存储。")
                }
                _ => tr("未在 ~/.ssh/config 中发现可用主机别名。"),
            };
            div()
                .flex_1()
                .p(px(22.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .text_center()
                .text_size(px(13.))
                .text_color(theme::text_secondary())
                .child(Icon::Bookmark.view(30.).text_color(theme::text_muted()))
                .child(message)
                .into_any_element()
        } else {
            uniform_list(
                ("sidebar-hosts", category as usize),
                row_count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|row| {
                            let (group, count, item) = bookmark_row(&groups, row)?;
                            let element = match (group, item) {
                                (BookmarkCategory::Sftp, None) => this
                                    .render_protocol_header(
                                        "add-sftp-bm",
                                        tr("SFTP 书签"),
                                        count,
                                        Icon::Server,
                                        Some(ProtocolKind::Sftp),
                                        cx,
                                    )
                                    .into_any_element(),
                                (BookmarkCategory::Ftp, None) => this
                                    .render_protocol_header(
                                        "add-ftp-bm",
                                        "FTP / FTPS",
                                        count,
                                        Icon::Globe,
                                        Some(ProtocolKind::Ftps),
                                        cx,
                                    )
                                    .into_any_element(),
                                (BookmarkCategory::S3, None) => this
                                    .render_protocol_header(
                                        "add-s3-bm",
                                        tr("S3 对象存储"),
                                        count,
                                        Icon::Cloud,
                                        Some(ProtocolKind::S3),
                                        cx,
                                    )
                                    .into_any_element(),
                                (BookmarkCategory::SshConfig, None) => this
                                    .render_protocol_header(
                                        "ssh-config-hdr",
                                        "~/.ssh/config",
                                        count,
                                        Icon::Terminal,
                                        None,
                                        cx,
                                    )
                                    .into_any_element(),
                                (BookmarkCategory::SshConfig, Some(i)) => {
                                    let host = this.ssh_hosts.get(i)?;
                                    let active =
                                        current_host.as_deref() == Some(host.alias.as_str());
                                    this.render_ssh_host_row(i, host.clone(), active, cx)
                                        .into_any_element()
                                }
                                (BookmarkCategory::Ftp, Some(i)) => this
                                    .render_bookmark_row(
                                        this.bookmarks.ftp.get(i)?.clone(),
                                        current_id,
                                        cx,
                                    )
                                    .into_any_element(),
                                (BookmarkCategory::Sftp | BookmarkCategory::S3, Some(i)) => {
                                    let saved = if group == BookmarkCategory::S3 {
                                        &this.bookmarks.s3
                                    } else {
                                        &this.bookmarks.sftp
                                    };
                                    this.render_bookmark_row(saved.get(i)?.clone(), current_id, cx)
                                        .into_any_element()
                                }
                                (BookmarkCategory::All, _) => return None,
                            };
                            Some(
                                div()
                                    .w_full()
                                    .h(px(56.))
                                    .px(px(10.))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .child(element),
                            )
                        })
                        .collect()
                }),
            )
            .flex_1()
            .min_h_0()
            .into_any_element()
        };

        let card = div()
            .id("bookmarks-popup")
            .w(px(588.))
            .max_w(gpui::relative(0.94))
            .h(popup_height)
            .rounded(px(14.))
            .bg(theme::bg_sidebar())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                // Bookmarks header
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(18.))
                    .h(px(64.))
                    .flex_none()
                    .bg(theme::bg_surface())
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(Icon::Bookmark.view(20.).text_color(theme::accent_cyan()))
                            .child(
                                div().flex().flex_col().child(tr("书签与连接")).child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .text_color(theme::text_secondary())
                                        .child(tr("双击或回车连接")),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("bm-import-tip")
                                    .tooltip(crate::terminal::hint(
                                        tr("选择 JSON 或 CSV 书签文件").to_owned(),
                                    ))
                                    .child(tiny_btn(
                                        "bm-import",
                                        tr("导入"),
                                        cx.listener(|s, _, _, cx| s.import_batch(cx)),
                                    )),
                            )
                            .when(category != BookmarkCategory::SshConfig, |d| {
                                d.child(
                                    div()
                                        .id("bm-export-tip")
                                        .tooltip(crate::terminal::hint(
                                            tr("按当前筛选导出 JSON 或 CSV").to_owned(),
                                        ))
                                        .child(tiny_btn(
                                            "bm-export",
                                            tr("导出"),
                                            cx.listener(|s, _, w, cx| s.export_batch(w, cx)),
                                        )),
                                )
                            })
                            .child(tiny_btn(
                                "btn-import-duck",
                                ".duck",
                                cx.listener(|this, _, _, cx| this.pick_and_import_duck(cx)),
                            ))
                            .child(tool_separator())
                            .child(action_btn(
                                "btn-add-bm",
                                tr("新建"),
                                theme::accent_cyan(),
                                cx.listener(move |this, _, window, cx| {
                                    this.open_bookmark_modal(
                                        window,
                                        add_default_proto,
                                        None,
                                        None,
                                        cx,
                                    );
                                }),
                            ))
                            .child(crate::icons::popup_close("close-bookmarks").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, _, _, cx| s.toggle_bookmarks(cx)),
                            )),
                    ),
            )
            .child(
                // Protocol category tabs
                div()
                    .id("bookmark-tabs")
                    .overflow_x_scroll()
                    .h(px(36.))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(tab_btn(
                        "bm-cat-all",
                        tf!("全部 ({total_count})", "All ({total_count})"),
                        category == BookmarkCategory::All,
                        cx.listener(|this, _, _, cx| {
                            this.pending_delete = None;
                            this.selected_bookmark = None;
                            this.bookmark_category = BookmarkCategory::All;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-sftp",
                        format!("SFTP ({})", sftp_count),
                        category == BookmarkCategory::Sftp,
                        cx.listener(|this, _, _, cx| {
                            this.pending_delete = None;
                            this.selected_bookmark = None;
                            this.bookmark_category = BookmarkCategory::Sftp;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-ftp",
                        format!("FTP ({ftp_count})"),
                        category == BookmarkCategory::Ftp,
                        cx.listener(|this, _, _, cx| {
                            this.pending_delete = None;
                            this.selected_bookmark = None;
                            this.bookmark_category = BookmarkCategory::Ftp;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-s3",
                        format!("S3 ({})", s3_count),
                        category == BookmarkCategory::S3,
                        cx.listener(|this, _, _, cx| {
                            this.pending_delete = None;
                            this.selected_bookmark = None;
                            this.bookmark_category = BookmarkCategory::S3;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-ssh",
                        format!("SSH Config ({})", self.ssh_hosts.len()),
                        category == BookmarkCategory::SshConfig,
                        cx.listener(|this, _, _, cx| {
                            this.pending_delete = None;
                            this.selected_bookmark = None;
                            this.bookmark_category = BookmarkCategory::SshConfig;
                            cx.notify();
                        }),
                    )),
            )
            .when(category != BookmarkCategory::SshConfig, |d| {
                d.child(self.group_bar(cx))
            })
            .when_some(self.exchange_notice.clone(), |d, (text, error)| {
                let color = if error {
                    theme::accent_red()
                } else {
                    theme::accent_green()
                };
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(6.))
                        .bg(theme::tint(color, 0.08))
                        .text_color(color)
                        .text_size(px(12.))
                        .child(if error { Icon::File } else { Icon::Check }.view(14.))
                        .child(div().flex_1().min_w_0().child(text))
                        .child(tiny_btn(
                            "exchange-dismiss",
                            "×",
                            cx.listener(|s, _, _, cx| {
                                s.exchange_notice = None;
                                cx.notify();
                            }),
                        )),
                )
            })
            .child(list)
            .when(!mounts.is_empty() || !watches.is_empty(), |d| {
                d.child(
                    div()
                        .id("mounts")
                        .max_h(gpui::relative(0.45))
                        .overflow_y_scroll()
                        .border_t_1()
                        .border_color(theme::border())
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .when(!mounts.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .child(tf!(
                                        "按需编辑挂载 ({})",
                                        "Mounted Folders ({})",
                                        mounts.len()
                                    )),
                            )
                        })
                        .children(
                            mounts
                                .into_iter()
                                .map(|m| {
                                    let mid = m.id;
                                    let ed_opt = default_ed.clone();
                                    div()
                                        .p(px(8.))
                                        .rounded(px(6.))
                                        .bg(theme::bg_surface())
                                        .border_1()
                                        .border_color(theme::border())
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(m.label),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(theme::text_secondary())
                                                .child(tf!(
                                                    "NFS:{} · 按需 {} 文件 ({}) · 待回传 {}",
                                                    "NFS:{} · {} files ({}) · {} pending",
                                                    m.port,
                                                    m.metrics.hydrated_files,
                                                    theme::format_bytes(m.metrics.bytes_downloaded),
                                                    m.metrics.pending_dirty_files
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(4.))
                                                .when_some(ed_opt, |el, ed| {
                                                    el.child(tiny_btn(
                                                        SharedString::from(format!(
                                                            "open-mount-{mid}"
                                                        )),
                                                        tr("打开"),
                                                        cx.listener(move |this, _, _, cx| {
                                                            if let Err(e) = this
                                                                .bridge
                                                                .open_mount_in_editor(mid, &ed)
                                                            {
                                                                this.set_status(
                                                                    tf!(
                                                                        "打开失败: {e}",
                                                                        "Could not open: {e}"
                                                                    ),
                                                                    true,
                                                                    cx,
                                                                );
                                                            }
                                                        }),
                                                    ))
                                                })
                                                .child(tiny_btn(
                                                    SharedString::from(format!(
                                                        "flush-mount-{mid}"
                                                    )),
                                                    tr("回传"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.flush_mount(mid, cx);
                                                    }),
                                                ))
                                                .child(tiny_btn(
                                                    SharedString::from(format!("unmount-{mid}")),
                                                    tr("卸载"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.unmount_folder(mid, cx);
                                                    }),
                                                )),
                                        )
                                })
                                .collect::<Vec<_>>(),
                        )
                        .when(!watches.is_empty(), |el| {
                            el.child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .child(tf!(
                                        "单文件监听 ({})",
                                        "Watched Files ({})",
                                        watches.len()
                                    )),
                            )
                            .children(watches.into_iter().map(|w| {
                                let wid = w.id;
                                let name = w.remote_path.file_name().unwrap_or("file").to_string();
                                div()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(5.))
                                    .bg(theme::bg_surface())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .text_color(theme::text_primary())
                                                    .child(name),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(theme::text_muted())
                                                    .child(w.status),
                                            ),
                                    )
                                    .child(tiny_btn(
                                        SharedString::from(format!("stop-watch-{wid}")),
                                        tr("停止"),
                                        cx.listener(move |this, _, _, cx| {
                                            this.bridge.stop_editor_watch(wid);
                                            this.editor_watches =
                                                this.bridge.editor_watches_snapshot();
                                            cx.notify();
                                        }),
                                    ))
                            }))
                        }),
                )
            });

        div()
            .id("bookmarks-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(theme::modal_backdrop())
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.toggle_bookmarks(cx)),
            )
            .child(card)
    }
}
