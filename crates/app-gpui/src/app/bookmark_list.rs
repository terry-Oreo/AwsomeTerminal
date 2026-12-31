use super::*;

// This category also holds the saved SSH connections used by the terminal.
// Individual rows and the connection form still identify the wire protocol.
fn sessions_label() -> &'static str {
    if crate::i18n::english() {
        "Sessions"
    } else {
        "会话"
    }
}

fn connection_icon(icon: Icon, active: bool) -> gpui::Div {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(active, |d| d.child(theme::dot(true)))
        .when(!active, |d| {
            d.child(icon.view(15.).text_color(theme::text_muted()))
        })
}

// Keep the original positions so selecting a filtered SSH alias still connects
// to and bookmarks that exact host, including when names overlap.
struct Matches {
    sftp: Vec<usize>,
    ftp: Vec<usize>,
    s3: Vec<usize>,
    aliases: Vec<usize>,
}

pub(super) fn profile_matches(p: &SftpProfile, needle: &str) -> bool {
    let contains = |s: &str| s.to_lowercase().contains(needle);
    needle.is_empty()
        || needle == p.protocol.scheme()
        || (needle == "ssh" && p.protocol == ProtocolKind::Sftp)
        || (needle == "ftps" && p.protocol == ProtocolKind::FtpsImplicit)
        || contains(&p.nickname)
        || contains(&p.host)
        || (!p.is_s3() && p.username.as_deref().is_some_and(contains))
        || p.s3
            .as_ref()
            .is_some_and(|opts| opts.bucket.as_deref().is_some_and(contains))
}

impl Matches {
    fn new(bookmarks: &BookmarkGroups, hosts: &[SshConfigHost], needle: &str) -> Self {
        let filter_profiles = |items: &[Arc<SftpProfile>]| {
            items
                .iter()
                .enumerate()
                .filter_map(|(i, p)| profile_matches(p, needle).then_some(i))
                .collect()
        };
        let contains = |s: &str| s.to_lowercase().contains(needle);
        Self {
            sftp: filter_profiles(&bookmarks.sftp),
            ftp: filter_profiles(&bookmarks.ftp),
            s3: filter_profiles(&bookmarks.s3),
            aliases: hosts
                .iter()
                .enumerate()
                .filter_map(|(i, h)| {
                    (needle.is_empty()
                        || contains(&h.alias)
                        || h.hostname.as_deref().is_some_and(contains)
                        || h.user.as_deref().is_some_and(contains))
                    .then_some(i)
                })
                .collect(),
        }
    }

    fn groups(
        &self,
        category: BookmarkCategory,
        all_groups: bool,
    ) -> Vec<(BookmarkCategory, usize)> {
        use BookmarkCategory::*;
        [
            (Sftp, self.sftp.len()),
            (Ftp, self.ftp.len()),
            (S3, self.s3.len()),
            (SshConfig, self.aliases.len()),
        ]
        .into_iter()
        .filter(|&(group, n)| {
            group == category || (category == All && n > 0 && (group != SshConfig || all_groups))
        })
        .collect()
    }

    fn target(
        &self,
        bookmarks: &BookmarkGroups,
        group: BookmarkCategory,
        item: usize,
    ) -> Option<BookmarkTarget> {
        let profile = match group {
            BookmarkCategory::Sftp => bookmarks.sftp.get(*self.sftp.get(item)?)?,
            BookmarkCategory::Ftp => bookmarks.ftp.get(*self.ftp.get(item)?)?,
            BookmarkCategory::S3 => bookmarks.s3.get(*self.s3.get(item)?)?,
            BookmarkCategory::SshConfig => {
                return Some(BookmarkTarget::Alias(*self.aliases.get(item)?));
            }
            BookmarkCategory::All => return None,
        };
        Some(BookmarkTarget::Saved(profile.id))
    }
}

// A lone category has already been identified by its tab. Use the same
// projection for the virtual list and keyboard selection.
fn visible_bookmark_rows(groups: &[(BookmarkCategory, usize)]) -> std::ops::Range<usize> {
    usize::from(groups.len() == 1)..groups.iter().map(|(_, count)| count + 1).sum()
}

impl MySftpApp {
    pub(super) fn default_bookmark_protocol(&self) -> ProtocolKind {
        match self.bookmark_category {
            BookmarkCategory::Ftp => ProtocolKind::Ftps,
            BookmarkCategory::S3 => ProtocolKind::S3,
            BookmarkCategory::Sftp | BookmarkCategory::SshConfig => ProtocolKind::Sftp,
            BookmarkCategory::All => self
                .bridge
                .active_profile()
                .as_ref()
                .map(|p| p.protocol)
                .unwrap_or(ProtocolKind::Sftp),
        }
    }

    pub(super) fn set_bookmark_category(
        &mut self,
        category: BookmarkCategory,
        cx: &mut Context<Self>,
    ) {
        self.pending_delete = None;
        self.selected_bookmark = None;
        self.bookmark_scroll
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.bookmark_category = category;
        cx.notify();
    }

    pub(super) fn close_bookmarks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.toggle_bookmarks(cx);
        w.focus(&self.focus_handle(cx), cx);
    }

    pub(super) fn clear_bookmark_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.bookmark_filter.update(cx, |i, cx| i.clear(cx));
        self.selected_bookmark = None;
        self.pending_delete = None;
        self.bookmark_scroll
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        w.focus(&self.bookmark_filter.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn bookmark_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let searching = self.bookmark_filter.focus_handle(cx).is_focused(w);
        if !searching && !self.focus_handle.is_focused(w) {
            return false;
        }
        let input = self.bookmark_filter.read(cx);
        if searching && input.composing() {
            return key == "escape";
        }
        if key == "escape" && !input.value().is_empty() {
            self.clear_bookmark_search(w, cx);
            return true;
        }
        if !matches!(key, "up" | "down" | "enter") {
            return false;
        }
        if key == "enter" && self.selected_bookmark.is_some() {
            w.focus(&self.focus_handle, cx);
            self.connect_selected(cx);
            return true;
        }
        let needle = input.value().trim().to_lowercase();
        if key == "enter" && needle.is_empty() {
            return false;
        }
        let matches = Matches::new(&self.bookmarks, &self.ssh_hosts, &needle);
        let groups = matches.groups(
            self.bookmark_category,
            self.groups.filter == groups::Filter::All,
        );
        let targets = visible_bookmark_rows(&groups)
            .enumerate()
            .filter_map(|(row, index)| {
                let (group, _, item) = bookmark_row(&groups, index)?;
                let target = matches.target(&self.bookmarks, group, item?)?;
                Some((row, target))
            })
            .collect::<Vec<_>>();
        if targets.is_empty() {
            return true;
        }
        let last = targets.len() - 1;
        let selected = targets
            .iter()
            .position(|&(_, t)| Some(t) == self.selected_bookmark);
        let index = match (key, selected) {
            ("up", Some(i)) => i.saturating_sub(1),
            ("up", None) => last,
            (_, Some(i)) => (i + 1).min(last),
            _ => 0,
        };
        let (row, target) = targets[index];
        self.selected_bookmark = Some(target);
        self.bookmark_scroll
            .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        if key == "enter" && targets.len() == 1 {
            w.focus(&self.focus_handle, cx);
            self.connect_selected(cx);
        }
        cx.notify();
        true
    }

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
            .child(div().flex_1())
            .when_some(add_protocol, |el, proto| {
                let label = tf!("新建 {title}", "New {title}");
                el.child(
                    div()
                        .id(id)
                        .role(gpui::Role::Button)
                        .aria_label(label.clone())
                        .tooltip(crate::terminal::hint(label))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::bg_hover()))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.open_bookmark_modal(w, proto, None, None, cx)
                        }))
                        .child(Icon::Plus.view(15.)),
                )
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
        let tag = bm.protocol.scheme().to_ascii_uppercase();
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
        let activate = cx.listener(move |s, _: &(), w, cx| s.select_bookmark(target, 2, w, cx));
        div()
            .id(SharedString::from(format!("bm-{bm_id}")))
            .group("bookmark-row")
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                activate(&(), w, cx)
            })
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!("{base_title} · {tag} · {sub}"))
            .aria_selected(self.selected_bookmark == Some(target))
            .w_full()
            .px(px(10.))
            .h(px(42.))
            .rounded(px(6.))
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
            .child(connection_icon(
                if bm.is_s3() {
                    Icon::Cloud
                } else if bm.protocol.is_ftp() {
                    Icon::Globe
                } else {
                    Icon::Server
                },
                active,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .line_height(px(16.))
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
            .child(self.bookmark_actions(bm, cx).when(
                self.selected_bookmark != Some(target) && self.pending_delete != Some(bm_id),
                |d| d.opacity(0.).group_hover("bookmark-row", |s| s.opacity(1.)),
            ))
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
        let activate = cx.listener(move |s, _: &(), w, cx| s.select_bookmark(target, 2, w, cx));
        div()
            .id(("ssh-host", i))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                activate(&(), w, cx)
            })
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!("{} · {sub}", h.alias))
            .aria_selected(self.selected_bookmark == Some(target))
            .px(px(10.))
            .h(px(42.))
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
            .child(connection_icon(Icon::Terminal, active))
            .child(
                div()
                    .line_height(px(16.))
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
        let needle = self.bookmark_filter.read(cx).value().trim().to_lowercase();
        let matches = Matches::new(&self.bookmarks, &self.ssh_hosts, &needle);
        let ftp_count = matches.ftp.len();
        let sftp_count = matches.sftp.len();
        let s3_count = matches.s3.len();
        let alias_count = matches.aliases.len();
        let mounts = self.mounts.clone();
        let watches = self.editor_watches.clone();
        let default_ed = self.default_folder_editor();
        let popup_height = (window.viewport_size().height - px(114.)).clamp(px(340.), px(620.));

        let current = self.bridge.active_profile();
        let current_id = current.as_ref().map(|p| p.id);
        let current_host = current.as_ref().map(|p| p.host.clone());
        let category = self.bookmark_category;
        let ssh_count = if self.groups.filter == groups::Filter::All {
            alias_count
        } else {
            0
        };
        let total_count = sftp_count + ftp_count + s3_count + ssh_count;
        let add_default_proto = self.default_bookmark_protocol();

        let groups = matches.groups(category, self.groups.filter == groups::Filter::All);
        let rows = visible_bookmark_rows(&groups);
        let row_count = rows.len();
        let list = if !needle.is_empty() && groups.iter().all(|&(_, count)| count == 0) {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .text_color(theme::text_secondary())
                .text_size(px(13.))
                .child(Icon::Search.view(26.).text_color(theme::text_muted()))
                .child(tf!("没有匹配的书签", "No matching bookmarks"))
                .child(small_btn(
                    "reset-bookmark-filter",
                    tf!("清除搜索", "Clear Search"),
                    cx.listener(|s, _, w, cx| s.clear_bookmark_search(w, cx)),
                ))
                .into_any_element()
        } else if row_count == 0 {
            let message = match category {
                BookmarkCategory::SshConfig => {
                    tr("未在 ~/.ssh/config 中发现可用主机别名。").to_owned()
                }
                BookmarkCategory::Ftp => tf!("暂无 FTP 或 FTPS 书签", "No FTP or FTPS bookmarks"),
                BookmarkCategory::Sftp => tf!("暂无已保存的会话", "No saved sessions"),
                BookmarkCategory::S3 => tf!("暂无 S3 书签", "No S3 bookmarks"),
                BookmarkCategory::All => tf!("还没有书签", "No bookmarks yet"),
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap(px(10.))
                .child(Icon::Bookmark.view(30.).text_color(theme::text_muted()))
                .child(
                    div()
                        .text_color(theme::text_secondary())
                        .text_size(px(13.))
                        .child(message),
                )
                .when(category != BookmarkCategory::SshConfig, |d| {
                    d.child(
                        file_link(
                            "empty-add-bookmark",
                            Icon::Plus,
                            tf!("新建书签", "New Bookmark"),
                            cx.listener(move |s, _, w, cx| {
                                s.open_bookmark_modal(w, add_default_proto, None, None, cx)
                            }),
                        )
                        .text_color(theme::accent_cyan()),
                    )
                })
                .into_any_element()
        } else {
            uniform_list(
                ("sidebar-hosts", category as usize),
                row_count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|row| {
                            let (group, count, item) = bookmark_row(&groups, row + rows.start)?;
                            let element = match (group, item) {
                                (BookmarkCategory::Sftp, None) => this
                                    .render_protocol_header(
                                        "add-sftp-bm",
                                        sessions_label(),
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
                                    let i = *matches.aliases.get(i)?;
                                    let host = this.ssh_hosts.get(i)?;
                                    let active =
                                        current_host.as_deref() == Some(host.alias.as_str());
                                    this.render_ssh_host_row(i, host.clone(), active, cx)
                                        .into_any_element()
                                }
                                (BookmarkCategory::Ftp, Some(i)) => this
                                    .render_bookmark_row(
                                        this.bookmarks.ftp.get(*matches.ftp.get(i)?)?.clone(),
                                        current_id,
                                        cx,
                                    )
                                    .into_any_element(),
                                (BookmarkCategory::Sftp | BookmarkCategory::S3, Some(i)) => {
                                    let saved = if group == BookmarkCategory::S3 {
                                        this.bookmarks.s3.get(*matches.s3.get(i)?)?
                                    } else {
                                        this.bookmarks.sftp.get(*matches.sftp.get(i)?)?
                                    };
                                    this.render_bookmark_row(saved.clone(), current_id, cx)
                                        .into_any_element()
                                }
                                (BookmarkCategory::All, _) => return None,
                            };
                            Some(
                                div()
                                    .w_full()
                                    .h(px(44.))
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
            .track_scroll(&self.bookmark_scroll)
            .flex_1()
            .min_h_0()
            .into_any_element()
        };

        let card = div()
            .id("bookmarks-popup")
            .role(gpui::Role::Dialog)
            .aria_label(tr("书签与连接"))
            .w(px(640.))
            .max_w(gpui::relative(0.94))
            .h(popup_height)
            .rounded(px(11.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(19.))
                    .pr(px(14.))
                    .h(px(50.))
                    .flex_none()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(tr("书签")),
                    )
                    .child(
                        search_box(
                            "bookmark-search",
                            &self.bookmark_filter,
                            window,
                            cx,
                            cx.listener(|s, _, w, cx| s.clear_bookmark_search(w, cx)),
                        )
                        .w(px(226.)),
                    )
                    .child(file_link(
                        "btn-add-bm",
                        Icon::Plus,
                        tr("新建"),
                        cx.listener(move |s, _, w, cx| {
                            s.open_bookmark_modal(w, add_default_proto, None, None, cx)
                        }),
                    ))
                    .child(
                        crate::icons::popup_close("close-bookmarks")
                            .role(gpui::Role::Button)
                            .aria_label(tr("关闭"))
                            .on_click(cx.listener(|s, _, w, cx| s.close_bookmarks(w, cx))),
                    ),
            )
            .child(
                div()
                    .id("bookmark-tabs")
                    .role(gpui::Role::TabList)
                    .aria_label(tf!("书签分类", "Bookmark Categories"))
                    .mx(px(16.))
                    .mb(px(8.))
                    .h(px(30.))
                    .flex_none()
                    .p(px(2.))
                    .gap(px(2.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .bg(theme::tint(theme::text_primary(), 0.065))
                    .children(
                        [
                            (
                                "bm-cat-all",
                                BookmarkCategory::All,
                                tf!("全部", "All"),
                                total_count,
                            ),
                            (
                                "bm-cat-sftp",
                                BookmarkCategory::Sftp,
                                sessions_label().into(),
                                sftp_count,
                            ),
                            ("bm-cat-ftp", BookmarkCategory::Ftp, "FTP".into(), ftp_count),
                            ("bm-cat-s3", BookmarkCategory::S3, "S3".into(), s3_count),
                            (
                                "bm-cat-ssh",
                                BookmarkCategory::SshConfig,
                                "SSH Config".into(),
                                alias_count,
                            ),
                        ]
                        .into_iter()
                        .map(|(id, group, title, count)| {
                            let active = group == category;
                            let detail = tf!("{title} · {count} 项", "{title} · {count} items");
                            div()
                                .id(id)
                                .role(gpui::Role::Tab)
                                .aria_label(detail.clone())
                                .aria_selected(active)
                                .tooltip(crate::terminal::hint(detail))
                                .h_full()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .text_size(px(13.))
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .when(active, |d| {
                                    d.bg(theme::bg_base())
                                        .shadow_sm()
                                        .text_color(theme::text_primary())
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                })
                                .when(!active, |d| {
                                    d.hover(|s| {
                                        s.text_color(theme::text_primary()).bg(theme::bg_hover())
                                    })
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.set_bookmark_category(group, cx);
                                }))
                                .child(title)
                        }),
                    ),
            )
            .when(
                category != BookmarkCategory::SshConfig && self.show_group_filters(),
                |d| d.child(self.group_bar(cx)),
            )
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
            .child(
                div()
                    .id("bookmark-list")
                    .role(gpui::Role::ListBox)
                    .aria_label(tr("书签"))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list),
            )
            .when(!mounts.is_empty() || !watches.is_empty(), |d| {
                d.child(
                    div()
                        .id("mounts")
                        .max_h(gpui::relative(0.28))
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
            })
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(10.))
                    .pr(px(16.))
                    .bg(theme::bg_surface())
                    .child(
                        file_link(
                            "bm-import",
                            Icon::Download,
                            tr("导入"),
                            cx.listener(|s, _, _, cx| s.import_batch(cx)),
                        )
                        .tooltip(crate::terminal::hint(tf!(
                            "导入 JSON、CSV 或 .duck 书签",
                            "Import JSON, CSV or .duck bookmarks"
                        ))),
                    )
                    .when(category != BookmarkCategory::SshConfig, |d| {
                        d.child(
                            file_link(
                                "bm-export",
                                Icon::Upload,
                                tr("导出"),
                                cx.listener(|s, _, w, cx| s.export_batch(w, cx)),
                            )
                            .tooltip(crate::terminal::hint(tr("按当前筛选导出 JSON 或 CSV"))),
                        )
                        .when(!self.show_group_filters(), |d| {
                            d.child(file_link(
                                "add-group",
                                Icon::Plus,
                                tf!("新建分组", "New Group"),
                                cx.listener(|s, _, w, cx| s.edit_group(None, w, cx)),
                            ))
                        })
                    })
                    .child(div().flex_1().min_w_0())
                    .child(
                        div()
                            .id("connect-bookmark")
                            .role(gpui::Role::Button)
                            .aria_label(tr("连接"))
                            .tooltip(crate::terminal::hint(tr("双击或回车连接")))
                            .h(px(30.))
                            .px(px(20.))
                            .rounded(px(7.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme::accent_cyan())
                            .text_color(theme::on_accent())
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(
                                self.selected_bookmark.is_some() && self.pending_delete.is_none(),
                                |d| {
                                    d.cursor_pointer().hover(|s| s.opacity(0.88)).on_click(
                                        cx.listener(|s, _, w, cx| {
                                            w.focus(&s.focus_handle, cx);
                                            s.connect_selected(cx);
                                        }),
                                    )
                                },
                            )
                            .when(
                                self.selected_bookmark.is_none() || self.pending_delete.is_some(),
                                |d| d.opacity(0.4),
                            )
                            .child(tr("连接")),
                    ),
            );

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
                cx.listener(|s, _, w, cx| s.close_bookmarks(w, cx)),
            )
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_protocol_and_search_results_skip_only_the_redundant_heading() {
        use BookmarkCategory::*;
        let rows = |groups: &[(BookmarkCategory, usize)]| {
            visible_bookmark_rows(groups)
                .map(|row| {
                    let (kind, _, index) = bookmark_row(groups, row).unwrap();
                    (kind, index)
                })
                .collect::<Vec<_>>()
        };
        assert!(rows(&[]).is_empty());
        assert!(rows(&[(S3, 0)]).is_empty());
        assert_eq!(rows(&[(Sftp, 2)]), [(Sftp, Some(0)), (Sftp, Some(1))]);
        assert_eq!(
            rows(&[(S3, 1), (SshConfig, 1)]),
            [
                (S3, None),
                (S3, Some(0)),
                (SshConfig, None),
                (SshConfig, Some(0))
            ]
        );
    }

    #[test]
    fn saved_sessions_keep_their_protocol_and_search_index() {
        let session = SftpProfile::new("atlas.example");
        let id = session.id;
        let mut ftp = SftpProfile::new("storage.example");
        ftp.protocol = ProtocolKind::FtpsImplicit;
        let bookmarks = BookmarkGroups::from(vec![ftp, session]);
        for needle in ["sftp", "ssh"] {
            let matches = Matches::new(&bookmarks, &[], needle);
            assert_eq!(matches.sftp, [0]);
            assert!(matches.ftp.is_empty());
            assert!(
                matches.target(&bookmarks, BookmarkCategory::Sftp, 0)
                    == Some(BookmarkTarget::Saved(id))
            );
        }
        assert_eq!(Matches::new(&bookmarks, &[], "ftps").ftp, [0]);
        assert_eq!(Matches::new(&bookmarks, &[], "ftps-implicit").ftp, [0]);
        assert!(Matches::new(&bookmarks, &[], "ftp").sftp.is_empty());
    }

    #[test]
    fn filtered_rows_use_original_indices_and_exclude_unrelated_aliases() {
        let mut s3 = SftpProfile::new_s3("s3.test");
        s3.s3.as_mut().unwrap().bucket = Some("release-assets".into());
        s3.username = Some("private-key".into());
        assert!(profile_matches(&s3, "assets"));
        assert!(!profile_matches(&s3, "private-key"));
        let mut server = SftpProfile::new("web.test");
        server.nickname = "Release 生产".into();
        let expected = server.id;
        let bookmarks = BookmarkGroups::from(vec![SftpProfile::new("test"), s3, server]);
        let hosts = ["backup", "Release"].map(|name| SshConfigHost {
            alias: name.into(),
            hostname: None,
            user: None,
            port: None,
        });
        let hits = Matches::new(&bookmarks, &hosts, "release");
        use BookmarkCategory::*;
        assert_eq!(hits.groups(All, true), [(Sftp, 1), (S3, 1), (SshConfig, 1)]);
        assert_eq!(hits.groups(All, false), [(Sftp, 1), (S3, 1)]);
        assert_eq!(hits.groups(SshConfig, false), [(SshConfig, 1)]);
        assert!(hits.target(&bookmarks, SshConfig, 0) == Some(BookmarkTarget::Alias(1)));
        assert!(hits.target(&bookmarks, Sftp, 0) == Some(BookmarkTarget::Saved(expected)));
        assert_eq!(Matches::new(&bookmarks, &hosts, "生产").sftp, [1]);
    }
}
