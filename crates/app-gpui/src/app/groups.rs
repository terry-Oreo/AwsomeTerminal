use super::*;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Filter {
    #[default]
    All,
    Ungrouped,
    Group(i64),
}

impl Filter {
    pub(super) fn id(self) -> Option<i64> {
        match self {
            Self::Group(id) => Some(id),
            _ => None,
        }
    }

    fn matches(self, membership: Option<i64>) -> bool {
        self == Self::All || self.id() == membership
    }
}

enum Edit {
    Name(Option<i64>, Entity<TextInput>),
    Remove(i64),
}

#[derive(Default)]
pub(super) struct Groups {
    pub catalog: core_store::db::BookmarkGroups,
    pub filter: Filter,
    edit: Option<Edit>,
    error: Option<&'static str>,
}

impl Groups {
    pub(super) fn editing(&self) -> bool {
        self.edit.is_some()
    }
}

impl MySftpApp {
    pub(super) fn change_group(&mut self, next: bool, cx: &mut Context<Self>) {
        let choices = [Filter::All, Filter::Ungrouped]
            .into_iter()
            .chain(
                self.groups
                    .catalog
                    .names
                    .iter()
                    .map(|(id, _)| Filter::Group(*id)),
            )
            .collect::<Vec<_>>();
        let index = choices
            .iter()
            .position(|f| f == &self.groups.filter)
            .unwrap_or_default();
        let step = if next { 1 } else { choices.len() - 1 };
        self.groups.filter = choices[(index + step) % choices.len()];
        self.reload_bookmarks();
        cx.notify();
    }

    pub(super) fn request_group_removal(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.groups.filter.id() {
            self.groups.edit = Some(Edit::Remove(id));
            cx.notify();
        }
    }

    pub(super) fn show_group_filters(&self) -> bool {
        !self.groups.catalog.names.is_empty()
            || self.groups.edit.is_some()
            || self.groups.error.is_some()
    }

    pub(super) fn reload_bookmarks(&mut self) {
        self.exchange_notice = None;
        self.selected_bookmark = None;
        self.bookmark_scroll
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.pending_delete = None;
        let state = &mut self.groups;
        let Ok(groups) = self.bridge.store.bookmark_groups() else {
            state.error = Some("无法读取分组");
            return;
        };
        state.catalog = groups;
        if let Filter::Group(id) = state.filter
            && !state.catalog.names.iter().any(|(key, _)| id == *key)
        {
            state.filter = Filter::All;
        }
        self.bookmarks = self
            .bridge
            .list_bookmarks()
            .into_iter()
            .filter(|p| {
                state
                    .filter
                    .matches(state.catalog.members.get(&p.id).copied())
            })
            .collect::<Vec<_>>()
            .into();
    }

    pub(super) fn cancel_group_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.groups.edit = None;
        self.groups.error = None;
        w.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn edit_group(&mut self, id: Option<i64>, w: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .groups
            .catalog
            .names
            .iter()
            .find(|(key, _)| Some(*key) == id)
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| TextInput::new("分组名称", cx).with_value(value));
        cx.focus_view(&input, w);
        self.groups.edit = Some(Edit::Name(id, input));
        self.groups.error = None;
        cx.notify();
    }

    fn commit_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let result = match &self.groups.edit {
            Some(Edit::Name(id, input)) => self
                .bridge
                .store
                .save_group(*id, input.read(cx).value())
                .map(Filter::Group),
            Some(Edit::Remove(id)) => self.bridge.store.delete_group(*id).map(|_| Filter::All),
            None => return,
        };
        match result {
            Ok(filter) => {
                self.groups.filter = filter;
                self.cancel_group_edit(w, cx);
                self.reload_bookmarks();
                cx.emit(BookmarksChanged);
            }
            Err(_) => {
                self.groups.error = Some("分组操作失败，请使用不重复的 1–32 字符名称");
                cx.notify();
            }
        }
    }

    pub(super) fn group_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let state = &self.groups;
        let mut row = div().flex().items_center().gap(px(5.)).min_h(px(32.));
        if let Some(edit) = &state.edit {
            let name = match edit {
                Edit::Name(_, input) => div().child(input.clone()),
                Edit::Remove(_) => div()
                    .text_size(px(12.))
                    .text_color(theme::accent_amber())
                    .child(tr("删除分组？书签将移入「未分组」。")),
            };
            row = row
                .on_key_down(cx.listener(|s, e: &gpui::KeyDownEvent, w, cx| {
                    match e.keystroke.key.as_str() {
                        "enter" => s.commit_group(w, cx),
                        "escape" => s.cancel_group_edit(w, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(name.flex_1().min_w_0())
                .child(tiny_btn(
                    "cancel-group",
                    tr("取消"),
                    cx.listener(|s, _, w, cx| s.cancel_group_edit(w, cx)),
                ))
                .child(tiny_btn(
                    "save-group",
                    tr(if matches!(edit, Edit::Remove(_)) {
                        "删除"
                    } else {
                        "保存"
                    }),
                    cx.listener(|s, _, w, cx| s.commit_group(w, cx)),
                ));
        } else {
            let choices = [
                (Filter::All, tr("所有分组")),
                (Filter::Ungrouped, tr("未分组")),
            ]
            .into_iter()
            .chain(
                state
                    .catalog
                    .names
                    .iter()
                    .map(|(id, name)| (Filter::Group(*id), name.as_str())),
            );
            let pills = div()
                .id("bookmark-group-filters")
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .flex()
                .gap(px(4.))
                .children(choices.enumerate().map(|(i, (filter, label))| {
                    div().flex_none().whitespace_nowrap().child(toggle_pill(
                        ("filter-group", i),
                        label.to_string(),
                        state.filter == filter,
                        cx.listener(move |s, _, _, cx| {
                            s.groups.filter = filter;
                            s.reload_bookmarks();
                            cx.notify();
                        }),
                    ))
                }));
            row = row.child(pills).child(tiny_btn(
                "add-group",
                tr("+ 分组"),
                cx.listener(|s, _, w, cx| s.edit_group(None, w, cx)),
            ));
            if let Some(id) = state.filter.id() {
                row = row
                    .child(tiny_btn(
                        "rename-group",
                        tr("重命名"),
                        cx.listener(move |s, _, w, cx| s.edit_group(Some(id), w, cx)),
                    ))
                    .child(tiny_btn(
                        "remove-group",
                        tr("删除"),
                        cx.listener(|s, _, _, cx| s.request_group_removal(cx)),
                    ));
            }
        }
        div()
            .flex_none()
            .px(px(12.))
            .py(px(3.))
            .child(row)
            .when_some(state.error, |d, error| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::accent_red())
                        .child(tr(error)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_distinguish_all_unassigned_and_selected() {
        for id in [None, Some(2), Some(7)] {
            assert!(Filter::All.matches(id));
            assert_eq!(Filter::Ungrouped.matches(id), id.is_none());
            assert_eq!(Filter::Group(2).matches(id), id == Some(2));
        }
    }
}
