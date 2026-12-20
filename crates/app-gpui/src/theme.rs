use gpui::{Hsla, Rgba, rgb, rgba};
use std::{cell::Cell, sync::OnceLock};

static MONO_FONT: OnceLock<String> = OnceLock::new();

pub const PREFERRED_MONO_FONTS: [&str; 6] = [
    "Hack Nerd Font Mono",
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

// The first four indices are persisted in terminal.json and must stay stable.
pub const ITERM: usize = 4;
pub struct Scheme {
    pub name: &'static str,
    pub base: u32,
    pub foreground: u32,
    pub ansi: [u32; 16],
    pub cursor: u32,
    pub cursor_text: u32,
    pub selection: u32,
    pub selected_text: u32,
    pub link: u32,
    pub bright_bold: bool,
    pub accent: u32,
    surface: u32,
    elevated: u32,
    secondary: u32,
    muted: u32,
    light: bool,
}

const OBSIDIAN: Scheme = Scheme {
    name: "曜石",
    base: 0x0b0f17,
    foreground: 0xe6f1ff,
    ansi: [
        0x232938, 0xff768b, 0x87dc9c, 0xfacb83, 0x80b5ff, 0xc49aff, 0x67dada, 0xd8dee9, 0x737d94,
        0xff9aa7, 0xa4efad, 0xffde99, 0x9ecaff, 0xd7b6ff, 0x92e9e7, 0xffffff,
    ],
    cursor: 0x22d3ee,
    cursor_text: 0x0b0f17,
    selection: 0x355580,
    selected_text: 0xffffff,
    link: 0x22d3ee,
    bright_bold: false,
    accent: 0x22d3ee,
    surface: 0x131c2b,
    elevated: 0x1a2538,
    secondary: 0xaebed3,
    muted: 0x879bb6,
    light: false,
};

pub static SCHEMES: [Scheme; 5] = [
    OBSIDIAN,
    Scheme {
        name: "深海",
        base: 0x061c2c,
        foreground: 0xc7f5ff,
        cursor: 0x2dd4bf,
        cursor_text: 0x061c2c,
        selection: 0x155866,
        link: 0x2dd4bf,
        accent: 0x2dd4bf,
        surface: 0x0d2b3b,
        elevated: 0x153747,
        secondary: 0xa2cdd4,
        muted: 0x84adb9,
        ..OBSIDIAN
    },
    Scheme {
        name: "暖夜",
        base: 0x211a20,
        foreground: 0xffe2b9,
        ansi: [
            0x19141a, 0xff776d, 0xb8cf76, 0xffc675, 0x84b6d8, 0xe0a0cf, 0x71d4c0, 0xeadbc2,
            0xa28878, 0xff9c95, 0xd5e88a, 0xffd997, 0x9fcbe7, 0xf2b2e0, 0x8aedda, 0xfff2db,
        ],
        cursor: 0xffb86c,
        cursor_text: 0x211a20,
        selection: 0x734435,
        link: 0xffb86c,
        accent: 0xffb86c,
        surface: 0x30252a,
        elevated: 0x403037,
        secondary: 0xdec1af,
        muted: 0xbc9e98,
        ..OBSIDIAN
    },
    Scheme {
        name: "纸白",
        base: 0xf1f4fa,
        foreground: 0x182339,
        ansi: [
            0x202124, 0xb91c1c, 0x047857, 0x914b12, 0x185bc4, 0x782faf, 0x007483, 0x606770,
            0x505866, 0xda3838, 0x078a58, 0x9c6600, 0x265eff, 0x9327cc, 0x008798, 0x454759,
        ],
        cursor: 0x1565cb,
        cursor_text: 0xffffff,
        selection: 0xbad7ff,
        selected_text: 0x10254c,
        link: 0x1565cb,
        accent: 0x1059b6,
        surface: 0xfafcff,
        elevated: 0xffffff,
        secondary: 0x43546e,
        muted: 0x586a83,
        light: true,
        ..OBSIDIAN
    },
    // Only the active sRGB appearance from iTerm2 Default.json is bundled.
    Scheme {
        name: "iTerm2",
        base: 0x15191f,
        foreground: 0xdcdcdc,
        ansi: [
            0x14191e, 0xb43c2a, 0x00c200, 0xc7c400, 0x2744c7, 0xc040be, 0x00c5c7, 0xc7c7c7,
            0x686868, 0xdd7975, 0x58e790, 0xece100, 0xa7abf2, 0xe17ee1, 0x60fdff, 0xffffff,
        ],
        cursor: 0xffffff,
        cursor_text: 0,
        selection: 0xb3d7ff,
        selected_text: 0,
        link: 0x328eee,
        bright_bold: true,
        accent: 0x63ddea,
        surface: 0x1d232c,
        elevated: 0x252e39,
        secondary: 0xb1c0d1,
        muted: 0x91a1b5,
        light: false,
    },
];

pub fn scheme(index: usize) -> &'static Scheme {
    SCHEMES.get(index).unwrap_or(&SCHEMES[ITERM])
}

// GPUI renders the workspace, its child entities and the settings window on the
// UI thread. Terminal cells always resolve against their own tab's Look.
thread_local! {
    static ACTIVE: Cell<&'static Scheme> = const { Cell::new(&SCHEMES[ITERM]) };
}
pub fn activate(index: usize) {
    ACTIVE.set(scheme(index));
}
fn active() -> &'static Scheme {
    ACTIVE.get()
}

pub fn tint(color: Rgba, a: f32) -> Rgba {
    Rgba { a, ..color }
}
fn mix(a: Rgba, b: Rgba, weight: f32) -> Rgba {
    let blend = |x: f32, y: f32| x + (y - x) * weight;
    Rgba {
        r: blend(a.r, b.r),
        g: blend(a.g, b.g),
        b: blend(a.b, b.b),
        a: 1.,
    }
}
pub fn bg_base() -> Rgba {
    rgb(active().base)
}
pub fn bg_sidebar() -> Rgba {
    mix(bg_base(), bg_surface(), 0.58)
}
pub fn bg_surface() -> Rgba {
    rgb(active().surface)
}
pub fn bg_elevated() -> Rgba {
    rgb(active().elevated)
}
pub fn bg_hover() -> Rgba {
    mix(bg_elevated(), accent_cyan(), 0.10)
}
pub fn bg_selected() -> Hsla {
    tint(accent_cyan(), 0.13).into()
}
pub fn border() -> Rgba {
    mix(bg_surface(), text_primary(), 0.13)
}
pub fn border_strong() -> Rgba {
    mix(bg_surface(), text_primary(), 0.24)
}
pub fn text_primary() -> Rgba {
    rgb(active().foreground)
}
pub fn text_secondary() -> Rgba {
    rgb(active().secondary)
}
pub fn text_muted() -> Rgba {
    rgb(active().muted)
}
pub fn accent_cyan() -> Rgba {
    rgb(active().accent)
}
pub fn border_glow() -> Rgba {
    tint(accent_cyan(), 0.62)
}
pub fn accent_blue() -> Rgba {
    rgb(if active().light { 0x1758be } else { 0x83b6ff })
}
pub fn accent_green() -> Rgba {
    rgb(if active().light { 0x04684c } else { 0x59deab })
}
pub fn accent_amber() -> Rgba {
    rgb(if active().light { 0x934c08 } else { 0xffbc64 })
}
pub fn accent_red() -> Rgba {
    rgb(if active().light { 0xbc2541 } else { 0xff818d })
}
pub fn badge_dir() -> Rgba {
    rgb(if active().light { 0x126298 } else { 0x71c9ff })
}
pub fn badge_link() -> Rgba {
    rgb(if active().light { 0x7240af } else { 0xc4a7ff })
}
pub fn modal_backdrop() -> Hsla {
    rgba(if active().light {
        0x13264352
    } else {
        0x030810ad
    })
    .into()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let luma = |c: Rgba| {
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        };
        let (a, b) = (luma(a), luma(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn ui_text_is_legible_across_profiles() {
        for (i, colors) in SCHEMES.iter().enumerate() {
            activate(i);
            assert_eq!(bg_base(), rgb(colors.base));
            for surface in [bg_base(), bg_surface(), bg_elevated()] {
                for text in [
                    text_primary(),
                    text_secondary(),
                    text_muted(),
                    accent_cyan(),
                    accent_red(),
                    accent_amber(),
                    accent_green(),
                    accent_blue(),
                    badge_link(),
                ] {
                    assert!(
                        contrast(text, surface) >= 4.5,
                        "{} {text:?} on {surface:?}",
                        colors.name
                    );
                }
            }
            assert!(contrast(rgb(colors.selected_text), rgb(colors.selection)) >= 4.5);
        }
        activate(ITERM);
    }

    #[test]
    fn file_sizes_keep_binary_units() {
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MiB");
    }
}
