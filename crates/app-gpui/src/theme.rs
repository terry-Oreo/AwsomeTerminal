use gpui::{Hsla, Rgba, rgb, rgba};
use std::sync::OnceLock;

static MONO_FONT: OnceLock<String> = OnceLock::new();

pub const PREFERRED_MONO_FONTS: [&str; 5] = [
    "JetBrains Mono",
    "MesloLGS NF",
    "MesloLGS Nerd Font",
    "SF Mono",
    "Menlo",
];

pub fn preferred_mono_font(installed: &[String]) -> String {
    for candidate in PREFERRED_MONO_FONTS {
        if installed.iter().any(|name| name == candidate) {
            return candidate.to_owned();
        }
    }
    "Menlo".to_owned()
}

pub fn init_mono_font(installed: &[String]) {
    let _ = MONO_FONT.set(preferred_mono_font(installed));
}

pub fn mono_font() -> &'static str {
    MONO_FONT.get().map(String::as_str).unwrap_or("Menlo")
}

pub fn bg_base() -> Rgba {
    rgb(0x0b0f17)
}

pub fn bg_sidebar() -> Rgba {
    rgb(0x0f1623)
}

pub fn bg_surface() -> Rgba {
    rgb(0x131c2b)
}

pub fn bg_elevated() -> Rgba {
    rgb(0x1a2538)
}

pub fn bg_hover() -> Rgba {
    rgb(0x213048)
}

pub fn bg_selected() -> Hsla {
    rgba(0x22d3ee24).into()
}

pub fn border() -> Rgba {
    rgb(0x1f2b3e)
}

pub fn border_strong() -> Rgba {
    rgb(0x2e405c)
}

pub fn text_primary() -> Rgba {
    rgb(0xe6f1ff)
}

pub fn text_secondary() -> Rgba {
    rgb(0x94a3b8)
}

pub fn text_muted() -> Rgba {
    rgb(0x5b6b82)
}

pub fn accent_blue() -> Rgba {
    rgb(0x3b82f6)
}

pub fn accent_green() -> Rgba {
    rgb(0x10b981)
}

pub fn accent_amber() -> Rgba {
    rgb(0xf59e0b)
}

pub fn accent_red() -> Rgba {
    rgb(0xef4444)
}

pub fn badge_dir() -> Rgba {
    rgb(0x38bdf8)
}

pub fn badge_link() -> Rgba {
    rgb(0xa78bfa)
}

pub fn modal_backdrop() -> Hsla {
    rgba(0x05080fb8).into()
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    format!("{val:.1} {}", UNITS[idx])
}

pub fn format_speed(bps: f64) -> String {
    if bps < 1024.0 {
        format!("{bps:.0} B/s")
    } else if bps < 1024.0 * 1024.0 {
        format!("{:.1} KiB/s", bps / 1024.0)
    } else {
        format!("{:.2} MiB/s", bps / (1024.0 * 1024.0))
    }
}

pub fn accent_cyan() -> Rgba {
    rgb(0x22d3ee)
}
pub fn border_glow() -> Rgba {
    rgba(0x22d3ee8c)
}
pub fn gradient() -> gpui::Background {
    gpui::linear_gradient(
        90.,
        gpui::linear_color_stop(accent_cyan(), 0.),
        gpui::linear_color_stop(accent_blue(), 1.),
    )
}
pub fn dot(active: bool) -> gpui::Div {
    use gpui::{div, prelude::*, px};
    div()
        .size(px(7.))
        .rounded_full()
        .bg(if active { accent_green() } else { text_muted() })
}

pub fn kbd_chip(label: impl Into<gpui::SharedString>) -> gpui::Div {
    use gpui::{FontWeight, div, prelude::*, px};
    div()
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .bg(bg_elevated())
        .rounded(px(4.))
        .border_1()
        .border_color(border_strong())
        .text_color(text_primary())
        .child(label.into())
}

pub fn ghost_danger_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl gpui::IntoElement {
    use gpui::{MouseButton, div, prelude::*, px};
    div()
        .id(id)
        .flex_none()
        .size(px(22.))
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .text_color(text_muted())
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0xef444426)).text_color(accent_red()))
        .active(|s| s.bg(rgba(0xef44443d)).text_color(accent_red()))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}
