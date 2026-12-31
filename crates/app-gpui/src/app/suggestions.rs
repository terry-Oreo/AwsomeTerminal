//! Quick Connect shows suggestions only when the user types or requests them.
use super::*;

pub(super) mod recent;

#[derive(Default)]
pub(super) struct Suggestions {
    rows: Vec<Destination>,
    selected: Option<usize>,
    has_history: bool,
}

struct Destination {
    label: String,
    bookmark: Option<Uuid>,
    history: Option<i64>,
    address: String,
}

fn safe_host(host: &str) -> bool {
    !host.is_empty()
        && !host.contains(['@', '?', '#', '/', '\\'])
        && !host.chars().any(|c| c.is_whitespace() || c.is_control())
        && (!host.contains(':')
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::Ipv6Addr>()
                .is_ok())
}

fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{}]:{port}", host.trim_matches(['[', ']']))
    } else {
        format!("{host}:{port}")
    }
}

fn bookmark_label(p: &SftpProfile) -> Option<String> {
    if !safe_host(&p.host) {
        return None;
    }
    let mut target = endpoint(&p.host, p.effective_port());
    if p.is_s3() {
        if let Some(bucket) =
            p.s3.as_ref()
                .and_then(|opts| opts.bucket.as_deref())
                .filter(|s| safe_host(s))
        {
            target.push('/');
            target.push_str(bucket);
        }
    } else if let Some(user) = p
        .username
        .as_deref()
        .filter(|s| !s.is_empty() && !s.contains([':', '?', '#', '/']))
    {
        target = format!("{user}@{target}");
    }
    let mut label = format!("{}   {target}", p.protocol.scheme().to_uppercase());
    if let Some(name) = safe_nickname(p) {
        label.push_str(&format!("  ·  {name}"));
    }
    Some(label)
}

fn safe_nickname(p: &SftpProfile) -> Option<&str> {
    let repeats = |value: &str| !value.is_empty() && p.nickname.contains(value);
    (p.nickname != p.host
        && !p.nickname.is_empty()
        && !p.nickname.chars().any(char::is_control)
        && !p.nickname.contains([':', '/', '?', '#', '@', '='])
        && !(p.is_s3() && p.username.as_deref().is_some_and(repeats))
        && !p
            .s3
            .as_ref()
            .and_then(|s| s.session_token.as_deref())
            .is_some_and(repeats))
    .then_some(p.nickname.as_str())
}

fn saved_visit(h: &core_store::HistoryEntry, p: &SftpProfile) -> bool {
    h.bookmark_id == Some(p.id)
        && h.protocol == Some(p.protocol)
        && h.host == p.host
        && h.port == p.effective_port()
        && (p.is_s3() || h.username == p.username.as_deref().unwrap_or_default())
}

impl Destination {
    fn recent(h: &core_store::HistoryEntry) -> Option<Self> {
        if !safe_host(&h.host) {
            return None;
        }
        let endpoint = endpoint(&h.host, h.port);
        // Legacy rows have no protocol. Their username may be an S3 key.
        // Offer only the host, never guess credentials or the last folder.
        let (label, address) = match h.protocol {
            Some(proto) if proto != ProtocolKind::S3 => {
                let user = if h.username.is_empty() {
                    String::new()
                } else if h.username.contains([':', '?', '/', '#'])
                    || h.username.chars().any(char::is_control)
                {
                    return None;
                } else {
                    format!("{}@", h.username.replace('@', "%40"))
                };
                let scheme = proto.scheme();
                (
                    format!("{}   {user}{endpoint}", scheme.to_uppercase()),
                    format!("{scheme}://{user}{endpoint}"),
                )
            }
            Some(_) => (format!("S3   {endpoint}"), h.host.clone()),
            None => (
                tf!("协议待确认   {endpoint}", "Check protocol   {endpoint}"),
                h.host.clone(),
            ),
        };
        Some(Self {
            label,
            address,
            history: Some(h.id),
            bookmark: None,
        })
    }
}

impl Suggestions {
    pub(super) fn selected_history(&self) -> Option<i64> {
        self.rows.get(self.selected?)?.history
    }

    pub(super) fn visible(&self) -> bool {
        !self.rows.is_empty()
    }

    fn load(store: &core_store::AppStore, query: &str, hidden: bool) -> Self {
        let history = if hidden {
            Vec::new()
        } else {
            store.recent_history(80).unwrap_or_default()
        };
        let needle = query.trim().to_lowercase();
        let mut rows = Vec::new();
        if !needle.is_empty() {
            for p in store.list_bookmarks().unwrap_or_default() {
                let Some(label) = bookmark_label(&p) else {
                    continue;
                };
                if !label.to_lowercase().contains(&needle)
                    && !bookmark_list::profile_matches(&p, &needle)
                {
                    continue;
                }
                let recent = history.iter().find(|h| saved_visit(h, &p));
                rows.push(Destination {
                    label,
                    history: recent.map(|h| h.id),
                    bookmark: Some(p.id),
                    address: String::new(),
                });
                if rows.len() == 4 {
                    break;
                }
            }
        }
        for h in &history {
            if rows.len() == 5 {
                break;
            }
            let Some(row) = Destination::recent(h) else {
                continue;
            };
            if row.label.to_lowercase().contains(&needle)
                && !rows
                    .iter()
                    .any(|r| r.label == row.label || r.history == row.history)
            {
                rows.push(row);
            }
        }
        Self {
            rows,
            selected: None,
            has_history: !history.is_empty(),
        }
    }

    fn step(&mut self, down: bool) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        self.selected = Some(match self.selected {
            Some(i) => (i + if down { 1 } else { n - 1 }) % n,
            None if down => 0,
            None => n - 1,
        });
    }
}

impl MySftpApp {
    pub(super) fn suggest(&mut self, query: &str, cx: &mut Context<Self>) {
        self.suggestions = if self.connected_label.is_some()
            || self.connecting
            || query.trim().is_empty()
            || is_path_address(query)
        {
            Suggestions::default()
        } else {
            Suggestions::load(&self.bridge.store, query, recent::hidden(cx))
        };
        cx.notify();
    }

    pub(super) fn suggestion_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.has_overlay()
            || self.connected_label.is_some()
            || self.connecting
            || !self.quick_connect_input.focus_handle(cx).is_focused(w)
            || self.quick_connect_input.read(cx).composing()
        {
            return false;
        }
        match key {
            "escape" if !self.suggestions.rows.is_empty() => {
                self.suggestions = Suggestions::default()
            }
            "up" | "down" => {
                if self.suggestions.rows.is_empty() {
                    self.suggestions = Suggestions::load(
                        &self.bridge.store,
                        self.quick_connect_input.read(cx).value(),
                        recent::hidden(cx),
                    );
                }
                if self.suggestions.rows.is_empty() {
                    return false;
                }
                self.suggestions.step(key == "down");
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn submit_address(&mut self, raw: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.suggestions.selected {
            self.choose_suggestion(index, w, cx);
        } else {
            self.suggestions = Suggestions::default();
            self.connect_from_uri(raw, w, cx);
        }
    }

    fn choose_suggestion(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let rows = std::mem::take(&mut self.suggestions).rows;
        let Some(row) = rows.get(index) else { return };
        if let Some(id) = row.bookmark {
            if let Ok(Some(p)) = self.bridge.store.get_bookmark(id)
                && bookmark_label(&p).as_ref() == Some(&row.label)
            {
                w.focus(&self.focus_handle, cx);
                self.connect_profile(p, cx);
            } else {
                self.set_status(
                    tf!(
                        "书签已更改，请重新选择。",
                        "Bookmark changed. Choose again."
                    ),
                    true,
                    cx,
                );
            }
        } else {
            self.quick_connect_input.update(cx, |input, cx| {
                input.focus_and_select(Some(&row.address), w, cx)
            });
        }
        cx.notify();
    }

    pub(super) fn clear_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.suggestions.has_history && !recent::has_history(cx) {
            return;
        }
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            &tf!("清空所有最近连接？", "Clear recent connections?"),
            Some(&tf!(
                "书签和当前连接不受影响。",
                "Bookmarks and open connections are unchanged."
            )),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new(tf!("清空", "Clear")),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, |s, cx| s.forget_recent(None, cx));
            }
        })
        .detach();
    }

    pub(super) fn forget_recent(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        let result = match id {
            Some(id) => self.bridge.store.forget_history(id),
            None => self.bridge.store.clear_history(),
        };
        match result {
            Ok(_) => {
                recent::refresh(&self.bridge.store, cx);
            }
            Err(e) => self.set_status(e.to_string(), true, cx),
        }
        cx.notify();
    }

    pub(super) fn suggestion_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = tf!(
            "↑↓ 选择   回车使用   Esc 关闭",
            "↑↓ Select   Return Use   Esc Dismiss"
        );
        div().w_full().relative().h(px(0.)).child(
            div()
                .absolute()
                .top(px(7.))
                .w_full()
                .p(px(5.))
                .occlude()
                .rounded(px(10.))
                .shadow_md()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border())
                .text_size(px(12.))
                .children(self.suggestions.rows.iter().enumerate().map(|(i, row)| {
                    let label = if row.bookmark.is_some() {
                        tr("书签").to_owned()
                    } else {
                        tf!("填入", "Fill")
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id(("connection-suggestion", i))
                                .role(gpui::Role::Button)
                                .aria_label(format!("{label} · {}", row.label))
                                .h(px(31.))
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .px(px(8.))
                                .rounded(px(7.))
                                .cursor_pointer()
                                .hover(|d| d.bg(theme::bg_hover()))
                                .when(self.suggestions.selected == Some(i), |d| {
                                    d.bg(theme::bg_selected())
                                })
                                .child(div().text_color(theme::text_secondary()).child(label))
                                .child(div().truncate().child(row.label.clone()))
                                .on_click(
                                    cx.listener(move |s, _, w, cx| s.choose_suggestion(i, w, cx)),
                                ),
                        )
                        .when_some(row.history, |d, id| {
                            let label = tf!("忘记此连接记录", "Forget this connection");
                            d.child(
                                div()
                                    .id(("forget-history", i))
                                    .role(gpui::Role::Button)
                                    .aria_label(label.clone())
                                    .tooltip(crate::terminal::hint(label))
                                    .rounded(px(5.))
                                    .p(px(6.))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::bg_hover()))
                                    .child(
                                        Icon::Close.view(14.).text_color(theme::text_secondary()),
                                    )
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.forget_recent(Some(id), cx)
                                    })),
                            )
                        })
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl(px(8.))
                        .h(px(28.))
                        .text_color(theme::text_secondary())
                        .child(title)
                        .when(self.suggestions.has_history, |d| {
                            d.child(file_link(
                                "clear-history",
                                Icon::Trash,
                                tf!("清空历史…", "Clear History…"),
                                cx.listener(|s, _, w, cx| s.clear_history(w, cx)),
                            ))
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_visits_preserves_bookmarks_and_clear_only_removes_history() {
        let store = core_store::AppStore::open_in_memory().unwrap();
        let saved = SftpProfile::new("saved.example");
        store.upsert_bookmark(&saved).unwrap();
        store
            .record_profile_history(&SftpProfile::new("recent.example"), &RemotePath::root())
            .unwrap();
        assert_eq!(Suggestions::load(&store, "example", false).rows.len(), 2);
        assert!(Suggestions::load(&store, "", true).rows.is_empty());
        let hidden = Suggestions::load(&store, "example", true);
        assert_eq!(hidden.rows.len(), 1);
        assert_eq!(hidden.rows[0].bookmark, Some(saved.id));
        assert!(!store.recent_history(1).unwrap().is_empty());
        store.clear_history().unwrap();
        let cleared = Suggestions::load(&store, "example", false);
        assert_eq!(cleared.rows.len(), 1);
        assert!(!cleared.has_history);
        assert_eq!(cleared.rows[0].bookmark, Some(saved.id));
    }

    #[test]
    fn history_never_fills_access_keys_tokens_or_old_directories() {
        let mut profile = SftpProfile::new_s3("store.example");
        profile.username = Some("private-key".into());
        profile.s3.as_mut().unwrap().session_token = Some("private-token".into());
        profile.nickname = "assets private-token".to_owned();
        let label = bookmark_label(&profile).unwrap();
        assert!(!label.contains("private"));
        let mut h = core_store::HistoryEntry {
            id: 1,
            bookmark_id: None,
            protocol: None,
            host: "example".into(),
            port: 22,
            username: "private-key".into(),
            remote_path: RemotePath::new("/secret/folder"),
            visited_at: chrono::Utc::now(),
        };
        for protocol in [None, Some(ProtocolKind::S3)] {
            h.protocol = protocol;
            let row = Destination::recent(&h).unwrap();
            assert_eq!(row.address, "example");
            assert!(!row.label.contains("private"));
            assert!(!row.label.contains("secret"));
        }
        h.protocol = Some(ProtocolKind::Sftp);
        h.username = "alice".into();
        let first = Destination::recent(&h).unwrap();
        assert_eq!(first.address, "sftp://alice@example:22");
        h.username = "bob".into();
        let second = Destination::recent(&h).unwrap();
        assert_ne!(first.label, second.label);
        h.host = "user:password@host".into();
        assert!(Destination::recent(&h).is_none());
        let mut set = Suggestions {
            rows: vec![first, second],
            ..Default::default()
        };
        set.step(false);
        assert_eq!(set.selected, Some(1));
        set.step(true);
        assert_eq!(set.selected, Some(0));
    }
}
