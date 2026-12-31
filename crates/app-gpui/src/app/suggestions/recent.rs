//! The start page is a view of successful visits in the local store. Keep
//! accounts, credentials and remote paths out of its shared display state.
use super::*;
use core_store::{AppStore, HistoryEntry};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Recent {
    visit: i64,
    saved: Option<Uuid>,
    name: Option<String>,
    host: String,
    protocol: ProtocolKind,
}

impl Recent {
    fn from_visit(h: &HistoryEntry, bookmark: Option<&SftpProfile>) -> Option<Self> {
        let protocol = h.protocol?;
        if !safe_host(&h.host) || h.port == 0 {
            return None;
        }
        let saved = bookmark.filter(|p| saved_visit(h, p));
        // A bare S3 endpoint is not a bucket URI. Never infer a destination
        // from a legacy row or from a bookmark whose target has changed.
        if saved.is_none() && (protocol == ProtocolKind::S3 || Destination::recent(h).is_none()) {
            return None;
        }
        Some(Self {
            visit: h.id,
            saved: saved.map(|p| p.id),
            name: saved.and_then(safe_nickname).map(str::to_owned),
            host: endpoint(&h.host, h.port),
            protocol,
        })
    }
}

struct Recents {
    hidden: bool,
    has_history: bool,
    rows: Vec<Recent>,
}

impl gpui::Global for Recents {}

fn visibility_path() -> PathBuf {
    core_store::default_db_path().with_file_name("hide-recent-connections")
}

fn set_hidden(path: &std::path::Path, hidden: bool) -> std::io::Result<()> {
    use std::io::ErrorKind;
    if hidden {
        match std::fs::File::create_new(path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            result => result.map(drop),
        }
    } else {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

impl Recents {
    fn load(store: &AppStore, hidden: bool) -> Self {
        let history = store
            .recent_history(if hidden { 1 } else { 80 })
            .unwrap_or_default();
        let mut rows = Vec::new();
        if !hidden && !history.is_empty() {
            let bookmarks = store.list_bookmarks().unwrap_or_default();
            for h in &history {
                let saved = bookmarks.iter().find(|p| Some(p.id) == h.bookmark_id);
                if let Some(row) = Recent::from_visit(h, saved)
                    && !rows.iter().any(|r: &Recent| {
                        (row.saved, &row.host, row.protocol) == (r.saved, &r.host, r.protocol)
                    })
                {
                    rows.push(row);
                    if rows.len() == 3 {
                        break;
                    }
                }
            }
        }
        Self {
            hidden,
            has_history: !history.is_empty(),
            rows,
        }
    }
}

pub(in crate::app) fn refresh(store: &AppStore, cx: &mut App) {
    cx.set_global(Recents::load(store, visibility_path().exists()));
}

pub(in crate::app) fn init(store: &AppStore, cx: &mut Context<MySftpApp>) {
    if cx.try_global::<Recents>().is_none() {
        refresh(store, cx);
    }
    cx.subscribe_self(|s, _: &BookmarksChanged, cx| refresh(&s.bridge.store, cx))
        .detach();
    cx.observe_global::<Recents>(|s, cx| {
        // Cleared visits must disappear from other windows' open suggestions too.
        if s.connected_label.is_none() {
            s.suggestions = Suggestions::default();
            cx.notify();
        }
    })
    .detach();
}

pub(super) fn has_history(cx: &App) -> bool {
    cx.global::<Recents>().has_history
}

pub(super) fn hidden(cx: &App) -> bool {
    cx.global::<Recents>().hidden
}

impl MySftpApp {
    fn choose_recent(&mut self, row: &Recent, w: &mut Window, cx: &mut Context<Self>) {
        if self.connecting || self.connected_label.is_some() || self.has_overlay() {
            return;
        }
        let store = &self.bridge.store;
        // Recheck the visit and bookmark at activation, including after a
        // change by another window. Only a saved bookmark can connect in one click.
        let visit = store
            .recent_history(80)
            .unwrap_or_default()
            .into_iter()
            .find(|v| v.id == row.visit);
        let bookmark = row
            .saved
            .and_then(|id| store.get_bookmark(id).ok().flatten());
        if let Some(h) = visit
            && Recent::from_visit(&h, bookmark.as_ref()).as_ref() == Some(row)
        {
            self.suggestions = Suggestions::default();
            if let Some(p) = bookmark {
                w.focus(&self.focus_handle, cx);
                self.connect_profile(p, cx);
            } else if let Some(target) = Destination::recent(&h) {
                self.quick_connect_input.update(cx, |input, cx| {
                    input.focus_and_select(Some(&target.address), w, cx)
                });
            }
        } else {
            refresh(store, cx);
            self.set_status(
                tf!(
                    "连接记录已更改，请重新选择。",
                    "Connection changed. Choose again."
                ),
                true,
                cx,
            );
        }
    }

    pub(in crate::app) fn recent_connections(&self, cx: &Context<Self>) -> gpui::Div {
        let state = cx.global::<Recents>();
        if !state.has_history {
            return div();
        }
        let hidden = state.hidden;
        let heading = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(file_link(
                "toggle-recents",
                if hidden {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                },
                if hidden {
                    tf!("显示最近连接", "Show Recent Connections")
                } else {
                    tf!("最近连接", "Recent Connections")
                },
                cx.listener(move |s, _, _, cx| {
                    if let Err(e) = set_hidden(&visibility_path(), !hidden) {
                        s.set_status(e.to_string(), true, cx);
                    } else {
                        refresh(&s.bridge.store, cx);
                    }
                }),
            ))
            .child(file_link(
                "clear-start-history",
                Icon::Trash,
                tf!("清空…", "Clear…"),
                cx.listener(|s, _, w, cx| s.clear_history(w, cx)),
            ));
        div()
            .w_full()
            .mt(px(22.))
            .child(heading)
            .children(state.rows.iter().enumerate().map(|(i, row)| {
                let protocol = row.protocol.scheme().to_ascii_uppercase();
                let icon = if row.protocol == ProtocolKind::S3 {
                    Icon::Cloud
                } else {
                    Icon::Server
                };
                let title = row.name.as_ref().unwrap_or(&row.host).clone();
                let action = if row.saved.is_some() {
                    tr("连接").to_owned()
                } else {
                    tf!("填入地址", "Fill Address")
                };
                let detail = format!("{action} · {protocol} · {}", row.host);
                let target = row.clone();
                div()
                    .id(("start-recent", i))
                    .role(gpui::Role::Button)
                    .aria_label(detail.clone())
                    .tooltip(crate::terminal::hint(detail))
                    .w_full()
                    .h(px(48.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(13.))
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(px(13.))
                    .text_color(theme::text_secondary())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()))
                    .child(icon.view(15.).flex_none())
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(title),
                    )
                    .when(row.name.is_some(), |d| {
                        d.child(
                            div()
                                .w(gpui::relative(0.48))
                                .min_w_0()
                                .truncate()
                                .child(row.host.clone()),
                        )
                    })
                    .child(div().flex_none().text_size(px(12.)).child(protocol))
                    .child(
                        if row.saved.is_some() {
                            Icon::Connect
                        } else {
                            Icon::Edit
                        }
                        .view(14.)
                        .flex_none(),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_recent(&target, w, cx)))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recents_deduplicate_bound_and_filter_the_local_history() {
        let store = AppStore::open_in_memory().unwrap();
        for host in [
            "old.example",
            "a.example",
            "b.example",
            "a.example",
            "c.example",
        ] {
            let mut p = SftpProfile::new(host);
            p.username = Some("private-user".into());
            store
                .record_profile_history(&p, &RemotePath::new("/secret"))
                .unwrap();
        }
        let recent = Recents::load(&store, false);
        assert_eq!(
            recent
                .rows
                .iter()
                .map(|r| r.host.as_str())
                .collect::<Vec<_>>(),
            ["c.example:22", "a.example:22", "b.example:22"]
        );
        assert!(recent.rows.iter().all(|r| r.saved.is_none()));
        assert!(!format!("{:?}", recent.rows).contains("private-user"));
        assert!(Recents::load(&store, true).rows.is_empty());
        store.clear_history().unwrap();
        assert!(!Recents::load(&store, false).has_history);
    }

    #[test]
    fn only_current_saved_s3_profiles_are_actionable() {
        let store = AppStore::open_in_memory().unwrap();
        let mut p = SftpProfile::new_s3("assets.example");
        p.username = Some("private-key".into());
        p.nickname = "private-key assets".into();
        store
            .record_profile_history(&p, &RemotePath::root())
            .unwrap();
        assert!(Recents::load(&store, false).rows.is_empty());
        store.upsert_bookmark(&p).unwrap();
        let recent = Recents::load(&store, false);
        assert_eq!(recent.rows[0].saved, Some(p.id));
        assert_eq!(recent.rows[0].name, None);
        p.host = "changed.example".into();
        store.upsert_bookmark(&p).unwrap();
        assert!(Recents::load(&store, false).rows.is_empty());
    }

    #[test]
    fn hidden_flag_survives_reopen_and_contains_no_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hidden");
        set_hidden(&path, true).unwrap();
        assert!(path.exists() && std::fs::read(&path).unwrap().is_empty());
        set_hidden(&path, false).unwrap();
        assert!(!path.exists());
    }
}
