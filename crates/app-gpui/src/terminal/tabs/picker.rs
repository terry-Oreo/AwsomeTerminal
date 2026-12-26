use super::*;

pub(super) struct Choice {
    pub(super) owner: gpui::AnyWindowHandle,
    pub(super) id: TabId,
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) current: bool,
}

pub(in crate::terminal) struct Picker {
    pub(super) input: Entity<crate::text_input::TextInput>,
    previous: Option<FocusHandle>,
    pub(super) choices: Vec<Choice>,
    pub(super) visible: Vec<usize>,
}

impl Picker {
    fn filter(&mut self, query: &str) {
        let query = query.to_lowercase();
        self.visible = self
            .choices
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let title = format!("{} {}", entry.label, entry.detail).to_lowercase();
                query
                    .split_whitespace()
                    .all(|part| title.contains(part))
                    .then_some(index)
            })
            .collect();
    }
}

impl Workspace {
    fn list_choices(&self, local: bool, window: usize, choices: &mut Vec<Choice>) {
        let window_name = if local {
            tf!("本窗口", "Here")
        } else {
            tf!("窗口 {window}", "Window {window}")
        };
        for (i, tab) in self.tabs.iter().enumerate() {
            for (j, pane) in tab.panes.iter().enumerate() {
                let host = pane
                    .active_remote()
                    .map(Remote::endpoint)
                    .unwrap_or_else(|| tr("本地终端").to_owned());
                let dir = pane
                    .active_remote_cwd()
                    .map(|path| format!(" · {}", path.display()))
                    .unwrap_or_default();
                let profile = &self.prefs.profiles[pane.profile_route.current()].name;
                let label = tab
                    .name
                    .as_deref()
                    .filter(|name| **name != host)
                    .map(|name| format!("{host} · {name}"))
                    .unwrap_or(host);
                choices.push(Choice {
                    owner: self.main_window,
                    id: TabId::Terminal(pane.session.id),
                    label: if pane.exited {
                        format!("{} · {label}", tr("已退出"))
                    } else {
                        label
                    },
                    detail: format!("{window_name} · {}.{} · {profile}{dir}", i + 1, j + 1),
                    current: local && !self.show_files && i == self.active && j == tab.active,
                });
            }
        }
    }

    fn file_choices(&self, local: bool, window: usize, choices: &mut Vec<Choice>, cx: &gpui::App) {
        let window_name = if local {
            tf!("本窗口", "Here")
        } else {
            tf!("窗口 {window}", "Window {window}")
        };
        for (i, tab) in self.files.iter().enumerate() {
            let file = tab.file.read(cx);
            let label = tab.name.clone().unwrap_or_else(|| file.tab_title());
            let mut detail = format!("{window_name} · {} {}", tr("文件"), i + 1);
            if let Some((_, protocol, path)) = file.connection_info() {
                detail.push_str(&format!(" · {protocol} · {path}"));
            }
            let label = match file.ssh_identity() {
                Some(r) if label == r.host => r.endpoint(),
                Some(r) => format!("{} · {label}", r.endpoint()),
                _ => label,
            };
            choices.push(Choice {
                owner: self.main_window,
                id: TabId::File(tab.file.entity_id()),
                label,
                detail,
                current: local && self.show_files && i == self.file_index,
            });
        }
    }

    pub(in crate::terminal) fn open_tab_picker(
        &mut self,
        x: Pixels,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut choices = vec![];
        let mut add = |s: &Workspace, local: bool, window: usize| {
            if self.show_files {
                s.file_choices(local, window, &mut choices, cx);
            }
            s.list_choices(local, window, &mut choices);
            if !self.show_files {
                s.file_choices(local, window, &mut choices, cx);
            }
        };
        add(self, true, 1);
        for (i, other) in cx
            .windows()
            .into_iter()
            .filter(|h| *h != self.main_window)
            .filter_map(|h| h.downcast::<Self>())
            .filter_map(|w| w.read(cx).ok())
            .enumerate()
        {
            add(other, false, i + 2);
        }
        let selected = choices.iter().position(|c| c.current).unwrap_or(0);
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            crate::text_input::TextInput::new(
                tf!(
                    "搜索窗口、分屏、账号、路径或配置",
                    "Find a window, pane, account, path or profile"
                ),
                cx,
            )
            .search(128)
            .on_change(move |query, _, cx| {
                let field = cx.entity_id();
                let _ = owner.update(cx, |s, cx| {
                    if let Some(p) = &mut s.picker
                        && p.input.entity_id() == field
                        && let Some(menu) = &mut s.tab_menu
                    {
                        p.filter(query);
                        menu.highlighted = 0;
                        s.tab_picker_scroll.scroll_to_item(0);
                        cx.notify();
                    }
                });
            })
        });
        let previous = w.focused(cx);
        w.focus(&input.focus_handle(cx), cx);
        self.picker = Some(Picker {
            input,
            previous,
            visible: (0..choices.len()).collect(),
            choices,
        });
        self.tab_menu = Some(TabMenu::new(
            None,
            x - px(205.),
            w.viewport_size().width,
            selected,
        ));
        self.tab_picker_scroll.scroll_to_item(selected);
        cx.notify();
    }

    pub(super) fn dismiss_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        if let Some(p) = self.picker.take()
            && p.input.focus_handle(cx).is_focused(w)
        {
            if let Some(previous) = p.previous.filter(|h| h.is_rendered(w)) {
                w.focus(&previous, cx);
            } else {
                self.focus_page(w, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn go_to_choice(&mut self, id: TabId, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_overlay(cx) || self.operations.is_some() {
            return;
        }
        let index = match id {
            TabId::Terminal(id) => {
                let Some((tab, pane)) = self.session_position(id) else {
                    return;
                };
                self.show_files = false;
                self.tabs[tab].active = pane;
                tab
            }
            TabId::File(id) => {
                let Some(index) = self.files.iter().position(|tab| tab.file.entity_id() == id)
                else {
                    return;
                };
                self.show_files = true;
                index
            }
        };
        self.action(Action::Select(index), w, cx);
        w.activate_window();
    }
}
