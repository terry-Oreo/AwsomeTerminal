use crate::theme;
use gpui::{Bounds, Pixels, ShapedLine, TextAlign, canvas, fill, point, size};
use gpui::{
    ClipboardItem, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, Styled, Window, div, prelude::FluentBuilder, px,
};

type TextInputCallback = Box<dyn Fn(&str, &mut Window, &mut Context<TextInput>)>;

pub struct TextInput {
    focus_handle: FocusHandle,
    value: String,
    cursor: usize,
    placeholder: SharedString,
    masked: bool,
    address: bool,
    connected: Option<String>,
    selected_all: bool,
    layout: Option<(ShapedLine, Pixels)>,
    on_submit: Option<TextInputCallback>,
    on_change: Option<TextInputCallback>,
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            value: String::new(),
            cursor: 0,
            placeholder: placeholder.into(),
            masked: false,
            address: false,
            connected: None,
            selected_all: false,
            layout: None,
            on_submit: None,
            on_change: None,
        }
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
        self.value.clear();
        self.cursor = 0;
        self.selected_all = false;
        cx.notify();
    }

    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn with_value(mut self, val: impl Into<String>) -> Self {
        self.value = val.into();
        self.cursor = self.value.len();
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
        &self.value
    }

    fn insert_str(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_all {
            self.value.clear();
            self.cursor = 0;
            self.selected_all = false;
        }
        self.value.insert_str(self.cursor, text);
        self.cursor += text.len();
        if let Some(cb) = self.on_change.take() {
            cb(&self.value, window, cx);
            self.on_change = Some(cb);
        }
        cx.notify();
    }

    fn materialize_connected(&mut self, select_all: bool) {
        if self.address
            && self.value.is_empty()
            && let Some(uri) = self.connected.clone()
        {
            self.value = uri;
            self.cursor = self.value.len();
            self.selected_all = select_all;
        }
    }

    fn copy_text(&self) -> Option<String> {
        if self.masked {
            return None;
        }
        copy_source(&self.value, self.connected.as_deref(), self.address)
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control {
            match ks.key.as_str() {
                "a" => {
                    self.materialize_connected(true);
                    self.selected_all = true;
                    cx.notify();
                    return;
                }
                "c" => {
                    if let Some(text) = self.copy_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    return;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(txt) = item.text()
                    {
                        let clean = txt.replace(['\r', '\n'], "");
                        self.insert_str(&clean, window, cx);
                    }
                    return;
                }
                _ => {}
            }
        }

        match ks.key.as_str() {
            "enter" => {
                if let Some(cb) = self.on_submit.take() {
                    cb(&self.value, window, cx);
                    self.on_submit = Some(cb);
                }
                return;
            }
            "backspace" => {
                self.materialize_connected(false);
                if self.selected_all {
                    self.value.clear();
                    self.cursor = 0;
                    self.selected_all = false;
                } else if self.cursor > 0 {
                    let prev = prev_char_boundary(&self.value, self.cursor);
                    self.value.replace_range(prev..self.cursor, "");
                    self.cursor = prev;
                }
                if let Some(cb) = self.on_change.take() {
                    cb(&self.value, window, cx);
                    self.on_change = Some(cb);
                }
                cx.notify();
                return;
            }
            "delete" => {
                self.materialize_connected(false);
                if self.selected_all {
                    self.value.clear();
                    self.cursor = 0;
                    self.selected_all = false;
                } else if self.cursor < self.value.len() {
                    let next = next_char_boundary(&self.value, self.cursor);
                    self.value.replace_range(self.cursor..next, "");
                }
                if let Some(cb) = self.on_change.take() {
                    cb(&self.value, window, cx);
                    self.on_change = Some(cb);
                }
                cx.notify();
                return;
            }
            "left" => {
                self.materialize_connected(false);
                self.selected_all = false;
                if self.cursor > 0 {
                    self.cursor = prev_char_boundary(&self.value, self.cursor);
                    cx.notify();
                }
                return;
            }
            "right" => {
                self.materialize_connected(false);
                self.selected_all = false;
                if self.cursor < self.value.len() {
                    self.cursor = next_char_boundary(&self.value, self.cursor);
                    cx.notify();
                }
                return;
            }
            "home" => {
                self.materialize_connected(false);
                self.selected_all = false;
                self.cursor = 0;
                cx.notify();
                return;
            }
            "end" => {
                self.materialize_connected(false);
                self.selected_all = false;
                self.cursor = self.value.len();
                cx.notify();
                return;
            }
            _ => {}
        }

        if !ks.modifiers.platform && !ks.modifiers.control {
            if let Some(ch) = &ks.key_char
                && !ch.chars().any(|c| c.is_control())
            {
                self.insert_str(ch, window, cx);
                return;
            }
            if ks.key == "space" {
                self.insert_str(" ", window, cx);
            } else if ks.key.chars().count() == 1 && !ks.key.chars().any(|c| c.is_control()) {
                let txt = if ks.modifiers.shift {
                    ks.key.to_uppercase()
                } else {
                    ks.key.clone()
                };
                self.insert_str(&txt, window, cx);
            }
        }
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
        let display_text = if self.value.is_empty() {
            self.connected.clone()
        } else if self.masked {
            Some("•".repeat(self.value.chars().count()))
        } else {
            Some(self.value.clone())
        };

        let address = display_text.as_deref().unwrap_or_default();
        let (tag, color) = if address.starts_with("s3:") || address.starts_with("s3+") {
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
        let selected = focused && self.selected_all && !self.value.is_empty();
        let caret = if self.masked {
            self.value[..self.cursor].chars().count() * '•'.len_utf8()
        } else {
            self.cursor
        };
        let entity = cx.entity();
        let font_size = if self.address { px(12.) } else { px(13.) };
        div()
            .id(("text-input", cx.entity_id()))
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.address && this.value.is_empty() && this.connected.is_some() {
                        this.materialize_connected(true);
                    } else {
                        this.selected_all = false;
                        if let Some((line, left)) = &this.layout {
                            let index = line.closest_index_for_x(event.position.x - *left);
                            this.cursor = if this.masked {
                                this.value
                                    .char_indices()
                                    .nth(index / '•'.len_utf8())
                                    .map_or(this.value.len(), |(i, _)| i)
                            } else {
                                this.value.floor_char_boundary(index)
                            };
                        }
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .items_center()
            .h(px(32.))
            .min_w_0()
            .px(px(10.))
            .rounded(px(7.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(if focused {
                theme::accent_cyan()
            } else {
                theme::border_strong()
            })
            .when(!focused, |d| {
                d.hover(|s| s.border_color(theme::border_glow()))
            })
            .text_size(px(12.5))
            .cursor_text()
            .overflow_hidden()
            .when(self.address, |d| {
                d.font_family(theme::mono_font())
                    .text_size(px(12.))
                    .gap(px(8.))
                    .child(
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
                            entity.update(cx, |input, _| input.layout = Some(layout));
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
    pub selected: bool,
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
        let scroll = if focused && !selected {
            (x + px(3.) - bounds.size.width).max(px(0.))
        } else {
            px(0.)
        };
        let origin = bounds.origin - point(scroll, px(0.));
        if selected {
            w.paint_quad(fill(
                Bounds::new(origin, size(line.width, bounds.size.height)),
                theme::bg_selected(),
            ));
        }
        let _ = line.paint(origin, bounds.size.height, TextAlign::Left, None, w, cx);
        if focused && !selected {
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

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.saturating_sub(1);
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = (idx + 1).min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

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
