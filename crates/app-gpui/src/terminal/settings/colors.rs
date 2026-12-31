//! Color gallery, per-preset overrides and a staged sRGB editor.
use super::*;
use crate::{
    text_input::TextInput,
    theme::custom::{ANSI, Edits, INTERFACE, Scope, Slot, TERMINAL},
};
use gpui::{Entity, Pixels};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::terminal) enum Group {
    #[default]
    Interface,
    Terminal,
    Ansi,
}

impl Group {
    fn slots(self) -> &'static [Slot] {
        match self {
            Self::Interface => &INTERFACE,
            Self::Terminal => &TERMINAL,
            Self::Ansi => &ANSI,
        }
    }

    fn scope(self, ui: theme::UiAppearance) -> Scope {
        if self == Self::Interface {
            Scope::interface(ui)
        } else {
            Scope::Preset
        }
    }

    fn modified(self, edits: &Edits, scope: Scope) -> bool {
        (self == Self::Ansi && (edits.bright_bold.is_some() || edits.minimum_contrast.is_some()))
            || self
                .slots()
                .iter()
                .any(|key| edits.colors(scope).contains_key(key))
    }

    fn reset(self, edits: &mut Edits, scope: Scope) {
        for key in self.slots() {
            edits.colors_mut(scope).remove(key);
        }
        if self == Self::Ansi {
            edits.bright_bold = None;
            edits.minimum_contrast = None;
        }
    }
}

// A confirmation must never follow a change of tab, preset or appearance.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ResetTarget {
    profile: usize,
    scheme: usize,
    group: Group,
    scope: Scope,
}

#[derive(Default)]
pub(super) struct Editor {
    group: Group,
    confirming: Option<ResetTarget>,
    draft: Option<Draft>,
}

impl Editor {
    pub(super) fn show_ansi(&mut self) {
        self.group = Group::Ansi;
    }
    pub(super) fn editing(&self) -> bool {
        self.draft.is_some()
    }
}

struct Draft {
    profile: usize,
    name: String,
    scheme: usize,
    scope: Scope,
    key: Slot,
    original: u32,
    input: Entity<TextInput>,
    bounds: [Bounds<Pixels>; 3],
    drag: Option<usize>,
    offset: gpui::Point<Pixels>,
    return_focus: Option<gpui::FocusHandle>,
}

fn parse_hex(text: &str) -> Option<u32> {
    let value = text.trim();
    let digits = value.strip_prefix('#').unwrap_or(value);
    if digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

fn channel(color: u32, index: usize, value: u8) -> u32 {
    let mut bytes = color.to_be_bytes();
    bytes[1 + index] = value;
    u32::from_be_bytes(bytes)
}

pub(super) fn button(
    id: &'static str,
    title: impl Into<gpui::SharedString>,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    let title = title.into();
    button_base(div().id(id), title.clone())
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .when(primary, |d| {
            d.bg(theme::accent_cyan()).text_color(theme::on_accent())
        })
        .when(!primary, |d| {
            d.bg(theme::bg_surface()).border_color(theme::border())
        })
        .hover(|d| d.opacity(0.82))
        .child(title)
}

fn swatch(value: u32, size: f32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(6.))
        .bg(rgb(value))
        .border_1()
        .border_color(theme::tint(theme::text_primary(), 0.14))
}

impl Workspace {
    pub(super) fn scheme_picker(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut grid = div()
            .id("presets")
            .role(gpui::Role::RadioGroup)
            .aria_label(tf!("预置配色", "Color presets"))
            .flex()
            .flex_col()
            .gap(px(6.));
        // Retain the existing gallery order when adding presets.
        let order = std::iter::once(theme::ITERM)
            .chain((0..theme::SCHEMES.len()).filter(|i| *i != theme::ITERM))
            .collect::<Vec<_>>();
        for line in order.chunks(4) {
            let mut cells = div().flex().gap(px(6.));
            for &i in line {
                let mut palette = *theme::scheme(i);
                let label = profile_label(palette.name);
                let edited = self.prefs.custom_colors.get(&i);
                if let Some(edits) = edited {
                    edits.apply(&mut palette);
                }
                let selected = self.prefs.scheme == i;
                let tip = if edited.is_some() {
                    tf!("{label} · 已自定义", "{label} · Customized")
                } else {
                    label.to_string()
                };
                let card = button_base(div().id(("preset", i)), tip.clone())
                    .role(gpui::Role::RadioButton)
                    .aria_toggled(selected.into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(5.))
                    .h(px(46.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .bg(rgb(palette.base))
                    .border_2()
                    .border_color(if selected {
                        theme::accent_cyan()
                    } else {
                        theme::border()
                    })
                    .focus_visible(|d| d.border_color(rgb(palette.foreground)))
                    .hover(|d| d.border_color(theme::accent_cyan()))
                    .tooltip(super::super::hint(format!("{tip} · #{:06X}", palette.base)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(palette.foreground))
                            .child(div().min_w_0().truncate().child(label))
                            .when(selected, |d| {
                                d.child(Icon::Check.view(15.).text_color(rgb(palette.foreground)))
                            }),
                    )
                    .child(
                        div().flex().gap(px(3.)).children(
                            palette.ansi[9..15]
                                .iter()
                                .map(|&c| div().flex_1().h(px(5.)).rounded(px(2.)).bg(rgb(c))),
                        ),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if i != s.prefs.scheme {
                            s.action(Action::Scheme(i), w, cx);
                        }
                    }));
                cells = cells.child(card);
            }
            grid = grid.child(cells.children((line.len()..4).map(|_| div().flex_1().min_w_0())));
        }
        grid
    }

    pub(super) fn color_settings_link(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(caption({
                let name = profile_label(theme::scheme(self.prefs.scheme).name);
                let count = self
                    .prefs
                    .custom_colors
                    .get(&self.prefs.scheme)
                    .map_or(0, |e| e.preset.len() + e.light.len() + e.dark.len());
                tf!(
                    "方案 · {name} · 已自定义 {count} 项颜色",
                    "Preset · {name} · {count} custom colors"
                )
            }))
            .child(
                button(
                    "edit-colors",
                    tf!("自定义配色…", "Customize Colors…"),
                    false,
                )
                .on_click(cx.listener(|s, _, _, cx| s.select_settings_page(Page::Colors, cx))),
            )
    }

    pub(super) fn select_color_group(&mut self, group: Group, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.settings {
            state.colors.group = group;
            state.colors.confirming = None;
            state.scroll.set_offset(Default::default());
            cx.notify();
        }
    }

    pub(super) fn toggle_contrast(&mut self, cx: &mut Context<Self>) {
        let enabled = self.prefs.minimum_contrast();
        self.update_colors(
            |edits| edits.minimum_contrast = (!enabled).then_some(true),
            cx,
        );
    }

    fn update_colors(&mut self, change: impl FnOnce(&mut Edits), cx: &mut Context<Self>) {
        let index = self.prefs.scheme;
        let edits = self.prefs.custom_colors.entry(index).or_default();
        change(edits);
        if *edits == Edits::default() {
            self.prefs.custom_colors.remove(&index);
        }
        if let Some(state) = &mut self.settings {
            state.colors.confirming = None;
        }
        self.save(cx, None);
        cx.refresh_windows();
        cx.notify();
    }

    fn color_preview(&self) -> gpui::Div {
        let colors = self.prefs.foregrounds(self.prefs.colors());
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(14.))
            .h(px(46.))
            .bg(rgb(colors.base))
            .text_color(rgb(colors.foreground))
            .rounded(px(9.))
            .font_family(self.prefs.font.clone())
            .text_size(px(13.))
            .child(div().text_color(rgb(colors.ansi[10])).child("studio"))
            .child(div().text_color(rgb(colors.ansi[12])).child("~/project"))
            .child("$ ls")
            .child(
                div()
                    .bg(rgb(colors.selection))
                    .text_color(rgb(colors.selected_text))
                    .px(px(4.))
                    .child("src"),
            )
            .child(div().text_color(rgb(colors.link)).underline().child("docs"))
            .child(
                div()
                    .bg(rgb(colors.cursor))
                    .text_color(rgb(colors.cursor_text))
                    .child("A"),
            )
            .child(div().flex_1())
            .children(colors.ansi[1..7].iter().map(|&c| swatch(c, 14.)))
    }

    pub(super) fn color_panel(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let state = &settings.colors;
        if let Some(draft) = &state.draft {
            return self.color_editor(draft, cx);
        }
        let group = state.group;
        let scheme = self.prefs.colors();
        let scope = group.scope(self.prefs.ui_appearance);
        let target = ResetTarget {
            profile: self.prefs.selected,
            scheme: self.prefs.scheme,
            group,
            scope,
        };
        let confirming = state.confirming == Some(target);
        let edits = self.prefs.custom_colors.get(&self.prefs.scheme);
        let modified = edits.is_some_and(|edits| group.modified(edits, scope));
        let mut groups = segmented(tf!("配色分组", "Color groups"));
        for (kind, title) in [
            (Group::Interface, tf!("界面", "Interface")),
            (Group::Terminal, tf!("终端", "Terminal")),
            (Group::Ansi, "ANSI".into()),
        ] {
            groups = groups.child(
                segment(("color-group", kind as usize), title, group == kind).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.select_color_group(kind, cx);
                    }),
                ),
            );
        }
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(groups)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(theme::text_secondary())
                    .child(profile_label(scheme.name)),
            )
            .when(modified && confirming, |d| {
                d.child(
                    button("keep-colors", tr("取消"), false).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(st) = &mut s.settings {
                                st.colors.confirming = None;
                            }
                            cx.notify();
                        },
                    )),
                )
            })
            .when(modified, |d| {
                d.child(
                    button(
                        "reset-group",
                        if confirming {
                            tf!("确认还原", "Confirm Reset")
                        } else {
                            tf!("还原本组", "Reset Group")
                        },
                        confirming,
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(st) = &mut s.settings {
                            if st.colors.confirming == Some(target) {
                                s.update_colors(|edits| group.reset(edits, scope), cx);
                            } else {
                                st.colors.confirming = Some(target);
                                cx.notify();
                            }
                        }
                    })),
                )
            });
        let mut body = sections().child(section().child(self.profile_row(cx)).child(header));
        if group == Group::Interface {
            let note = match scope {
                Scope::Light => tf!(
                    "正在编辑浅色界面，深色界面单独保存。",
                    "Editing the light appearance. Dark colors are stored separately."
                ),
                Scope::Dark => tf!(
                    "正在编辑深色界面，浅色界面单独保存。",
                    "Editing the dark appearance. Light colors are stored separately."
                ),
                Scope::Preset => tf!(
                    "界面沿用终端方案，可单独覆盖下方颜色。",
                    "The interface follows the terminal preset. Override individual colors below."
                ),
            };
            body = body.child(section().child(self.interface_row(cx)).child(caption(note)));
        } else {
            body = body.child(self.color_preview());
        }
        if group == Group::Ansi {
            let label = tf!("增强前景对比度", "Enhance text contrast");
            let enabled = self.prefs.minimum_contrast();
            body = body.child(section()
                .child(row(label.clone()).child(
                    self.setting_target("minimum-contrast", switch_control("minimum-contrast", label, enabled))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.toggle_contrast(cx);
                        }))))
                .child(caption(tf!(
                    "按不透明背景检查原色。! 表示低于 4.5∶1。增强仅调整默认底色上的正文与 ANSI 前景，不改原色。",
                    "Original ratios on the opaque base. ! marks values below 4.5∶1. Enhancement affects only text and ANSI foregrounds on the default background."
                ))));
        }
        let parts: &[(String, &[Slot])] = match group {
            Group::Interface => &[
                (tf!("窗口与面板", "Windows and panels"), &INTERFACE[..6]),
                (tf!("文字与交互", "Text and controls"), &INTERFACE[6..17]),
                (tf!("状态与文件", "Status and files"), &INTERFACE[17..]),
            ],
            Group::Terminal => &[(tf!("终端内容", "Terminal content"), &TERMINAL)],
            Group::Ansi => &[
                (tf!("标准色", "Standard"), &ANSI[..8]),
                (tf!("高亮色", "Bright"), &ANSI[8..]),
            ],
        };
        for (label, keys) in parts {
            let mut list = section().child(caption(label.clone()));
            for line in keys.chunks(3) {
                let mut row = div().flex().gap(px(6.));
                for &key in line {
                    let changed = edits.is_some_and(|e| e.colors(scope).contains_key(&key));
                    let value = key.value(scheme);
                    let code = format!("#{value:06X}");
                    let ratio = theme::contrast(rgb(value), rgb(scheme.base));
                    let tip = if group == Group::Ansi {
                        format!("{}  {code} · {ratio:.2} ∶ 1", key.label())
                    } else {
                        format!("{}  {code}", key.label())
                    };
                    row = row.child(
                        button_base(div().id(("color-well", key as usize)), tip.clone())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(6.))
                            .h(px(34.))
                            .rounded(px(7.))
                            .tooltip(super::super::hint(tip))
                            .hover(|d| d.bg(theme::bg_hover()))
                            .child(swatch(value, 22.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.))
                                    .child(key.label()),
                            )
                            .when(changed, |d| {
                                d.child(div().size(px(5.)).rounded_full().bg(theme::accent_cyan()))
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .text_size(px(11.))
                                    .line_height(px(13.))
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_secondary())
                                    .child(code)
                                    .when(group == Group::Ansi, |d| {
                                        let low = ratio < 4.5;
                                        d.child(
                                            div()
                                                .when(low, |d| d.text_color(theme::accent_amber()))
                                                .child(format!(
                                                    "{}{ratio:.2} ∶ 1",
                                                    if low { "! " } else { "" }
                                                )),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.edit_color(key, scope, value, w, cx)
                            })),
                    );
                }
                for _ in line.len()..3 {
                    row = row.child(div().flex_1().px(px(7.)));
                }
                list = list.child(row);
            }
            body = body.child(list);
        }
        if group == Group::Ansi {
            let title = tf!("粗体使用高亮色", "Use bright colors for bold text");
            body = body.child(
                section().child(
                    row(title.clone()).child(
                        self.setting_target(
                            "bright-bold",
                            switch_control("bright-bold", title, scheme.bright_bold),
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            let value = !s.prefs.colors().bright_bold;
                            let default = theme::scheme(s.prefs.scheme).bright_bold;
                            s.update_colors(
                                |e| e.bright_bold = (value != default).then_some(value),
                                cx,
                            );
                        })),
                    ),
                ),
            );
        }
        body
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Apply,
    Cancel,
    Reset,
}

impl Workspace {
    pub(super) fn jump_to_color(&mut self, key: Slot, w: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &mut self.settings else {
            return;
        };
        let group = if ANSI.contains(&key) {
            Group::Ansi
        } else if TERMINAL.contains(&key) {
            Group::Terminal
        } else {
            Group::Interface
        };
        state.colors.group = group;
        let scope = group.scope(self.prefs.ui_appearance);
        let value = key.value(self.prefs.colors());
        self.edit_color(key, scope, value, w, cx);
    }

    fn edit_color(
        &mut self,
        key: Slot,
        scope: Scope,
        original: u32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            TextInput::new("#RRGGBB", cx)
                .with_value(format!("#{original:06X}"))
                .on_change(move |_, _, cx| {
                    let _ = owner.update(cx, |_, cx| cx.notify());
                })
        });
        self.error = None;
        settings.colors.confirming = None;
        settings.colors.draft = Some(Draft {
            profile: self.prefs.selected,
            name: self.prefs.name.clone(),
            scheme: self.prefs.scheme,
            scope,
            key,
            original,
            input: input.clone(),
            drag: None,
            bounds: Default::default(),
            offset: settings.scroll.offset(),
            return_focus: w.focused(cx),
        });
        settings.scroll.set_offset(Default::default());
        input.update(cx, |field, cx| field.focus_and_select(None, w, cx));
        w.prevent_default();
        cx.notify();
    }

    fn finish_color(&mut self, how: Finish, w: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &mut self.settings else {
            return;
        };
        let Some(draft) = state.colors.draft.as_ref() else {
            return;
        };
        let value = parse_hex(draft.input.read(cx).value());
        if how == Finish::Apply && value.is_none() {
            return;
        }
        let draft = state.colors.draft.take().unwrap();
        state.scroll.set_offset(draft.offset);
        if let Some(handle) = draft.return_focus {
            w.focus(&handle, cx);
        }
        cx.notify();
        if how == Finish::Cancel {
            return;
        }
        if draft.profile != self.prefs.selected
            || draft.name != self.prefs.name
            || draft.scheme != self.prefs.scheme
        {
            self.error = Some(tf!(
                "当前配置已变化，请重新选择要编辑的颜色。",
                "The profile changed. Select the color again."
            ));
            return;
        }
        if how == Finish::Apply && value == Some(draft.original) {
            return;
        }
        self.update_colors(
            |edits| {
                let colors = edits.colors_mut(draft.scope);
                if how == Finish::Reset {
                    colors.remove(&draft.key);
                } else if let Some(color) = value {
                    colors.insert(draft.key, color);
                }
            },
            cx,
        );
    }

    pub(super) fn handling_color_key(
        &mut self,
        ks: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(st) = &mut self.settings else {
            return false;
        };
        let modifiers = ks.modifiers;
        if let Some(draft) = &st.colors.draft {
            match ks.key.as_str() {
                "escape" => self.finish_color(Finish::Cancel, w, cx),
                "enter" if draft.input.focus_handle(cx).is_focused(w) => {
                    self.finish_color(Finish::Apply, w, cx)
                }
                "tab" if !modifiers.platform && !modifiers.control => {
                    if modifiers.shift {
                        w.focus_prev(cx)
                    } else {
                        w.focus_next(cx)
                    }
                }
                _ => return true, // Field and sliders handle their own editing keys.
            }
        } else if st.colors.confirming.is_some() && ks.key == "escape" {
            st.colors.confirming = None;
            cx.notify();
        } else {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        true
    }

    fn draft(&mut self) -> Option<&mut Draft> {
        self.settings.as_mut()?.colors.draft.as_mut()
    }

    fn replace_color(&mut self, value: u32, cx: &mut Context<Self>) {
        if let Some(draft) = self.draft() {
            draft.input.update(cx, |field, cx| {
                field.replace_value(format!("#{value:06X}"), cx)
            });
            cx.notify();
        }
    }

    fn move_color_slider(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(draft) = self.draft() else { return };
        let Some(index) = draft.drag else { return };
        let bounds = draft.bounds[index];
        if bounds.size.width <= px(0.) {
            return;
        }
        let part = ((x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        let old = parse_hex(draft.input.read(cx).value()).unwrap_or(draft.original);
        self.replace_color(channel(old, index, (255. * part).round() as u8), cx);
    }

    pub(super) fn drag_color(&mut self, event: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button == Some(MouseButton::Left) {
            self.move_color_slider(event.position.x, cx);
        } else {
            self.stop_color_drag();
        }
    }

    pub(super) fn stop_color_drag(&mut self) {
        if let Some(draft) = self.draft() {
            draft.drag = None;
        }
    }

    fn channel_slider(&self, index: usize, value: u32, cx: &mut Context<Self>) -> gpui::Div {
        let byte = value.to_be_bytes()[index + 1];
        let label = ["R", "G", "B"][index];
        let owner = cx.weak_entity();
        let increment = owner.clone();
        let decrement = owner.clone();
        let start = rgb(channel(value, index, 0));
        let end = rgb(channel(value, index, 255));
        div()
            .flex()
            .gap(px(12.))
            .items_center()
            .h(px(30.))
            .child(div().w(px(14.)).child(label))
            .child(
                div()
                    .id(("channel", index))
                    .role(gpui::Role::Slider)
                    .aria_label(label)
                    .aria_numeric_value(f64::from(byte))
                    .aria_value(byte.to_string())
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(255.)
                    .aria_numeric_value_step(1.)
                    .aria_orientation(gpui::Orientation::Horizontal)
                    .on_a11y_action(gpui::AccessibleAction::Increment, move |_, _, cx| {
                        let _ = increment.update(cx, |s, cx| {
                            s.replace_color(channel(value, index, byte.saturating_add(1)), cx)
                        });
                    })
                    .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, _, cx| {
                        let _ = decrement.update(cx, |s, cx| {
                            s.replace_color(channel(value, index, byte.saturating_sub(1)), cx)
                        });
                    })
                    .tab_index(0)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(6.))
                    .focus_visible(|d| d.border_color(theme::accent_cyan()))
                    .on_key_down(cx.listener(move |s, e: &gpui::KeyDownEvent, w, cx| {
                        let step = if e.keystroke.modifiers.shift { 10 } else { 1 };
                        let new = match e.keystroke.key.as_str() {
                            "left" | "down" => byte.saturating_sub(step),
                            "right" | "up" => byte.saturating_add(step),
                            "home" => 0,
                            "end" => 255,
                            _ => return,
                        };
                        s.replace_color(channel(value, index, new), cx);
                        cx.stop_propagation();
                        w.prevent_default();
                    }))
                    .h(px(26.))
                    .px(px(10.))
                    .flex_1()
                    .cursor_pointer()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, cx| {
                                let _ = owner.update(cx, |s, _| {
                                    if let Some(draft) = s.draft() {
                                        draft.bounds[index] = b;
                                    }
                                });
                                let center = b.center().y;
                                let grad = gpui::linear_gradient(
                                    90.,
                                    gpui::linear_color_stop(start, 0.),
                                    gpui::linear_color_stop(end, 1.),
                                );
                                w.paint_quad(
                                    gpui::fill(
                                        Bounds::new(
                                            gpui::point(b.left(), center - px(4.)),
                                            gpui::size(b.size.width, px(8.)),
                                        ),
                                        grad,
                                    )
                                    .corner_radii(px(4.)),
                                );
                                let x = b.left() + b.size.width * f32::from(byte) / 255.;
                                for (r, c) in
                                    [(8., rgb(0x70737b)), (7., rgb(0xffffff)), (5., rgb(value))]
                                {
                                    w.paint_quad(
                                        gpui::fill(
                                            Bounds::new(
                                                gpui::point(x - px(r), center - px(r)),
                                                gpui::size(px(2. * r), px(2. * r)),
                                            ),
                                            c,
                                        )
                                        .corner_radii(px(r)),
                                    );
                                }
                            },
                        )
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &gpui::MouseDownEvent, _, cx| {
                            if let Some(draft) = s.draft() {
                                draft.drag = Some(index);
                            }
                            s.move_color_slider(e.position.x, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(
                div()
                    .w(px(28.))
                    .text_right()
                    .font_family(theme::mono_font())
                    .child(byte.to_string()),
            )
    }

    fn color_editor(&self, draft: &Draft, cx: &mut Context<Self>) -> gpui::Div {
        let parsed = parse_hex(draft.input.read(cx).value());
        let value = parsed.unwrap_or(draft.original);
        let palette = self.prefs.colors();
        let changed = self
            .prefs
            .custom_colors
            .get(&draft.scheme)
            .is_some_and(|e| e.colors(draft.scope).contains_key(&draft.key));
        let (ink, paper) = preview_pair(draft.key, value, palette);
        let contrast = theme::contrast(rgb(ink), rgb(paper));
        let label = draft.key.label();
        let code = format!("#{:06X}", draft.original);
        let title = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .h(px(32.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(label),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(caption(profile_label(&draft.name).to_owned())),
            )
            .child(div().flex_1())
            .child(swatch(draft.original, 18.))
            .child(caption(code));
        let preview = div()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(px(3.))
            .h(px(94.))
            .rounded(px(9.))
            .border_1()
            .border_color(theme::border())
            .bg(rgb(paper))
            .text_color(rgb(ink))
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Aa  新月  0123"),
            )
            .child(
                div()
                    .font_family(theme::mono_font())
                    .child("studio  ~/project  % "),
            );
        let entry = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .child(swatch(value, 28.))
            .child(div().w(px(122.)).child(draft.input.clone()))
            .when(parsed.is_none(), |d| {
                d.child(
                    div()
                        .text_color(theme::accent_red())
                        .text_size(px(12.))
                        .child(tf!(
                            "请输入 6 位十六进制颜色值",
                            "Enter six hexadecimal digits"
                        )),
                )
            })
            .when(parsed.is_some(), |d| {
                d.child(div().flex_1()).child(
                    div()
                        .text_size(px(12.))
                        .text_color(if contrast < 4.5 {
                            theme::accent_amber()
                        } else {
                            theme::text_secondary()
                        })
                        .child(tf!(
                            "预览对比度  {contrast:.2} ∶ 1",
                            "Preview contrast  {contrast:.2} ∶ 1"
                        )),
                )
            });
        let mut samples = div().flex().items_center().h(px(32.)).gap(px(6.));
        for (i, &color) in palette.ansi.iter().enumerate() {
            samples = samples.child(
                button_base(div().id(("sample", i)), format!("#{color:06X}"))
                    .flex_1()
                    .h(px(22.))
                    .bg(rgb(color))
                    .rounded(px(5.))
                    .border_color(theme::border())
                    .hover(|d| d.border_color(theme::text_primary()))
                    .tooltip(super::super::hint(format!("#{color:06X}")))
                    .on_click(cx.listener(move |s, _, _, cx| s.replace_color(color, cx))),
            );
        }
        let controls = section()
            .child(entry)
            .when(
                parsed.is_some()
                    && contrast < 4.5
                    && (ANSI.contains(&draft.key) || draft.key == Slot::Foreground),
                |d| {
                    let suggested = theme::legible_foreground(value, paper);
                    d.child(
                        button(
                            "suggest-color",
                            tf!(
                                "预览建议颜色  #{suggested:06X}",
                                "Preview suggestion  #{suggested:06X}"
                            ),
                            false,
                        )
                        .on_click(cx.listener(move |s, _, _, cx| s.replace_color(suggested, cx))),
                    )
                },
            )
            .children((0..3).map(|i| self.channel_slider(i, value, cx)))
            .child(samples);
        let footer = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .when(changed, |d| {
                d.child(
                    button("reset-color", tf!("还原此颜色", "Reset Color"), false)
                        .on_click(cx.listener(|s, _, w, cx| s.finish_color(Finish::Reset, w, cx))),
                )
            })
            .child(div().flex_1())
            .child(
                button("cancel-color", tr("取消"), false)
                    .on_click(cx.listener(|s, _, w, cx| s.finish_color(Finish::Cancel, w, cx))),
            )
            .child(
                button("apply-color", tf!("应用", "Apply"), true)
                    .when(parsed.is_none(), |d| d.opacity(0.4).cursor_default())
                    .on_click(cx.listener(|s, _, w, cx| s.finish_color(Finish::Apply, w, cx))),
            );
        div().flex().justify_center().child(
            sections()
                .w_full()
                .max_w(px(550.))
                .child(title)
                .child(preview)
                .child(controls)
                .child(footer),
        )
    }
}

fn preview_pair(key: Slot, value: u32, scheme: theme::Scheme) -> (u32, u32) {
    use Slot::*;
    let other = |slot: Slot| slot.value(scheme);
    match key {
        Background => (scheme.foreground, value),
        Cursor => (scheme.cursor_text, value),
        CursorText => (value, scheme.cursor),
        CopyCursor => (scheme.copy_text, value),
        CopyText => (value, scheme.copy_cursor),
        Selection => (scheme.selected_text, value),
        SelectedText => (value, scheme.selection),
        Accent => (other(OnAccent), value),
        OnAccent => (value, other(Accent)),
        Window | Sidebar | Surface | Elevated | Control | Backdrop | Hover | Pressed
        | Highlight => (other(Primary), value),
        _ if INTERFACE.contains(&key) => (value, other(Window)),
        _ => (value, scheme.base),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_paste_and_sliders_preserve_all_channels() {
        assert_eq!(parse_hex(" #0F87aC "), Some(0x0f87ac));
        assert_eq!(parse_hex("000000"), Some(0));
        for value in [
            "", "#abc", "#1234567", "GG8888", "＋123", "faaaa+", "-12345",
        ] {
            assert_eq!(parse_hex(value), None);
        }
        assert_eq!(channel(0x123456, 0, 255), 0xff3456);
        assert_eq!(channel(0x123456, 1, 0), 0x120056);
        assert_eq!(channel(0x123456, 2, 255), 0x1234ff);
    }

    #[test]
    fn resetting_one_group_preserves_other_groups_and_appearances() {
        let mut edits = Edits::default();
        edits.preset.insert(Slot::Blue, 1);
        edits.preset.insert(Slot::Background, 2);
        edits.preset.insert(Slot::Window, 3);
        edits.dark.insert(Slot::Window, 4);
        edits.bright_bold = Some(true);
        edits.minimum_contrast = Some(true);
        Group::Ansi.reset(&mut edits, Scope::Preset);
        assert!(!Group::Ansi.modified(&edits, Scope::Preset));
        assert_eq!(edits.preset[&Slot::Background], 2);
        Group::Interface.reset(&mut edits, Scope::Preset);
        assert!(!edits.preset.contains_key(&Slot::Window));
        assert_eq!(edits.dark[&Slot::Window], 4);
    }
}
