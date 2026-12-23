use super::*;
use crate::{
    app::tab_btn,
    terminal::shortcuts::{Mapping, MappingKind},
    text_input::TextInput,
};
use gpui::Entity;

pub(in crate::terminal::settings) struct Draft {
    original: Option<Mapping>,
    chord: Option<Chord>,
    kind: MappingKind,
    pub input: Entity<TextInput>,
    confirming_delete: bool,
}

impl Draft {
    pub(in crate::terminal::settings) fn title(&self) -> String {
        if self.original.is_some() {
            tf!("编辑映射", "Edit Mapping")
        } else {
            tf!("新建映射", "New Mapping")
        }
    }

    // Another workspace can change the list while this editor is open.
    fn index(&self, keys: &Shortcuts) -> Result<Option<usize>, String> {
        self.original
            .as_ref()
            .map(|original| {
                keys.mappings
                    .iter()
                    .position(|m| m == original)
                    .ok_or_else(|| {
                        tf!(
                            "其他窗口已修改此映射，请取消并重新打开",
                            "This mapping changed in another window. Cancel and reopen it."
                        )
                    })
            })
            .transpose()
    }

    pub(super) fn record(&mut self, chord: Option<Chord>, keys: &Shortcuts) -> Result<(), String> {
        if let Some(chord) = &chord
            && let Some(message) = keys.mapping_conflict(self.index(keys)?, chord)
        {
            return Err(message);
        }
        self.chord = chord;
        self.confirming_delete = false;
        Ok(())
    }

    fn save(&self, keys: &mut Shortcuts, cx: &App) -> Result<(), String> {
        let chord = self
            .chord
            .clone()
            .ok_or_else(|| tf!("请先录制组合键", "Record a shortcut first"))?;
        let value = self.input.read(cx).value().to_owned();
        keys.put_mapping(
            self.index(keys)?,
            Mapping {
                chord,
                kind: self.kind,
                value,
            },
        )
    }
}

impl Workspace {
    fn edit_mapping(&mut self, original: Option<Mapping>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &mut self.settings else {
            return;
        };
        state.keys.cancel();
        self.error = None;
        let input = cx.new(|cx| {
            TextInput::new(tf!("输入要发送的内容", "Enter what to send"), cx)
                .native_input()
                .with_value(
                    original
                        .as_ref()
                        .map(|m| m.value.clone())
                        .unwrap_or_default(),
                )
        });
        let new = original.is_none();
        state.keys.draft = Some(Draft {
            chord: original.as_ref().map(|m| m.chord.clone()),
            kind: original.as_ref().map_or(MappingKind::Text, |m| m.kind),
            original,
            input: input.clone(),
            confirming_delete: false,
        });
        if new {
            self.toggle_recording(Target::Mapping, w, cx);
        } else {
            w.prevent_default();
            input.update(cx, |field, cx| field.focus_and_select(None, w, cx));
        }
        cx.notify();
    }

    pub(in crate::terminal::settings) fn finish_mapping(
        &mut self,
        save: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.settings else {
            return;
        };
        let editor = &mut state.keys;
        editor.cancel();
        let Some(draft) = &editor.draft else { return };
        if save && let Err(message) = draft.save(&mut self.prefs.shortcuts, cx) {
            editor.warning = Some(message);
            cx.notify();
            return;
        }
        editor.draft = None;
        if save {
            self.save(cx, None);
        }
        cx.notify();
    }

    fn delete_mapping(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &mut self.settings else {
            return;
        };
        let editor = &mut state.keys;
        editor.cancel();
        let Some(draft) = &mut editor.draft else {
            return;
        };
        if !draft.confirming_delete {
            draft.confirming_delete = true;
        } else {
            match draft.index(&self.prefs.shortcuts) {
                Ok(Some(i)) => {
                    self.prefs.shortcuts.mappings.remove(i);
                    editor.draft = None;
                    self.save(cx, None);
                }
                Ok(None) => return,
                Err(message) => editor.warning = Some(message),
            }
        }
        cx.notify();
    }

    pub(in crate::terminal::settings) fn mapping_tabs(
        &self,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut tabs = div().flex().h(px(30.)).items_center().gap(px(4.));
        for (id, label, mappings) in [
            ("app-shortcuts", tf!("应用操作", "Actions"), false),
            ("input-mappings", tf!("按键映射", "Input Mappings"), true),
        ] {
            tabs = tabs.child(tab_btn(
                id,
                label,
                editor.mapping_page == mappings,
                cx.listener(move |s, _, _, cx| {
                    let Some(state) = &mut s.settings else { return };
                    s.settings_marked.clear();
                    s.error = None;
                    state.keys.cancel();
                    state.keys.mapping_page = mappings;
                    cx.notify();
                }),
            ));
        }
        tabs
    }

    pub(in crate::terminal::settings) fn new_mapping_button(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        button("new-mapping", tf!("新建映射", "New Mapping"), true).on_mouse_down(
            MouseButton::Left,
            cx.listener(|s, _, w, cx| s.edit_mapping(None, w, cx)),
        )
    }

    pub(in crate::terminal::settings) fn mapping_list(
        &self,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        if let Some(draft) = &editor.draft {
            return self.mapping_form(editor, draft, cx);
        }
        let mut list = div().flex().flex_col().gap(px(4.));
        if self.prefs.shortcuts.mappings.is_empty() {
            return list
                .items_center()
                .pt(px(66.))
                .gap(px(10.))
                .child(Icon::Keyboard.view(34.).text_color(theme::accent_cyan()))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(15.))
                        .child(tf!("用组合键输入常用内容", "Type with a shortcut")),
                )
                .child(div().text_color(theme::text_secondary()).child(tf!(
                    "点击「新建映射」，把常用文本或按键序列绑定到组合键。",
                    "Choose New Mapping to insert text or send a key sequence."
                )));
        }
        for (i, mapping) in self.prefs.shortcuts.mappings.iter().enumerate() {
            let original = mapping.clone();
            list = list.child(
                div()
                    .id(("input-mapping", i))
                    .flex()
                    .items_center()
                    .h(px(44.))
                    .gap(px(10.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(
                        div()
                            .w(px(102.))
                            .text_color(theme::accent_cyan())
                            .child(mapping.chord.label()),
                    )
                    .child(
                        div()
                            .w(px(92.))
                            .text_color(theme::text_secondary())
                            .child(kind_label(mapping.kind)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono_font())
                            .child(mapping.value.clone()),
                    )
                    .child(Icon::Edit.view(15.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            s.edit_mapping(Some(original.clone()), w, cx)
                        }),
                    ),
            );
        }
        list
    }

    fn mapping_form(&self, editor: &Editor, draft: &Draft, cx: &mut Context<Self>) -> gpui::Div {
        let mut kinds = div().h(px(30.)).flex().items_center().gap(px(4.));
        for (id, kind) in [
            ("mapping-text", MappingKind::Text),
            ("mapping-sequence", MappingKind::Sequence),
        ] {
            kinds = kinds.child(tab_btn(
                id,
                kind_label(kind),
                kind == draft.kind,
                cx.listener(move |s, _, w, cx| {
                    let Some(state) = &mut s.settings else { return };
                    state.keys.cancel();
                    if let Some(draft) = &mut state.keys.draft {
                        draft.kind = kind;
                        draft.confirming_delete = false;
                        w.prevent_default();
                        w.focus(&draft.input.focus_handle(cx), cx);
                    }
                    cx.notify();
                }),
            ));
        }
        let help = match draft.kind {
            MappingKind::Text => tf!(
                "按原样输入单行文本，例如 git status。不会自动按回车。",
                "Insert a single line such as git status literally. Return is never added."
            ),
            MappingKind::Sequence => tf!(
                r"支持 \e、\xNN、\t、\b、\\、\r 和 \n。例如 \e[A 发送上方向键。\r 和 \n 可能执行命令。",
                r"Use \e, \xNN, \t, \b, \\, \r or \n. For example, \e[A sends Up. Both \r and \n can run commands."
            ),
        };
        div()
            .flex()
            .flex_col()
            .pt(px(6.))
            .gap(px(14.))
            .child(row(tr("组合键")).child(self.record_button(
                editor,
                Target::Mapping,
                draft.chord.as_ref(),
                true,
                cx,
            )))
            .child(kinds)
            .child(div().child(draft.input.clone()).on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    if let Some(state) = &mut s.settings {
                        state.keys.cancel();
                        if let Some(draft) = &mut state.keys.draft {
                            draft.confirming_delete = false;
                        }
                        cx.notify();
                    }
                }),
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_secondary())
                    .child(help),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(6.))
                    .when(draft.original.is_some(), |d| {
                        let label = if draft.confirming_delete {
                            tf!("确认删除", "Confirm Delete")
                        } else {
                            tf!("删除映射", "Delete Mapping")
                        };
                        d.child(
                            button("delete-mapping", label, false)
                                .text_color(theme::accent_red())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|s, _, _, cx| s.delete_mapping(cx)),
                                ),
                        )
                    })
                    .child(div().flex_1())
                    .child(button("cancel-mapping", tr("取消"), false).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| s.finish_mapping(false, cx)),
                    ))
                    .child(button("save-mapping", tr("保存"), true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| s.finish_mapping(true, cx)),
                    )),
            )
    }
}

fn kind_label(kind: MappingKind) -> String {
    match kind {
        MappingKind::Text => tf!("输入文本", "Insert Text"),
        MappingKind::Sequence => tf!("发送序列", "Send Sequence"),
    }
}

fn button(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(7.))
        .cursor_pointer()
        .bg(theme::bg_active())
        .text_color(theme::text_primary())
        .when(primary, |d| {
            d.bg(theme::accent_cyan()).text_color(theme::on_accent())
        })
        .hover(|d| d.opacity(0.85))
        .child(label.into())
}
