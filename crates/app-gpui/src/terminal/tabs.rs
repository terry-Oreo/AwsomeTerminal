use super::*;

pub(super) struct FileTab {
    pub file: Entity<MySftpApp>,
    pub name: Option<String>,
    pub _subscriptions: [gpui::Subscription; 3],
}

pub(super) enum MovedTab {
    Terminal(Tab),
    File(FileTab),
}

#[derive(Clone, Copy, PartialEq)]
enum TabId {
    Terminal(uuid::Uuid),
    File(gpui::EntityId),
}

struct Drag {
    owner: gpui::WindowId,
    tab: TabId,
    title: String,
}

struct Label(gpui::SharedString);

impl Render for Label {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(px(6.))
            .shadow_md()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg_elevated())
            .text_size(px(12.))
            .text_color(theme::text_primary())
            .child(self.0.clone())
    }
}

pub(crate) fn hint(
    text: impl Into<gpui::SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Label(text.clone())).into()
}

#[derive(Default)]
pub(super) struct Rename {
    value: String,
    caret: usize,
    selected: bool,
    pub bounds: Bounds<Pixels>,
    layout: Option<(gpui::ShapedLine, Pixels)>,
}

impl Rename {
    fn insert(&mut self, text: &str) {
        if self.selected {
            self.value.clear();
            self.caret = 0;
            self.selected = false;
        }
        let remaining = 80usize.saturating_sub(self.value.chars().count());
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(remaining)
            .collect();
        self.value.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    fn key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Workspace>) -> bool {
        let prev = self.value[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.value[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8());
        match (key.modifiers.platform, key.key.as_str()) {
            (true, "a") => {
                self.selected = true;
                return true;
            }
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&text);
                }
            }
            (true, "c" | "x") if self.selected => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.value.clone()));
                if key.key == "c" {
                    return true;
                }
                self.insert("");
            }
            (_, "backspace" | "delete") if self.selected => self.insert(""),
            (_, "backspace") => {
                self.value.drain(prev..self.caret);
                self.caret = prev;
            }
            (_, "delete") => {
                self.value.drain(self.caret..next);
            }
            (true, "left") | (_, "home") => self.caret = 0,
            (true, "right") | (_, "end") => self.caret = self.value.len(),
            (_, "left") => self.caret = if self.selected { 0 } else { prev },
            (_, "right") => {
                self.caret = if self.selected {
                    self.value.len()
                } else {
                    next
                }
            }
            _ => return false,
        }
        self.selected = false;
        true
    }
}

fn reorder<T>(list: &mut [T], selected: &mut usize, from: usize, to: usize) {
    if from >= list.len() || to >= list.len() || from == to {
        return;
    }
    if from < to {
        list[from..=to].rotate_left(1);
    } else {
        list[to..=from].rotate_right(1);
    }
    if *selected == from {
        *selected = to;
    } else if (from.min(to)..=from.max(to)).contains(selected) {
        if from < to {
            *selected -= 1;
        } else {
            *selected += 1;
        }
    }
}

fn take<T>(list: &mut Vec<T>, selected: &mut usize, index: usize) -> Option<T> {
    if index >= list.len() {
        return None;
    }
    let item = list.remove(index);
    if *selected > index || *selected == list.len() {
        *selected = selected.saturating_sub(1);
    }
    Some(item)
}

fn adjacent_tab(next: bool, selected: usize, count: usize) -> Option<usize> {
    if selected >= count {
        return None;
    }
    Some((selected + if next { 1 } else { count - 1 }) % count)
}

impl Workspace {
    fn visible_tab_selection(&self) -> (usize, usize) {
        if self.show_files {
            (self.file_index, self.files.len())
        } else {
            (self.active, self.tabs.len())
        }
    }

    pub(super) fn cycle_tab(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (selected, count) = self.visible_tab_selection();
        if let Some(next) = adjacent_tab(forward, selected, count)
            && next != selected
        {
            self.action(Action::Select(next), w, cx);
        }
    }

    fn tab_id(&self, i: usize) -> Option<TabId> {
        if self.show_files {
            Some(TabId::File(self.files.get(i)?.file.entity_id()))
        } else {
            Some(TabId::Terminal(self.tabs.get(i)?.panes.first()?.session.id))
        }
    }

    fn tab_title(&self, i: usize, cx: &gpui::App) -> String {
        if self.show_files {
            let tab = &self.files[i];
            tab.name
                .clone()
                .unwrap_or_else(|| tab.file.read(cx).tab_title())
        } else {
            let tab = &self.tabs[i];
            let pane = &tab.panes[tab.active];
            tab.name.clone().unwrap_or_else(|| {
                if pane.exited {
                    tr("已退出").into()
                } else {
                    pane.title.clone()
                }
            })
        }
    }

    fn begin_rename(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab_id(i).is_none() {
            return;
        }
        self.action(Action::Select(i), w, cx);
        let value = self.tab_title(i, cx);
        self.rename = Some(Rename {
            caret: value.len(),
            value,
            selected: true,
            ..Default::default()
        });
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.rename.take() else {
            return;
        };
        self.marked.clear();
        if save {
            let value = edit.value.trim();
            let name = (!value.is_empty()).then(|| value.to_owned());
            if self.show_files {
                self.files[self.file_index].name = name;
            } else {
                self.tabs[self.active].name = name;
                self.checkpoint(w);
            }
        }
        self.focus_page(w, cx);
    }

    pub(super) fn tab_key(
        &mut self,
        ks: &gpui::Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tab_menu.take().is_some() {
            cx.notify();
            return ks.key == "escape";
        }
        let Some(edit) = &mut self.rename else {
            return false;
        };
        if !self.marked.is_empty() {
            return false;
        }
        match ks.key.as_str() {
            "escape" => self.finish_rename(false, w, cx),
            "enter" => self.finish_rename(true, w, cx),
            _ if edit.key(ks, cx) => cx.notify(),
            _ => return false,
        }
        true
    }

    pub(super) fn rename_input(&mut self, text: &str) {
        if let Some(edit) = &mut self.rename {
            edit.insert(text);
        }
    }

    fn remove_tab(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
        moving: bool,
    ) -> Option<MovedTab> {
        let tab = if self.show_files {
            MovedTab::File(take(&mut self.files, &mut self.file_index, i)?)
        } else {
            MovedTab::Terminal(take(&mut self.tabs, &mut self.active, i)?)
        };
        self.tab_menu = None;
        self.maximized = false;
        self.hovered_link = None;
        self.show_files = !self.files.is_empty() && (self.show_files || self.tabs.is_empty());
        if self.tabs.is_empty() && self.files.is_empty() {
            self.checkpoint(w);
            if moving || matches!(tab, MovedTab::File(_)) {
                self.action(Action::Tab, w, cx);
            } else {
                w.remove_window();
            }
        } else {
            let selected = if self.show_files {
                self.file_index
            } else {
                self.active
            };
            self.action(Action::Select(selected), w, cx);
        }
        Some(tab)
    }

    fn close_tab(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(MovedTab::Terminal(tab)) = self.remove_tab(i, w, cx, false) {
            for pane in tab.panes {
                pane.session.close();
            }
        }
    }

    pub(super) fn accept_tab(&mut self, moved: MovedTab, w: &mut Window, cx: &mut Context<Self>) {
        match moved {
            MovedTab::Terminal(mut tab) => {
                for pane in &mut tab.panes {
                    *pane.event_owner.borrow_mut() = Some(cx.weak_entity());
                    self.next_id = self.next_id.max(pane.id + 1);
                    // Grants belong to the source window's MCP server.
                    pane.mcp = None;
                    pane.mouse_down = None;
                }
                self.prefs.selected = tab.profile;
                self.tabs.push(tab);
            }
            MovedTab::File(tab) => {
                tab.file
                    .update(cx, |file, _| file.window = w.window_handle());
                self.attach_file(tab.file, tab.name, w, cx);
                self.show_files = true;
            }
        }
    }

    fn move_tab(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        let Some(id) = self.tab_id(i) else { return };
        let source = self.main_window.downcast::<Self>().unwrap();
        let mut bounds = w.window_bounds().get_bounds();
        bounds.origin += gpui::point(px(24.), px(24.));
        let options = crate::workspace_options(&self.prefs, bounds);
        let bridge = self.bridge.clone();
        let prefs = self.prefs.clone();
        // Only take ownership once macOS has created the destination.
        let task = cx.open_window(options, move |window, cx| {
            let moved = source
                .update(cx, |s, w, cx| {
                    if s.tab_id(i) != Some(id) {
                        return None;
                    }
                    s.remove_tab(i, w, cx, true)
                })
                .ok()
                .flatten();
            cx.new(|cx| Self::with_tab(bridge, prefs, Startup::Move(moved), window, cx))
        });
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.error = Some(tf!("无法打开独立窗口 · {e}", "Could not open window · {e}"));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn rename_view(&self, edit: &Rename, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.entity();
        let composing = !self.marked.is_empty();
        let mut text = edit.value.clone();
        let mut caret = edit.caret;
        if composing {
            if edit.selected {
                text.clear();
                caret = 0;
            }
            text.insert_str(caret, &self.marked);
            caret += self.marked.len();
        }
        let line = crate::text_input::InputLine {
            text,
            caret,
            selected: edit.selected && !composing,
            focused: true,
            placeholder: false,
            font_size: px(13.),
        };
        div()
            .id("rename-tab")
            .flex_none()
            .flex()
            .items_center()
            .relative()
            .w(px(196.))
            .h(px(27.))
            .rounded(px(6.))
            .px(px(7.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(theme::accent_cyan())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, ev: &gpui::MouseDownEvent, _, cx| {
                            if let Some(edit) = &mut s.rename
                                && let Some((line, origin)) = &edit.layout
                                && s.marked.is_empty()
                            {
                                edit.caret = edit.value.floor_char_boundary(
                                    line.closest_index_for_x(ev.position.x - *origin),
                                );
                                edit.selected = ev.click_count > 1;
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, w, cx| {
                                let layout = line.paint(bounds, w, cx);
                                owner.update(cx, |s, cx| {
                                    if let Some(edit) = &mut s.rename {
                                        edit.bounds = bounds;
                                        edit.layout = Some(layout);
                                        w.handle_input(
                                            &s.focus,
                                            ElementInputHandler::new(bounds, cx.entity()),
                                            cx,
                                        );
                                    }
                                });
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(
                Icon::Check
                    .view(15.)
                    .text_color(theme::accent_cyan())
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| s.finish_rename(true, w, cx)),
                    ),
            )
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.finish_rename(true, w, cx)))
    }

    pub(super) fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut strip = div()
            .id("sessions")
            .track_scroll(&self.tab_scroll)
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(2.))
            .overflow_x_scroll();
        let (selected, count) = self.visible_tab_selection();
        for i in 0..count {
            let active = selected == i;
            if active && let Some(edit) = &self.rename {
                strip = strip.child(self.rename_view(edit, cx));
                continue;
            }
            let title = self.tab_title(i, cx);
            let id = self.tab_id(i).unwrap();
            let drag = Drag {
                owner: self.main_window.window_id(),
                tab: id,
                title: title.clone(),
            };
            let color = if active {
                theme::accent_cyan()
            } else {
                theme::text_muted()
            };
            let icon = if self.show_files {
                Some(Icon::Folder)
            } else {
                let tab = &self.tabs[i];
                let pane = &tab.panes[tab.active];
                if pane.exited {
                    None
                } else if pane.active_remote().is_some() {
                    Some(Icon::Server)
                } else {
                    Some(Icon::Terminal)
                }
            };
            let mut tab = div()
                .id(("tab", i))
                .group("workspace-tab")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(7.))
                .pl(px(10.))
                .pr(px(5.))
                .h(px(28.))
                .rounded(px(7.))
                .cursor_pointer()
                .border_1()
                .border_color(gpui::transparent_black())
                .when(active, |d| d.bg(theme::bg_active()))
                .when(!active, |d| d.hover(|d| d.bg(theme::bg_hover())))
                .when_some(icon, |d, icon| d.child(icon.view(15.).text_color(color)))
                .when(icon.is_none(), |d| d.child(theme::dot(false)))
                .when(count > 1, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_muted())
                            .child((i + 1).to_string()),
                    )
                })
                .tooltip(hint(format!(
                    "{}\n{}",
                    title,
                    tr("双击改名，右键查看更多操作")
                )))
                .child(
                    div()
                        .max_w(px(150.))
                        .truncate()
                        .when(active, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(if active {
                            theme::text_primary()
                        } else {
                            theme::text_secondary()
                        })
                        .child(title),
                )
                .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                    if e.click_count() == 2 {
                        s.begin_rename(i, w, cx);
                    } else {
                        s.action(Action::Select(i), w, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                        s.tab_menu =
                            Some((i, e.position.x.min(w.viewport_size().width - px(190.))));
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |s, _, w, cx| s.close_tab(i, w, cx)),
                )
                .on_drag(drag, |data, _, _, cx| {
                    cx.new(|_| Label(data.title.clone().into()))
                })
                .drag_over::<Drag>(|d, _, _, _| {
                    d.bg(theme::bg_selected())
                        .border_color(theme::accent_cyan())
                })
                .on_drop(cx.listener(move |s, drag: &Drag, w, cx| {
                    if drag.owner != s.main_window.window_id() {
                        return;
                    }
                    let Some(from) = (0..count).find(|&j| s.tab_id(j) == Some(drag.tab)) else {
                        return;
                    };
                    if s.show_files {
                        reorder(&mut s.files, &mut s.file_index, from, i);
                    } else {
                        reorder(&mut s.tabs, &mut s.active, from, i);
                    }
                    s.global_search = None;
                    s.tool = None;
                    s.hits.clear();
                    s.checkpoint(w);
                    cx.notify();
                }));
            if !self.show_files {
                let mut grants = self.tabs[i].panes.iter().filter_map(|p| p.mcp.as_ref());
                let writable = grants.clone().any(|g| g.access == mcp::Access::ReadWrite);
                if grants.next().is_some() {
                    tab = tab.child(
                        div()
                            .text_size(px(11.))
                            .text_color(if writable {
                                theme::accent_amber()
                            } else {
                                theme::accent_cyan()
                            })
                            .child(if writable { "MCP RW" } else { "MCP R" }),
                    );
                }
            }
            strip = strip.child(
                tab.child(
                    div()
                        .id(("close-tab", i))
                        .group("close-tab")
                        .size(px(19.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .when(!active, |d| {
                            d.opacity(0.)
                                .group_hover("workspace-tab", |d| d.opacity(1.))
                        })
                        .hover(|d| d.bg(theme::tint(theme::text_primary(), 0.1)))
                        .tooltip(hint(tr("关闭标签")))
                        .child(
                            Icon::Close
                                .view(13.)
                                .text_color(theme::text_muted())
                                .group_hover("close-tab", |i| i.text_color(theme::text_primary())),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.close_tab(i, w, cx);
                            }),
                        ),
                ),
            );
        }
        strip
    }

    pub(super) fn tab_menu_view(
        &self,
        i: usize,
        x: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut menu = div()
            .id("tab-menu")
            .absolute()
            .left(x)
            .top(px(34.))
            .w(px(178.))
            .occlude()
            .rounded(px(9.))
            .shadow_lg()
            .p(px(5.))
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border())
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.tab_menu = None;
                cx.notify();
            }));
        for (icon, label, action) in [
            (
                Icon::Edit,
                tr("重命名标签"),
                Self::begin_rename as fn(&mut Self, usize, &mut Window, &mut Context<Self>),
            ),
            (Icon::PopOut, tr("移到独立窗口"), Self::move_tab),
            (Icon::Close, tr("关闭标签"), Self::close_tab),
        ] {
            menu = menu.child(
                div()
                    .id(label)
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .h(px(30.))
                    .px(px(9.))
                    .text_size(px(13.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(icon.view(15.))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            action(s, i, w, cx);
                        }),
                    ),
            );
        }
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_shortcuts_cycle_tabs_without_stealing_pane_keys() {
        let target = |key: &'static str, index, count| {
            let Action::CycleTab(next) =
                Shortcuts::default().action(&gpui::Keystroke::parse(key).unwrap(), true)?
            else {
                return None;
            };
            adjacent_tab(next, index, count)
        };
        for key in ["cmd-shift-[", "cmd-{"] {
            assert_eq!(target(key, 2, 4), Some(1));
            assert_eq!(target(key, 0, 12), Some(11));
        }
        for key in ["cmd-shift-]", "cmd-}"] {
            assert_eq!(target(key, 2, 4), Some(3));
            assert_eq!(target(key, 11, 12), Some(0));
            assert_eq!(target(key, 0, 1), Some(0));
            assert_eq!(target(key, 0, 0), None);
        }
        for key in ["cmd-[", "cmd-]", "shift-[", "}", "cmd-alt-{", "cmd-ctrl-}"] {
            assert_eq!(target(key, 1, 3), None);
        }
    }

    #[test]
    fn drag_preserves_identity_of_active_tab_in_both_directions() {
        for from in 0..5 {
            for to in 0..5 {
                for active in 0..5 {
                    let mut tabs = [0, 1, 2, 3, 4];
                    let mut selected = active;
                    reorder(&mut tabs, &mut selected, from, to);
                    assert_eq!(tabs[selected], active);
                    assert_eq!(tabs[to], from);
                    assert!(tabs.into_iter().filter(|&i| i != from).is_sorted());
                }
            }
        }
    }

    #[test]
    fn closing_a_background_tab_keeps_focus_and_closing_the_last_selects_its_neighbor() {
        let mut tabs = vec!["one", "two", "three", "four"];
        let mut selected = 2;
        assert_eq!(take(&mut tabs, &mut selected, 0), Some("one"));
        assert_eq!(tabs[selected], "three");
        assert_eq!(take(&mut tabs, &mut selected, 1), Some("three"));
        assert_eq!(tabs[selected], "four");
        assert_eq!(take(&mut tabs, &mut selected, 1), Some("four"));
        assert_eq!(tabs[selected], "two");
        assert_eq!(take(&mut tabs, &mut selected, 0), Some("two"));
        assert_eq!(take(&mut tabs, &mut selected, 0), None);
        assert_eq!(selected, 0);
    }

    #[test]
    fn rename_accepts_unicode_and_keeps_paste_on_one_line() {
        let mut edit = Rename {
            value: "zsh".into(),
            selected: true,
            ..Default::default()
        };
        edit.insert("黄河\n🚀\r\t");
        edit.caret = "黄河".len();
        edit.insert(" · 监测");
        assert_eq!(edit.value, "黄河 · 监测🚀");
        edit.insert(&"雨".repeat(100));
        assert_eq!(edit.value.chars().count(), 80);
        assert!(edit.value.is_char_boundary(edit.caret));
    }
}
