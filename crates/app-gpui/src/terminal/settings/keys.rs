mod mappings;

use super::*;
use crate::terminal::{
    Shortcuts, hint, hotkey,
    shortcuts::{COMMANDS, Chord},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Global,
    Command(usize),
    Mapping,
}

impl Target {
    fn index(self) -> Option<usize> {
        match self {
            Self::Global | Self::Mapping => None,
            Self::Command(i) => Some(i),
        }
    }
}

#[derive(Default)]
pub(super) struct Editor {
    pub recording: Option<Target>,
    global_capture: Option<gpui::Task<()>>,
    pub warning: Option<String>,
    pub query: String,
    pub searching: bool,
    pub(super) changed_only: bool,
    pub mapping_page: bool,
    pub draft: Option<mappings::Draft>,
}

impl Editor {
    pub(super) fn cancel(&mut self) {
        self.recording = None;
        self.global_capture = None;
        self.warning = None;
        self.searching = false;
    }

    pub fn hint(&self) -> String {
        match self.recording {
            Some(Target::Global) => tf!(
                "按 ⌘ 和 ⌃ 或 ⌥ 加一个键，Esc 取消",
                "Use ⌘ with ⌃ or ⌥ and a key. Esc cancels."
            ),
            Some(_) if cfg!(windows) => tf!(
                "请按 Ctrl+Shift 和按键，Delete 清除，Esc 取消",
                "Press Ctrl+Shift and a key. Delete clears, Esc cancels."
            ),
            Some(_) => tf!(
                "按下含 ⌘ 的组合键，⌫ 清除，Esc 取消",
                "Press a shortcut with ⌘. Delete clears, Esc cancels."
            ),
            None if self.mapping_page => tf!(
                "映射仅在终端输入时生效。内容以明文保存，请勿存放密码。",
                "Mappings apply to terminal input only. Saved as plain text. Avoid secrets."
            ),
            None => tf!(
                "点击右侧快捷键即可更改，设置自动保存。",
                "Click a shortcut to edit. Changes save automatically."
            ),
        }
    }

    fn matches(&self, name: &str, group: &str, key: Option<&Chord>, changed: bool) -> bool {
        if self.changed_only && !changed {
            return false;
        }
        let q = self.query.trim().to_lowercase();
        q.is_empty()
            || [name, group].iter().any(|s| {
                s.to_lowercase().contains(&q)
                    || crate::i18n::english_label(s).to_lowercase().contains(&q)
            })
            || key.is_some_and(|k| k.label().to_lowercase().contains(&q) || k.matches_query(&q))
    }
}

impl Workspace {
    fn set_key(&mut self, target: Target, key: Option<Chord>, cx: &mut Context<Self>) {
        let Some(state) = self.settings.as_mut() else {
            return;
        };
        let editor = &mut state.keys;
        self.error = None;
        if target == Target::Mapping {
            if let Some(draft) = &mut editor.draft {
                match draft.record(key, &self.prefs.shortcuts) {
                    Ok(()) => editor.cancel(),
                    Err(message) => editor.warning = Some(message),
                }
            }
            cx.notify();
            return;
        }
        if let Some(chord) = &key
            && let Some(message) = self.prefs.shortcuts.conflict(
                target.index(),
                chord,
                self.prefs.shortcuts.global_hotkey,
            )
        {
            editor.warning = Some(message);
            cx.notify();
            return;
        }
        match target {
            Target::Global => {
                let choice = match &key {
                    None => 0,
                    Some(chord) => {
                        let Some(choice) = chord.global() else {
                            editor.warning = Some(tf!(
                                "全局键需含 ⌘ 和 ⌃ 或 ⌥，不支持功能键",
                                "Use ⌘ with ⌃ or ⌥. Function keys are unavailable."
                            ));
                            cx.notify();
                            return;
                        };
                        choice
                    }
                };
                if let Err(status) = hotkey::register(choice) {
                    editor.warning = Some(tf!(
                        "系统无法注册此组合，请换一个（{status}）",
                        "Shortcut unavailable. Try another ({status})."
                    ));
                    cx.notify();
                    return;
                }
                self.prefs.shortcuts.global_hotkey = choice;
            }
            Target::Command(i) => self.prefs.shortcuts.set(i, key),
            Target::Mapping => unreachable!("handled by the mapping editor"),
        }
        editor.cancel();
        self.save(cx, None);
        crate::terminal::menu::update_menu(&self.prefs, cx);
        cx.notify();
    }

    pub(super) fn record_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(state) = &mut self.settings else {
            return;
        };
        let Some(target) = state.keys.recording else {
            return;
        };
        match key.key.as_str() {
            "escape" => state.keys.cancel(),
            "backspace" | "delete" if !key.modifiers.modified() => self.set_key(target, None, cx),
            _ => match Chord::capture(key) {
                Some(chord) => self.set_key(target, Some(chord), cx),
                None => state.keys.warning = Some(state.keys.hint()),
            },
        }
        cx.notify();
    }

    pub(super) fn reset_keys(&mut self, cx: &mut Context<Self>) {
        let mut defaults = self.prefs.shortcuts.clone();
        if let Err(message) = defaults.reset_actions() {
            self.error = Some(message);
            cx.notify();
            return;
        }
        if let Err(code) = hotkey::register(0) {
            self.error = Some(tf!(
                "无法关闭全局快捷键（{code}）",
                "Could not disable global shortcut ({code})."
            ));
            cx.notify();
            return;
        }
        self.error = None;
        self.settings_marked.clear();
        if let Some(st) = &mut self.settings {
            st.keys = Editor::default();
        }
        self.prefs.shortcuts = defaults;
        self.save(cx, None);
        crate::terminal::menu::update_menu(&self.prefs, cx);
        cx.notify();
    }

    pub(super) fn key_filters(&self, editor: &Editor, cx: &mut Context<Self>) -> gpui::Div {
        let empty = editor.query.is_empty() && self.settings_marked.is_empty();
        let text = if empty {
            tf!("搜索操作或快捷键", "Search actions or shortcuts")
        } else if editor.searching {
            format!("{}{}▏", editor.query, self.settings_marked)
        } else {
            editor.query.clone()
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .pb(px(14.))
            .child(
                self.setting_target("filter-keys", div().id("filter-keys"))
                    .role(gpui::Role::SearchInput)
                    .aria_label(tf!("搜索操作或快捷键", "Search actions or shortcuts"))
                    .aria_value(editor.query.clone())
                    .aria_keyshortcuts(self.prefs.shortcuts.label("settings_find"))
                    .tab_index(0)
                    .focus_visible(|d| d.border_color(theme::accent_cyan()))
                    .flex_1()
                    .min_w_0()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(theme::bg_base())
                    .border_1()
                    .border_color(if editor.searching {
                        theme::accent_cyan()
                    } else {
                        theme::border()
                    })
                    .cursor_text()
                    .child(Icon::Search.view(16.).text_color(theme::text_muted()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .relative()
                            .text_color(if empty {
                                theme::text_muted()
                            } else {
                                theme::text_primary()
                            })
                            .child(text)
                            .when(editor.searching, |d| d.child(Self::input_anchor(cx))),
                    )
                    .when(!empty, |d| {
                        d.child(
                            button_base(div().id("clear-filter"), tf!("清除搜索", "Clear search"))
                                .size(px(22.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .child(Icon::Close.view(15.))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.settings_marked.clear();
                                    s.settings.as_mut().unwrap().keys.query.clear();
                                    cx.notify();
                                })),
                        )
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        let e = &mut s.settings.as_mut().unwrap().keys;
                        e.cancel();
                        e.searching = true;
                        cx.notify();
                    })),
            )
            .child(
                button_base(div().id("changed-only"), tf!("仅看已修改", "Modified only"))
                    .role(gpui::Role::CheckBox)
                    .aria_toggled(editor.changed_only.into())
                    .rounded(px(6.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .h(px(32.))
                    .text_color(theme::text_secondary())
                    .hover(|d| d.text_color(theme::text_primary()))
                    .child(
                        div()
                            .size(px(15.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(theme::border_strong())
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(editor.changed_only, |d| {
                                d.bg(theme::accent_cyan())
                                    .border_color(theme::accent_cyan())
                                    .child(Icon::Check.view(13.).text_color(theme::on_accent()))
                            }),
                    )
                    .child(tf!("仅看已修改", "Modified only"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.settings_marked.clear();
                        let e = &mut s.settings.as_mut().unwrap().keys;
                        e.cancel();
                        e.changed_only = !e.changed_only;
                        cx.notify();
                    })),
            )
    }

    fn key_row(
        &self,
        editor: &Editor,
        target: Target,
        name: &'static str,
        key: Option<&Chord>,
        changed: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let recording = editor.recording == Some(target);
        let i = target.index().unwrap_or(COMMANDS.len());
        let mut row = div()
            .id(("key-row", i))
            .flex()
            .items_center()
            .flex_none()
            .h(px(41.))
            .gap(px(9.))
            .px(px(10.))
            .rounded(px(7.))
            .hover(|d| d.bg(theme::bg_hover()))
            .when(recording, |d| d.bg(theme::bg_selected()))
            .child(div().flex_1().min_w_0().truncate().child(tr(name)));
        if changed {
            row = row.child(
                button_base(
                    div().id(("undo-key", i)),
                    format!("{} · {}", tr(name), tr("恢复默认")),
                )
                .size(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|d| d.bg(theme::bg_active()))
                .child(Icon::Undo.view(15.))
                .tooltip(hint(tr("恢复默认")))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.settings_marked.clear();
                    let default = target.index().and_then(|n| COMMANDS[n].default_key());
                    s.set_key(target, default, cx);
                })),
            );
        }
        row.child(self.record_button(editor, target, key, changed, cx))
    }

    fn toggle_recording(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.settings_marked.clear();
        let Some(st) = &mut self.settings else { return };
        let e = &mut st.keys;
        #[cfg(not(target_os = "macos"))]
        let _ = window;
        let recording = e.recording == Some(target);
        e.cancel();
        if !recording {
            e.recording = Some(target);
            #[cfg(target_os = "macos")]
            if let Some(mut keys) = hotkey::capture(window) {
                e.global_capture = Some(cx.spawn(async move |this, cx| {
                    while let Some(choice) = keys.recv().await {
                        let _ = this.update(cx, |s, cx| {
                            if s.settings.as_ref().and_then(|st| st.keys.recording) == Some(target)
                                && let Some(chord) = Chord::from_global(choice)
                            {
                                s.set_key(target, Some(chord), cx);
                            }
                        });
                    }
                }));
            }
        }
        cx.notify();
    }

    fn record_button(
        &self,
        editor: &Editor,
        target: Target,
        key: Option<&Chord>,
        changed: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let recording = editor.recording == Some(target);
        let i = target.index().unwrap_or(COMMANDS.len());
        let label = if recording {
            tr("请按组合键…").to_string()
        } else if let Some(key) = key {
            key.label()
        } else if target == Target::Global {
            tf!("未启用", "Off")
        } else {
            tf!("未设置", "Unassigned")
        };
        let name = match target {
            Target::Global => tr("全局呼出窗口"),
            Target::Command(index) => tr(COMMANDS[index].name),
            Target::Mapping => tr("组合键"),
        };
        button_base(div().id(("record", i)), format!("{name} · {label}"))
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(108.))
            .h(px(27.))
            .px(px(10.))
            .rounded(px(6.))
            .cursor_pointer()
            .border_1()
            .border_color(if recording {
                theme::accent_cyan()
            } else {
                theme::border()
            })
            .bg(if recording {
                theme::bg_selected()
            } else {
                theme::bg_elevated().into()
            })
            .text_color(if recording || changed {
                theme::accent_cyan()
            } else if key.is_none() {
                theme::text_muted()
            } else {
                theme::text_primary()
            })
            .font_weight(gpui::FontWeight::MEDIUM)
            .hover(|d| {
                d.border_color(theme::border_glow())
                    .text_color(theme::accent_cyan())
            })
            .child(label)
            .on_click(cx.listener(move |s, _, window, cx| {
                s.toggle_recording(target, window, cx);
            }))
    }

    pub(super) fn shortcut_list(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let editor = &settings.keys;
        let mut list = div().flex().flex_col();
        let header = |name: &'static str| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(32.))
                .px(px(10.))
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(tr(name))
                .child(div().flex_1().h(px(1.)).bg(theme::border()))
        };
        let mut last = "";
        let global = Chord::from_global(self.prefs.shortcuts.global_hotkey);
        if cfg!(target_os = "macos")
            && editor.matches("全局呼出窗口", "系统", global.as_ref(), global.is_some())
        {
            last = "系统";
            list = list
                .child(header(last))
                .child(self.key_row(
                    editor,
                    Target::Global,
                    "全局呼出窗口",
                    global.as_ref(),
                    global.is_some(),
                    cx,
                ))
                .child(
                    div()
                        .px(px(10.))
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(tf!(
                            "在其他应用中也可使用。再次按下可隐藏 OreoTerm。",
                            "Works in other apps. Press again to hide OreoTerm."
                        )),
                );
        }
        for (i, spec) in COMMANDS.iter().enumerate() {
            let key = self.prefs.shortcuts.get(i);
            let changed = key != spec.default_key().as_ref();
            if !editor.matches(spec.name, spec.group, key, changed) {
                continue;
            }
            if last != spec.group {
                list = list.child(header(spec.group).when(!last.is_empty(), |d| d.mt(px(14.))));
                last = spec.group;
            }
            list =
                list.child(self.key_row(editor, Target::Command(i), spec.name, key, changed, cx));
        }
        if last.is_empty() {
            list = list.child(
                div()
                    .py(px(46.))
                    .text_center()
                    .text_color(theme::text_muted())
                    .child(if editor.query.is_empty() {
                        tf!("快捷键均为默认设置", "All shortcuts use their defaults")
                    } else {
                        tf!("没有匹配的快捷键", "No matching shortcuts")
                    }),
            );
        }
        list
    }
}
