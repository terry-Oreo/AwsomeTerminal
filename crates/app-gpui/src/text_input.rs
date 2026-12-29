use crate::theme;
use gpui::{Bounds, Pixels, ShapedLine, TextAlign, canvas, fill, point, size};
use gpui::{
    ClipboardItem, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};

use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

gpui::actions!(oreoterm, [Cut, Undo, Redo]);

/// The workspace captures keystrokes before child controls. Reserve these keys
/// for a focused editor even when a user has mapped the chord to another action.
pub(crate) fn editing_shortcut(ks: &gpui::Keystroke) -> bool {
    let m = ks.modifiers;
    (m.platform != m.control)
        && !m.alt
        && (matches!(
            ks.key.as_str(),
            "left" | "right" | "backspace" | "delete" | "z"
        ) || !m.shift && matches!(ks.key.as_str(), "a" | "c" | "x" | "v"))
}

#[derive(Clone, Default)]
struct Buffer {
    text: String,
    // Both ends of the selection are UTF-8 offsets on grapheme boundaries.
    anchor: usize,
    caret: usize,
}

impl Buffer {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    fn move_to(&mut self, offset: usize, extend: bool) {
        self.caret = offset;
        if !extend {
            self.anchor = offset;
        }
    }

    fn neighbor(&self, right: bool, m: gpui::Modifiers) -> usize {
        if m.platform {
            return if right { self.text.len() } else { 0 };
        }
        if right {
            let tail = &self.text[self.caret..];
            if m.alt {
                return tail
                    .unicode_word_indices()
                    .next()
                    .map_or(self.text.len(), |(offset, word)| {
                        self.caret + offset + word.len()
                    });
            }
            self.caret + tail.graphemes(true).next().map_or(0, str::len)
        } else {
            let head = &self.text[..self.caret];
            if m.alt {
                return head
                    .unicode_word_indices()
                    .next_back()
                    .map_or(0, |(offset, _)| offset);
            }
            head.grapheme_indices(true)
                .next_back()
                .map_or(0, |(offset, _)| offset)
        }
    }

    fn horizontal(&mut self, right: bool, m: gpui::Modifiers) {
        let selected = self.selection();
        let offset = if !selected.is_empty() && !m.shift && !m.platform && !m.alt {
            if right { selected.end } else { selected.start }
        } else {
            self.neighbor(right, m)
        };
        self.move_to(offset, m.shift);
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        let end = range.start + text.len();
        self.text.replace_range(range, text);
        // A combining mark or ZWJ can join an inserted character to the
        // following grapheme. Never leave the cursor inside that cluster.
        let caret = if end == self.text.len() {
            end
        } else {
            self.text
                .grapheme_indices(true)
                .find(|(offset, _)| *offset >= end)
                .map_or(self.text.len(), |(offset, _)| offset)
        };
        self.move_to(caret, false);
    }
}

#[derive(Default)]
struct History {
    undo: Vec<Buffer>,
    redo: Vec<Buffer>,
}

impl History {
    fn record(&mut self, current: &Buffer, new_size: usize) {
        self.redo.clear();
        // Bound retained clipboard / pasted content as well as the entry count.
        if current.text.len().max(new_size) > 64 * 1024 {
            self.undo.clear();
            return;
        }
        if self.undo.len() == 64 {
            self.undo.remove(0);
        }
        self.undo.push(current.clone());
    }

    fn restore(&mut self, current: &mut Buffer, redo: bool) -> bool {
        let (src, dst) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(next) = src.pop() else { return false };
        dst.push(std::mem::replace(current, next));
        true
    }
}

type TextInputCallback = Box<dyn Fn(&str, &mut Window, &mut Context<TextInput>)>;

pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: Buffer,
    history: History,
    composition: String,
    limit: Option<usize>,
    placeholder: SharedString,
    masked: bool,
    address: bool,
    embedded: bool,
    connected: Option<String>,
    dragging: bool,
    layout: Option<(ShapedLine, Pixels)>,
    on_submit: Option<TextInputCallback>,
    on_change: Option<TextInputCallback>,
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: Buffer::default(),
            history: History::default(),
            composition: String::new(),
            limit: None,
            placeholder: placeholder.into(),
            masked: false,
            address: false,
            embedded: false,
            connected: None,
            dragging: false,
            layout: None,
            on_submit: None,
            on_change: None,
        }
    }

    pub fn search(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    pub fn composing(&self) -> bool {
        !self.composition.is_empty()
    }

    /// Used when the input shares a single frame with a control, e.g. search or connect.
    pub fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    pub fn address(mut self) -> Self {
        self.address = true;
        self
    }

    pub fn connected(&mut self, uri: Option<String>, cx: &mut Context<Self>) {
        self.connected = uri;
        self.clear(cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer = Buffer::default();
        self.history = History::default();
        self.composition.clear();
        self.dragging = false;
        self.layout = None;
        cx.notify();
    }

    /// Synchronize a linked control without moving keyboard focus to this field.
    pub fn replace_value(&mut self, value: String, cx: &mut Context<Self>) {
        self.clear(cx);
        self.buffer.text = value;
        self.buffer.move_to(self.buffer.text.len(), false);
    }

    pub fn focus_and_select(
        &mut self,
        value: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(value) = value {
            self.clear(cx);
            self.buffer.text.push_str(value);
        }
        self.buffer.select_all();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn with_value(mut self, val: impl Into<String>) -> Self {
        self.buffer.text = val.into();
        self.buffer.move_to(self.buffer.text.len(), false);
        self
    }

    pub fn on_submit(
        mut self,
        f: impl Fn(&str, &mut Window, &mut Context<Self>) + 'static,
    ) -> Self {
        self.on_submit = Some(Box::new(f));
        self
    }

    pub fn on_change(
        mut self,
        f: impl Fn(&str, &mut Window, &mut Context<Self>) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn value(&self) -> &str {
        &self.buffer.text
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_change.take() {
            cb(self.value(), window, cx);
            self.on_change = Some(cb);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace(&mut self, range: Range<usize>, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        if !self.masked {
            self.history.record(
                &self.buffer,
                self.buffer.text.len() - range.len() + text.len(),
            );
        }
        self.buffer.replace(range, text);
        self.changed(w, cx);
    }

    fn insert_str(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let range = self.buffer.selection();
        let mut clean = text.replace(char::is_control, "");
        if let Some(limit) = self.limit {
            let retained = self.value()[..range.start].chars().count()
                + self.value()[range.end..].chars().count();
            let mut remaining = limit.saturating_sub(retained);
            if let Some((offset, _)) = clean.grapheme_indices(true).find(|(_, cluster)| {
                let count = cluster.chars().count();
                if count > remaining {
                    return true;
                }
                remaining -= count;
                false
            }) {
                clean.truncate(offset);
            }
        }
        if !clean.is_empty() {
            self.replace(range, &clean, w, cx);
        }
    }

    fn copy(&mut self, cut: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        let range = self.buffer.selection();
        let text = if !range.is_empty() {
            self.value()[range.clone()].to_owned()
        } else if !cut && self.address {
            let Some(text) = copy_source(self.value(), self.connected.as_deref(), true) else {
                return;
            };
            text
        } else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            self.replace(range, "", w, cx);
        }
    }

    fn undo(&mut self, redo: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.history.restore(&mut self.buffer, redo) {
            self.changed(w, cx);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composing() {
            // The input method gets first choice of candidate and navigation keys.
            // Do not let the surrounding form interpret them as submit or cancel.
            if matches!(event.keystroke.key.as_str(), "enter" | "escape" | "tab") {
                cx.stop_propagation();
            }
            return;
        }
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let key = ks.key.as_str();
        let edit = editing_shortcut(ks);
        match key {
            "a" if edit => self.buffer.select_all(),
            "c" | "x" if edit => self.copy(key == "x", window, cx),
            "z" if edit => self.undo(m.shift, window, cx),
            "v" if edit => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert_str(&text, window, cx);
                }
            }
            "enter" => {
                let Some(cb) = self.on_submit.take() else {
                    return;
                };
                cb(self.value(), window, cx);
                self.on_submit = Some(cb);
            }
            "backspace" | "delete" => {
                let mut range = self.buffer.selection();
                if range.is_empty() {
                    let next = self.buffer.neighbor(key == "delete", m);
                    range = self.buffer.caret.min(next)..self.buffer.caret.max(next);
                }
                self.replace(range, "", window, cx);
            }
            "left" | "right" => self.buffer.horizontal(key == "right", m),
            "home" => self.buffer.move_to(0, m.shift),
            "end" => self.buffer.move_to(self.buffer.text.len(), m.shift),
            _ => return, // Printable text is committed once through EntityInputHandler.
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
        cx.stop_propagation();
        window.prevent_default();
    }

    fn index_at(&self, x: Pixels) -> usize {
        let Some((line, left)) = &self.layout else {
            return self.buffer.caret;
        };
        let index = line.closest_index_for_x(x - *left);
        if self.masked {
            self.value()
                .grapheme_indices(true)
                .nth(index / '•'.len_utf8())
                .map_or(self.value().len(), |(offset, _)| offset)
        } else if index >= self.value().len() {
            self.value().len()
        } else {
            self.value()
                .grapheme_indices(true)
                .take_while(|(offset, _)| *offset <= index)
                .last()
                .map_or(0, |(offset, _)| offset)
        }
    }
}

// Only marked text is exposed to the platform. Committed text is inserted
// through the same selection/caret path used by paste.
impl gpui::EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.composition.encode_utf16().collect();
        let text = String::from_utf16(units.get(range.clone())?).ok()?;
        *actual = Some(range);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        let end = self.composition.encode_utf16().count();
        Some(gpui::UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing()
            .then(|| 0..self.composition.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composition.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unmark_text(w, cx);
        if !text.is_empty() && !text.chars().any(char::is_control) {
            self.insert_str(text, w, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition = text.replace(char::is_control, "");
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let mut text = self.buffer.text.clone();
        let mut caret = self.buffer.caret;
        let mut selected = self.buffer.selection();
        if self.composing() {
            caret = selected.start + self.composition.len();
            text.replace_range(selected, &self.composition);
            selected = caret..caret;
        }
        if self.masked {
            let offset = |index| text[..index].graphemes(true).count() * '•'.len_utf8();
            caret = offset(caret);
            selected = offset(selected.start)..offset(selected.end);
            text = "•".repeat(text.graphemes(true).count());
        }
        let display_text = if !text.is_empty() {
            Some(text)
        } else if !focused {
            self.connected.clone()
        } else {
            None
        };

        let address = display_text.as_deref().unwrap_or_default();
        let (tag, color) = if self.address && crate::browser_state::is_path_address(address) {
            (crate::i18n::tr("路径"), theme::accent_cyan())
        } else if address.starts_with("s3:") || address.starts_with("s3+") {
            ("S3", theme::accent_cyan())
        } else if address.starts_with("ftp:") {
            ("FTP", theme::accent_amber())
        } else if address.starts_with("ftps:") || address.starts_with("ftps-implicit:") {
            ("FTPS", theme::accent_green())
        } else if address.starts_with("rclone:") {
            ("rclone", theme::badge_link())
        } else if address.starts_with("ssh:") {
            ("SSH", theme::badge_link())
        } else {
            ("SFTP", theme::badge_dir())
        };
        let placeholder = display_text.is_none();
        let text = display_text.unwrap_or_else(|| crate::i18n::tr(&self.placeholder).to_owned());
        let text = text.replace(['\r', '\n'], " ");
        let entity = cx.entity();
        let font_size = px(if self.address && self.connected.is_none() {
            14.
        } else {
            13.
        });
        div()
            .id(("text-input", cx.entity_id()))
            .key_context("OreoTextInput")
            .role(if self.masked {
                gpui::Role::PasswordInput
            } else if self.limit.is_some() {
                gpui::Role::SearchInput
            } else {
                gpui::Role::TextInput
            })
            .aria_label(crate::i18n::tr(&self.placeholder).to_owned())
            .when(!self.masked && !placeholder, |d| d.aria_value(text.clone()))
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if this.composing() {
                        return;
                    }
                    if !this.focus_handle.is_focused(window)
                        && this.value().is_empty()
                        && let Some(uri) = this.connected.clone()
                    {
                        this.focus_and_select(Some(&uri), window, cx);
                    } else {
                        window.focus(&this.focus_handle, cx);
                        let index = this.index_at(event.position.x);
                        if event.click_count >= 3 {
                            this.buffer.select_all();
                        } else if event.click_count == 2 {
                            if let Some((start, part)) = this
                                .value()
                                .split_word_bound_indices()
                                .find(|(start, part)| index < start + part.len())
                            {
                                let end = start + part.len();
                                this.buffer.move_to(start, false);
                                this.buffer.move_to(end, true);
                            }
                        } else {
                            this.buffer.move_to(index, event.modifiers.shift);
                            this.dragging = true;
                        }
                    }
                    window.notify_text_selection_changed(&this.focus_handle);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, w, cx| {
                if this.dragging && event.pressed_button == Some(gpui::MouseButton::Left) {
                    this.buffer.move_to(this.index_at(event.position.x), true);
                    w.notify_text_selection_changed(&this.focus_handle);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .when(!self.masked && !self.composing(), |d| {
                d.when(!selected.is_empty(), |d| {
                    d.on_action(cx.listener(|s, _: &Cut, w, cx| s.copy(true, w, cx)))
                })
                .when(!self.history.undo.is_empty(), |d| {
                    d.on_action(cx.listener(|s, _: &Undo, w, cx| s.undo(false, w, cx)))
                })
                .when(!self.history.redo.is_empty(), |d| {
                    d.on_action(cx.listener(|s, _: &Redo, w, cx| s.undo(true, w, cx)))
                })
            })
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .items_center()
            .min_w_0()
            .when(self.embedded, |d| {
                d.h(px(if self.address && self.connected.is_none() {
                    32.
                } else {
                    24.
                }))
            })
            .when(!self.embedded, |d| {
                d.h(px(32.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(theme::bg_base())
                    .border_1()
                    .border_color(if focused {
                        theme::accent_cyan()
                    } else {
                        theme::border()
                    })
                    .when(!focused, |d| {
                        d.hover(|s| s.border_color(theme::border_glow()))
                    })
            })
            .text_size(font_size)
            .cursor_text()
            .overflow_hidden()
            .when(self.address && !placeholder, |d| {
                d.font_family(theme::mono_font()).gap(px(8.)).child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(color)
                        .bg(theme::bg_elevated())
                        .px(px(5.))
                        .rounded(px(4.))
                        .child(tag),
                )
            })
            .child(
                div().flex_1().min_w_0().h_full().overflow_hidden().child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, w, cx| {
                            let layout = InputLine {
                                text,
                                caret,
                                selected,
                                focused,
                                placeholder,
                                font_size,
                            }
                            .paint(bounds, w, cx);
                            entity.update(cx, |input, cx| {
                                if focused {
                                    w.handle_input(
                                        &input.focus_handle,
                                        gpui::ElementInputHandler::new(
                                            Bounds::new(
                                                point(
                                                    layout.1 + layout.0.x_for_index(caret),
                                                    bounds.top(),
                                                ),
                                                size(px(1.), bounds.size.height),
                                            ),
                                            cx.entity(),
                                        ),
                                        cx,
                                    );
                                }
                                input.layout = Some(layout);
                            });
                        },
                    )
                    .size_full(),
                ),
            )
    }
}

pub(crate) struct InputLine {
    pub text: String,
    pub caret: usize,
    pub selected: Range<usize>,
    pub focused: bool,
    pub placeholder: bool,
    pub font_size: Pixels,
}

impl InputLine {
    pub fn paint(
        self,
        bounds: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut gpui::App,
    ) -> (ShapedLine, Pixels) {
        let Self {
            text,
            caret,
            selected,
            focused,
            placeholder,
            font_size,
        } = self;
        let mut run = w.text_style().to_run(text.len());
        run.color = if placeholder {
            theme::text_muted()
        } else {
            theme::text_primary()
        }
        .into();
        let line = w
            .text_system()
            .shape_line(text.into(), font_size, &[run], None);
        let x = line.x_for_index(caret);
        // Keep the insertion point visible even in long paths and masked keys.
        let scroll = if focused {
            (x + px(3.) - bounds.size.width).max(px(0.))
        } else {
            px(0.)
        };
        let origin = bounds.origin - point(scroll, px(0.));
        if focused && !selected.is_empty() {
            let start = line.x_for_index(selected.start);
            let end = line.x_for_index(selected.end);
            w.paint_quad(fill(
                Bounds::new(
                    origin + point(start.min(end), px(0.)),
                    size((end - start).abs(), bounds.size.height),
                ),
                theme::bg_selected(),
            ));
        }
        let _ = line.paint(origin, bounds.size.height, TextAlign::Left, None, w, cx);
        if focused && selected.is_empty() {
            let pos = point(origin.x + x, bounds.center().y - px(8.));
            w.paint_quad(fill(
                Bounds::new(pos, size(px(1.5), px(16.))),
                theme::accent_cyan(),
            ));
        }
        (line, origin.x)
    }
}

fn copy_source(value: &str, connected: Option<&str>, address: bool) -> Option<String> {
    if !value.is_empty() {
        Some(value.to_owned())
    } else if address {
        connected.map(str::to_owned)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_clipboard_and_edit_commands_stay_in_the_field() {
        for key in [
            "cmd-a",
            "cmd-v",
            "cmd-c",
            "cmd-x",
            "cmd-z",
            "cmd-shift-z",
            "cmd-left",
            "cmd-shift-right",
            "ctrl-v",
        ] {
            assert!(
                editing_shortcut(&gpui::Keystroke::parse(key).unwrap()),
                "{key}"
            );
        }
        for key in [
            "cmd-f",
            "cmd-j",
            "cmd-t",
            "cmd-alt-i",
            "ctrl-cmd-z",
            "ctrl-cmd-x",
            "ctrl-cmd-v",
        ] {
            assert!(
                !editing_shortcut(&gpui::Keystroke::parse(key).unwrap()),
                "{key}"
            );
        }
        let mut field = Buffer::default();
        field.replace(0..0, "abc");
        field.select_all();
        field.replace(field.selection(), "UX_MARK_42");
        assert_eq!(field.text, "UX_MARK_42");
        assert_eq!(field.selection(), 10..10);
    }

    #[test]
    fn partial_replacement_restores_selection_on_undo() {
        let mut field = Buffer::default();
        field.replace(0..0, "/项目/日报/2026");
        field.move_to("/项目/日报".len(), false);
        let shift = gpui::Modifiers {
            shift: true,
            ..Default::default()
        };
        field.horizontal(false, shift);
        field.horizontal(false, shift);
        assert_eq!(&field.text[field.selection()], "日报");
        let mut history = History::default();
        history.record(&field, field.text.len());
        field.replace(field.selection(), "周报");
        assert_eq!(field.text, "/项目/周报/2026");
        assert!(history.restore(&mut field, false));
        assert_eq!(&field.text[field.selection()], "日报");
        assert!(field.anchor > field.caret);
        assert!(history.restore(&mut field, true));
        assert_eq!(field.text, "/项目/周报/2026");
        assert!(history.restore(&mut field, false));
        history.record(&field, field.text.len());
        field.replace(field.selection(), "月报");
        assert!(!history.restore(&mut field, true));
    }

    #[test]
    fn movement_and_deletion_preserve_graphemes_and_word_boundaries() {
        let mut field = Buffer::default();
        field.replace(0..0, "e\u{301}👩🏽‍💻");
        let plain = gpui::Modifiers::default();
        field.horizontal(false, plain);
        assert_eq!(&field.text[field.caret..], "👩🏽‍💻");
        field.horizontal(false, plain);
        assert_eq!(field.caret, 0);
        field.replace(0..field.neighbor(true, plain), "");
        assert_eq!(field.text, "👩🏽‍💻");
        field.replace(0..field.text.len(), "/srv/atlas/logs");
        let option = gpui::Modifiers {
            alt: true,
            ..Default::default()
        };
        field.horizontal(false, option);
        assert_eq!(field.caret, "/srv/atlas/".len());
        field.horizontal(false, option);
        assert_eq!(field.caret, "/srv/".len());
        field.horizontal(true, option);
        assert_eq!(field.caret, "/srv/atlas".len());
    }

    #[test]
    fn address_copy_falls_back_to_connected_uri() {
        assert_eq!(
            copy_source("", Some("sftp://u@host:22/tmp"), true).as_deref(),
            Some("sftp://u@host:22/tmp")
        );
        assert_eq!(
            copy_source("s3://bucket", Some("sftp://u@host:22/tmp"), true).as_deref(),
            Some("s3://bucket")
        );
        assert_eq!(copy_source("", Some("sftp://u@host:22/tmp"), false), None);
    }
}
