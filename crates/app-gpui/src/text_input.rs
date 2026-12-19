use crate::theme;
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
        } else if address.starts_with("ssh:") {
            ("SSH", theme::badge_link())
        } else {
            ("SFTP", theme::badge_dir())
        };
        div()
            .id(("text-input", cx.entity_id()))
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.address && this.value.is_empty() && this.connected.is_some() {
                        this.materialize_connected(true);
                    } else {
                        this.selected_all = false;
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .items_center()
            .h(px(if self.address { 32. } else { 28. }))
            .px(px(10.))
            .rounded(px(6.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(if focused {
                theme::border_glow()
            } else {
                theme::border()
            })
            .text_size(px(12.5))
            .cursor_text()
            .overflow_hidden()
            .when(self.address, |d| {
                d.font_family(theme::mono_font()).text_size(px(12.)).gap(px(8.)).child(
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
            .child(match display_text {
                Some(txt) => {
                    let mut el = div()
                        .whitespace_nowrap()
                        .text_color(theme::text_primary())
                        .child(txt);
                    if self.selected_all {
                        el = el.bg(theme::bg_selected());
                    }
                    el
                }
                None => div()
                    .truncate()
                    .text_color(theme::text_muted())
                    .child(crate::i18n::tr(&self.placeholder).to_owned()),
            })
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
