//! Profile scope and confirmation. A delete is always tied to the previewed
//! profile and a specific replacement, even if focus changes in another window.
use super::*;
use std::collections::HashMap;

pub(super) enum ProfileEdit {
    Confirm {
        index: usize,
        replacement: usize,
    },
    Deleted {
        index: usize,
        replacement: usize,
        profile: Box<Look>,
        defaults: [usize; 2],
        routes: HashMap<uuid::Uuid, ProfileRoute>,
    },
}

impl Settings {
    pub(in crate::terminal) fn cancel_profile_edit(&mut self) {
        self.profile_edit = None;
    }
}

impl Workspace {
    fn all_tabs<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a super::super::Tab> {
        self.tabs.iter().chain(
            cx.windows()
                .into_iter()
                .filter(|h| *h != self.main_window)
                .filter_map(|h| h.downcast::<Self>())
                .filter_map(|h| h.read(cx).ok())
                .flat_map(|s| &s.tabs),
        )
    }

    pub(in crate::terminal) fn change_profiles(
        &mut self,
        undo: bool,
        cx: &mut Context<Self>,
    ) -> Option<ProfileChange> {
        let edit = self.settings.as_mut()?.profile_edit.take()?;
        match edit {
            ProfileEdit::Confirm { index, replacement }
                if !undo && self.prefs.selected == index =>
            {
                let profile = Box::new(self.prefs.profiles.get(index)?.clone());
                let defaults = [
                    self.prefs.local_default_index(),
                    self.prefs.remote_default_index(),
                ];
                let routes = self
                    .all_tabs(cx)
                    .flat_map(|tab| &tab.panes)
                    .map(|pane| (pane.session.id, pane.profile_route))
                    .collect();
                if !self.prefs.replace_profile(index, replacement) {
                    return None;
                }
                self.settings.as_mut()?.profile_edit = Some(ProfileEdit::Deleted {
                    index,
                    replacement,
                    profile,
                    defaults,
                    routes,
                });
                Some(ProfileChange {
                    index,
                    replacement,
                    restore: None,
                })
            }
            ProfileEdit::Deleted {
                index,
                replacement,
                profile,
                defaults,
                routes,
            } if undo => {
                if index > self.prefs.profiles.len() {
                    return None;
                }
                self.prefs.profiles.insert(index, *profile);
                self.prefs.set_default_profile(false, defaults[0]);
                self.prefs.set_default_profile(true, defaults[1]);
                self.prefs.selected = index;
                Some(ProfileChange {
                    index,
                    replacement,
                    restore: Some(routes.into()),
                })
            }
            _ => None,
        }
    }

    pub(super) fn confirm_profile_delete(&mut self, selected: usize, cx: &mut Context<Self>) {
        self.commit_settings_field(cx);
        if let Some(state) = self.settings.as_mut() {
            state.profile_edit = Some(ProfileEdit::Confirm {
                index: selected,
                replacement: usize::from(selected == 0),
            });
            cx.notify();
        }
    }

    pub(super) fn delete_profile_button(
        &self,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        colors::button("prof-del", tf!("删除…", "Delete…"), false).on_click(cx.listener(
            move |s, _, _, cx| {
                s.confirm_profile_delete(selected, cx);
            },
        ))
    }

    pub(super) fn profile_scope(&self, cx: &mut Context<Self>) -> gpui::Div {
        let prefs = &self.prefs;
        let index = prefs.selected;
        let count = self
            .all_tabs(cx)
            .filter(|tab| {
                tab.panes
                    .iter()
                    .any(|pane| pane.profile_route.current() == index)
            })
            .count();
        let mut scope = vec![tf!("{count} 个标签", "Tabs · {count}")];
        if index == prefs.local_default_index() {
            scope.push(tf!("新本地标签和文件区", "New local tabs and Files"));
        }
        if index == prefs.remote_default_index() {
            scope.push(tf!("新 SSH 连接", "New SSH connections"));
        }
        let route = self.current().map(|p| p.profile_route);
        let pinned = route.is_some_and(|route| route.pinned);
        if !pinned
            && route.is_some_and(|route| route.matched == Some(index))
            && let Some(pane) = self.current()
        {
            let host = pane.active_remote().map(|remote| remote.host.as_str());
            let cwd = if host.is_some() {
                pane.active_remote_cwd()
            } else {
                pane.shell.cwd.as_ref()
            };
            if let Some((matched, pattern)) = prefs.matched_rule(host, cwd.map(|p| p.as_path()))
                && matched == index
            {
                scope.insert(0, tf!("匹配 {pattern}", "Rule {pattern}"));
            }
        }
        let scope = scope.join(" · ");
        let mut body = div().flex().flex_col().gap(px(6.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(caption(scope.clone()).flex_1().min_w_0())
                .when(route.is_some(), |d| {
                    d.child(self.settings_button(
                        "pin-profile",
                        if pinned {
                            tf!("已固定 · 取消固定", "Pinned · Unpin")
                        } else {
                            tf!("固定此配置", "Pin Profile")
                        },
                        pinned,
                        Action::PinProfile,
                        cx,
                    ))
                })
                .child(self.settings_button(
                    "prof-add",
                    if route.is_some() {
                        tf!("仅此标签使用副本", "Copy for This Tab")
                    } else {
                        tf!("复制配置", "Duplicate Profile")
                    },
                    false,
                    Action::NewProfile,
                    cx,
                )),
        );
        match self.settings.as_ref().and_then(|s| s.profile_edit.as_ref()) {
            Some(ProfileEdit::Confirm {
                index: source,
                replacement,
            }) if *source == index => {
                let mut choices = div().flex().items_center().gap(px(5.)).flex_wrap();
                let target = *replacement;
                for (i, profile) in prefs.profiles.iter().enumerate() {
                    if i == index {
                        continue;
                    }
                    let label = prefs.profile_title(i);
                    choices = choices.child(
                        segment(("replace-profile", i), label, i == target)
                            .max_w(px(170.))
                            .truncate()
                            .tooltip(super::super::hint(format!(
                                "#{:06X}",
                                profile.colors().base
                            )))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(st) = &mut s.settings {
                                    st.profile_edit = Some(ProfileEdit::Confirm {
                                        index,
                                        replacement: i,
                                    });
                                    cx.notify();
                                }
                            })),
                    );
                }
                let from = prefs.profile_title(index);
                let to = prefs.profile_title(target);
                body = body
                    .child(caption(tf!(
                        "删除“{from}”后，改用“{to}”。请选择接替配置。",
                        "Replace “{from}” with “{to}” when deleting. Choose a replacement."
                    )))
                    .child(choices)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                caption(tf!("影响范围 · {scope}", "Applies to · {scope}"))
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(
                                colors::button("cancel-delete-profile", tr("取消"), false)
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(st) = &mut s.settings {
                                            st.cancel_profile_edit();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                self.settings_button(
                                    "confirm-delete-profile",
                                    tf!("确认删除", "Confirm Delete"),
                                    false,
                                    Action::DeleteProfile,
                                    cx,
                                )
                                .text_color(theme::accent_red()),
                            ),
                    );
            }
            Some(ProfileEdit::Deleted { profile, .. }) => {
                let name = profile_label(&profile.name);
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            caption(tf!("已删除“{name}”", "Deleted “{name}”"))
                                .flex_1()
                                .truncate(),
                        )
                        .child(self.settings_button(
                            "undo-delete",
                            tf!("撤销删除", "Undo Delete"),
                            false,
                            Action::UndoDeleteProfile,
                            cx,
                        )),
                );
            }
            _ => {}
        }
        body
    }
}

impl super::super::Preferences {
    pub(super) fn profile_title(&self, index: usize) -> String {
        let name = &self.profiles[index].name;
        let ordinal = self.profiles[..=index]
            .iter()
            .filter(|other| &other.name == name)
            .count();
        let label = profile_label(name);
        if ordinal > 1 {
            format!("{label} ({ordinal})")
        } else {
            label.to_owned()
        }
    }
}
