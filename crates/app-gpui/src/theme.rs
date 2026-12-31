pub mod custom;
use custom::Slot;
use gpui::{Hsla, Rgba, WindowAppearance, rgb, rgba};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, sync::OnceLock};

static MONO_FONT: OnceLock<String> = OnceLock::new();

pub const PREFERRED_MONO_FONTS: [&str; 8] = [
    "Hack Nerd Font Mono",
    "JetBrains Mono",
    "MesloLGS NF",
    "MesloLGS Nerd Font",
    "SF Mono",
    "Menlo",
    "Cascadia Mono",
    "Consolas",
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

// Preset indices are persisted in terminal.json. Append new palettes in order.
pub const ITERM: usize = 4;
pub const GRAPHITE: usize = 12;
#[derive(Clone, Copy)]
pub struct Scheme {
    pub name: &'static str,
    pub name_en: &'static str,
    pub base: u32,
    pub foreground: u32,
    pub ansi: [u32; 16],
    pub cursor: u32,
    pub cursor_text: u32,
    pub copy_cursor: u32,
    pub copy_text: u32,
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
    name_en: "Obsidian",
    base: 0x0b0f17,
    foreground: 0xe6f1ff,
    ansi: [
        0x232938, 0xff768b, 0x87dc9c, 0xfacb83, 0x80b5ff, 0xc49aff, 0x67dada, 0xd8dee9, 0x737d94,
        0xff9aa7, 0xa4efad, 0xffde99, 0x9ecaff, 0xd7b6ff, 0x92e9e7, 0xffffff,
    ],
    cursor: 0x22d3ee,
    cursor_text: 0x0b0f17,
    copy_cursor: 0xf59e0b,
    copy_text: 0x15191f,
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

pub static SCHEMES: [Scheme; 13] = [
    OBSIDIAN,
    Scheme {
        name: "深海",
        name_en: "Deep Sea",
        base: 0x061c2c,
        foreground: 0xc7f5ff,
        cursor: 0x2dd4bf,
        cursor_text: 0x061c2c,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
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
        name_en: "Warm Night",
        base: 0x211a20,
        foreground: 0xffe2b9,
        ansi: [
            0x19141a, 0xff776d, 0xb8cf76, 0xffc675, 0x84b6d8, 0xe0a0cf, 0x71d4c0, 0xeadbc2,
            0xa28878, 0xff9c95, 0xd5e88a, 0xffd997, 0x9fcbe7, 0xf2b2e0, 0x8aedda, 0xfff2db,
        ],
        cursor: 0xffb86c,
        cursor_text: 0x211a20,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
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
        name_en: "Paper",
        base: 0xf1f4fa,
        foreground: 0x182339,
        ansi: [
            0x202124, 0xb91c1c, 0x047857, 0x914b12, 0x185bc4, 0x782faf, 0x007483, 0x606770,
            0x505866, 0xda3838, 0x078a58, 0x9c6600, 0x265eff, 0x9327cc, 0x008798, 0x454759,
        ],
        cursor: 0x1565cb,
        cursor_text: 0xffffff,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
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
        name: "静夜星河",
        name_en: "Starlit Night",
        base: 0x15191f,
        foreground: 0xdcdcdc,
        ansi: [
            0x14191e, 0xb43c2a, 0x00c200, 0xc7c400, 0x2744c7, 0xc040be, 0x00c5c7, 0xc7c7c7,
            0x686868, 0xdd7975, 0x58e790, 0xece100, 0xa7abf2, 0xe17ee1, 0x60fdff, 0xffffff,
        ],
        cursor: 0xffffff,
        cursor_text: 0,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0xb3d7ff,
        selected_text: 0,
        link: 0x328eee,
        bright_bold: true,
        accent: 0x75dbca,
        surface: 0x1e232a,
        elevated: 0x282e37,
        secondary: 0xc0cad6,
        muted: 0x9ca9b9,
        light: false,
    },
    Scheme {
        name: "松间明月",
        name_en: "Pine Moon",
        base: 0x0b1c1b,
        foreground: 0xe0f0df,
        ansi: [
            0x213735, 0xf6877b, 0x84cf94, 0xead18c, 0x8cbde0, 0xd1a3d9, 0x6cd4bf, 0xcbdbd5,
            0x8ba49b, 0xffab9c, 0xb4eda2, 0xffe9ad, 0xb0dcf8, 0xe9bde5, 0x94f2d7, 0xf7fff1,
        ],
        cursor: 0xffe9ad,
        cursor_text: 0x0b1c1b,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0x25574b,
        selected_text: 0xf7fff1,
        link: 0x8de9c4,
        bright_bold: false,
        accent: 0x8de9c4,
        surface: 0x132a27,
        elevated: 0x1c3934,
        secondary: 0xbcd2c6,
        muted: 0x99b6a8,
        light: false,
    },
    Scheme {
        name: "紫藤夜雨",
        name_en: "Wisteria Rain",
        base: 0x19162b,
        foreground: 0xe9e4ff,
        ansi: [
            0x302a49, 0xff85a1, 0x73d6b4, 0xf3c48f, 0x91aaff, 0xc2a0ff, 0x76d4ec, 0xd2c9ed,
            0x9d93bf, 0xffabc3, 0x9fe8c0, 0xffddae, 0xb5c9ff, 0xe2bfff, 0xa1eeff, 0xfcf6ff,
        ],
        cursor: 0xe2bfff,
        cursor_text: 0x19162b,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0x52417a,
        selected_text: 0xfcf6ff,
        link: 0xb5c9ff,
        bright_bold: false,
        accent: 0xcab1ff,
        surface: 0x241e39,
        elevated: 0x342b4d,
        secondary: 0xc9bcdf,
        muted: 0xb1a2ce,
        light: false,
    },
    Scheme {
        name: "大漠落日",
        name_en: "Desert Dusk",
        base: 0x251c14,
        foreground: 0xf5e6c9,
        ansi: [
            0x403020, 0xff8267, 0xb4ce7a, 0xf8bc60, 0x84b7dc, 0xee9ab7, 0x6ed0ca, 0xead8b8,
            0xb09a7e, 0xffac88, 0xdce598, 0xffdf94, 0xaddbfd, 0xffc0d5, 0xa1f0de, 0xfff7de,
        ],
        cursor: 0xffad77,
        cursor_text: 0x251c14,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0x72442a,
        selected_text: 0xfff7de,
        link: 0xffcd83,
        bright_bold: false,
        accent: 0xffab79,
        surface: 0x31251c,
        elevated: 0x403024,
        secondary: 0xdecbb1,
        muted: 0xc5a88d,
        light: false,
    },
    Scheme {
        name: "竹露清风",
        name_en: "Bamboo Dew",
        base: 0xeff7ed,
        foreground: 0x182f28,
        ansi: [
            0x13261e, 0xa02b37, 0x22653d, 0x81540b, 0x225b9e, 0x784193, 0x11626a, 0x4a6157,
            0x566e63, 0xbf3349, 0x13784e, 0x91610a, 0x226cc2, 0x934ca4, 0x00757a, 0x344e42,
        ],
        cursor: 0x166549,
        cursor_text: 0xffffff,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0xb8e4c8,
        selected_text: 0x0e3825,
        link: 0x00664a,
        bright_bold: false,
        accent: 0x145f44,
        surface: 0xf6fbf4,
        elevated: 0xfcfffb,
        secondary: 0x395649,
        muted: 0x526b5f,
        light: true,
    },
    Scheme {
        name: "杏色书笺",
        name_en: "Apricot Linen",
        base: 0xfbf3e3,
        foreground: 0x382a1f,
        ansi: [
            0x2c221a, 0xa3252e, 0x436124, 0x875005, 0x275681, 0x833c68, 0x006363, 0x695642,
            0x7b6757, 0xbd3730, 0x537329, 0xa05507, 0x1d6ba3, 0xa34078, 0x007571, 0x51412f,
        ],
        cursor: 0x9e481f,
        cursor_text: 0xfffcf5,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0xf1d2a6,
        selected_text: 0x432910,
        link: 0x8f3d13,
        bright_bold: false,
        accent: 0x8f3d13,
        surface: 0xfff8ec,
        elevated: 0xfffdf8,
        secondary: 0x5a4632,
        muted: 0x76624b,
        light: true,
    },
    Scheme {
        name: "春樱薄雾",
        name_en: "Cherry Mist",
        base: 0xfff2f6,
        foreground: 0x38212e,
        ansi: [
            0x301a27, 0xb01640, 0x266141, 0x87510f, 0x3f549e, 0x903279, 0x006469, 0x675362,
            0x806273, 0xca275c, 0x23774d, 0x945e0d, 0x4969bd, 0xad4288, 0x0a7375, 0x563b4a,
        ],
        cursor: 0xaa275e,
        cursor_text: 0xffffff,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0xf7c6d9,
        selected_text: 0x57152e,
        link: 0x9b1f58,
        bright_bold: false,
        accent: 0x991d52,
        surface: 0xfff7fa,
        elevated: 0xfffcfd,
        secondary: 0x684155,
        muted: 0x7d5a6d,
        light: true,
    },
    Scheme {
        name: "远山初雪",
        name_en: "Alpine Snow",
        base: 0xeff8fc,
        foreground: 0x162e40,
        ansi: [
            0x122535, 0xa62b36, 0x116444, 0x81510c, 0x245396, 0x7043a1, 0x005f79, 0x485f70,
            0x536d80, 0xc2314a, 0x087650, 0x995d0b, 0x1969c4, 0x8c50b1, 0x00728a, 0x2a455a,
        ],
        cursor: 0x005e7f,
        cursor_text: 0xffffff,
        copy_cursor: 0xf59e0b,
        copy_text: 0x15191f,
        selection: 0xb6e1f3,
        selected_text: 0x09334f,
        link: 0x005c89,
        bright_bold: false,
        accent: 0x005974,
        surface: 0xf6fbfe,
        elevated: 0xfdfeff,
        secondary: 0x3b566a,
        muted: 0x516a7c,
        light: true,
    },
    Scheme {
        name: "石墨深色",
        name_en: "Graphite",
        base: 0x17191e,
        foreground: 0xe1e5eb,
        ansi: [
            0x141619, 0xfb8a8d, 0x83d8b3, 0xe9bf7d, 0x83b7fa, 0xb3a0ed, 0x7ed4dc, 0xe1e5eb,
            0x919aa8, 0xffa2a4, 0xa5ecca, 0xf4d29d, 0xa8ceff, 0xcbb9fa, 0x9ae6ea, 0xffffff,
        ],
        cursor: 0xe8edf3,
        cursor_text: 0x17191e,
        selection: 0x344c69,
        link: 0x83b7fa,
        accent: 0x83b7fa,
        surface: 0x25282e,
        elevated: 0x30333b,
        secondary: 0xbac1cd,
        muted: 0x9da6b3,
        ..OBSIDIAN
    },
];

pub fn scheme(index: usize) -> &'static Scheme {
    SCHEMES.get(index).unwrap_or(&SCHEMES[ITERM])
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiAppearance {
    Light,
    Dark,
    Terminal,
    #[default]
    #[serde(other)]
    System,
}

impl UiAppearance {
    pub fn native_override(self) -> Option<WindowAppearance> {
        match self {
            Self::Light => Some(WindowAppearance::Light),
            Self::Dark => Some(WindowAppearance::Dark),
            Self::Terminal | Self::System => None,
        }
    }
}

// UI-only colors. Keep these out of SCHEMES so that saved ANSI palette indices
// and application-defined escape sequences remain independent of macOS.
const SELECTION_TINT: f32 = 0.13;

#[derive(Clone, Copy)]
struct Palette {
    base: u32,
    foreground: u32,
    sidebar: Option<u32>,
    surface: u32,
    elevated: u32,
    secondary: u32,
    muted: u32,
    accent: Rgba,
    light: bool,
}

impl Palette {
    fn terminal(s: &Scheme) -> Self {
        Self {
            base: s.base,
            foreground: s.foreground,
            sidebar: None,
            surface: s.surface,
            elevated: s.elevated,
            secondary: s.secondary,
            muted: s.muted,
            accent: rgb(s.accent),
            light: s.light,
        }
    }

    fn interface(light: bool, accent: Option<Rgba>) -> Self {
        let mut colors = if light {
            Self {
                base: 0xffffff,
                foreground: 0x1e2025,
                secondary: 0x535760,
                muted: 0x616671,
                sidebar: Some(0xf5f6f9),
                surface: 0xfafbfc,
                elevated: 0xffffff,
                accent: rgb(0x0561ca),
                light,
            }
        } else {
            Self {
                base: 0x1e2024,
                foreground: 0xf3f4f6,
                secondary: 0xbbc0c8,
                muted: 0xabb2be,
                sidebar: Some(0x282a30),
                surface: 0x24262c,
                elevated: 0x31333a,
                accent: rgb(0x72b8ff),
                light,
            }
        };
        // Even a yellow or graphite system accent needs to work as small text
        // on a tinted selection. Check the least favorable surface in each mode.
        let background = rgb(if light {
            colors.sidebar.unwrap_or(colors.base)
        } else {
            colors.elevated
        });
        let ink = rgb(if light { 0 } else { 0xffffff });
        let accent = accent.unwrap_or(colors.accent);
        colors.accent = (0..=20)
            .map(|i| mix(accent, ink, i as f32 / 20.))
            .find(|c| contrast(*c, mix(background, *c, SELECTION_TINT)) >= 4.5)
            .unwrap_or(ink);
        colors
    }
}

#[derive(Default, Copy, Clone)]
struct DisplayPreferences {
    light: Option<Palette>,
    dark: Option<Palette>,
    increase_contrast: bool,
    reduce_transparency: bool,
}

// GPUI renders the workspace, its child entities and the settings window on the
// UI thread. Terminal cells always resolve against their own tab's Look.
thread_local! {
    static ACTIVE: Cell<Palette> = Cell::new(Palette::terminal(scheme(ITERM)));
    static DISPLAY: Cell<DisplayPreferences> = Cell::new(DisplayPreferences::default());
}

pub fn refresh_display_preferences() {
    #[cfg(target_os = "macos")]
    {
        use objc2::{class, msg_send, runtime::AnyObject};
        // Called from the main thread when applying preferences or on a change
        // of appearance. Copy the components before the autorelease pool drains.
        let (accent, increase_contrast, reduce_transparency) = unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            let contrast: bool = msg_send![workspace, accessibilityDisplayShouldIncreaseContrast];
            let opaque: bool = msg_send![workspace, accessibilityDisplayShouldReduceTransparency];
            let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
            let color: *mut AnyObject = msg_send![class!(NSColor), controlAccentColor];
            let color: *mut AnyObject = msg_send![color, colorUsingColorSpace: space];
            let accent = (!color.is_null()).then(|| {
                let r: f64 = msg_send![color, redComponent];
                let g: f64 = msg_send![color, greenComponent];
                let b: f64 = msg_send![color, blueComponent];
                Rgba {
                    r: r as f32,
                    g: g as f32,
                    b: b as f32,
                    a: 1.,
                }
            });
            (accent, contrast, opaque)
        };
        DISPLAY.set(DisplayPreferences {
            light: Some(Palette::interface(true, accent)),
            dark: Some(Palette::interface(false, accent)),
            increase_contrast,
            reduce_transparency,
        });
    }
}

pub fn increase_contrast() -> bool {
    DISPLAY.get().increase_contrast
}

pub fn reduce_transparency() -> bool {
    DISPLAY.get().reduce_transparency
}

#[cfg(test)]
fn activate(ui: UiAppearance, appearance: WindowAppearance, index: usize) {
    activate_colors(ui, appearance, scheme(index), None);
}

pub fn activate_colors(
    ui: UiAppearance,
    appearance: WindowAppearance,
    scheme: &Scheme,
    edits: Option<&custom::Edits>,
) {
    let colors = if ui == UiAppearance::Terminal {
        Palette::terminal(scheme)
    } else {
        let light = matches!(
            ui.native_override().unwrap_or(appearance),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let display = DISPLAY.get();
        (if light { display.light } else { display.dark })
            .unwrap_or_else(|| Palette::interface(light, None))
    };
    ACTIVE.set(colors);
    custom::activate(ui, edits);
}
fn active() -> Palette {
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
    Slot::Window.ui(rgb(active().base))
}
pub fn bg_sidebar() -> Rgba {
    Slot::Sidebar.ui(active()
        .sidebar
        .map_or_else(|| mix(bg_base(), bg_surface(), 0.58), rgb))
}
pub fn bg_surface() -> Rgba {
    Slot::Surface.ui(rgb(active().surface))
}
pub fn bg_elevated() -> Rgba {
    Slot::Elevated.ui(rgb(active().elevated))
}
pub fn bg_hover() -> Rgba {
    Slot::Hover.ui(mix(bg_surface(), text_primary(), 0.075))
}
/// A raised selection on neutral toolbar material. On light surfaces this
/// tracks the white keycaps in macOS segmented controls.
pub fn control_surface() -> Rgba {
    Slot::Control.ui(if active().light {
        rgb(0xffffff)
    } else {
        mix(bg_sidebar(), text_primary(), 0.14)
    })
}
pub fn bg_active() -> Rgba {
    Slot::Pressed.ui(mix(
        bg_surface(),
        text_primary(),
        if active().light { 0.09 } else { 0.125 },
    ))
}
pub fn bg_selected() -> Hsla {
    Slot::Highlight
        .ui(tint(accent_cyan(), SELECTION_TINT))
        .into()
}
pub fn border() -> Rgba {
    Slot::Border.ui(mix(
        bg_surface(),
        text_primary(),
        if DISPLAY.get().increase_contrast {
            0.44
        } else {
            0.12
        },
    ))
}
pub fn border_strong() -> Rgba {
    Slot::StrongBorder.ui(mix(
        bg_surface(),
        text_primary(),
        if DISPLAY.get().increase_contrast {
            0.62
        } else {
            0.24
        },
    ))
}
pub fn text_primary() -> Rgba {
    Slot::Primary.ui({
        let color = rgb(active().foreground);
        if active().light {
            color
        } else {
            mix(color, rgb(0xffffff), 0.22)
        }
    })
}
pub fn text_secondary() -> Rgba {
    Slot::Secondary.ui({
        let color = rgb(active().secondary);
        if DISPLAY.get().increase_contrast {
            mix(color, text_primary(), 0.6)
        } else {
            color
        }
    })
}
pub fn text_muted() -> Rgba {
    Slot::Muted.ui(if DISPLAY.get().increase_contrast {
        text_primary()
    } else {
        rgb(active().muted)
    })
}
pub fn accent_cyan() -> Rgba {
    Slot::Accent.ui(active().accent)
}
pub fn on_accent() -> Rgba {
    Slot::OnAccent.ui(rgb(if active().light { 0xffffff } else { 0x0c191c }))
}
pub fn border_glow() -> Rgba {
    Slot::Focus.ui(tint(accent_cyan(), 0.62))
}
pub fn accent_blue() -> Rgba {
    Slot::Info.ui(rgb(if active().light { 0x1758be } else { 0x83b6ff }))
}
pub fn accent_green() -> Rgba {
    Slot::Success.ui(rgb(if active().light { 0x04684c } else { 0x59deab }))
}
pub fn accent_amber() -> Rgba {
    Slot::Warning.ui(rgb(if active().light { 0x934c08 } else { 0xffbc64 }))
}
pub fn accent_red() -> Rgba {
    Slot::Error.ui(rgb(if active().light { 0xbc2541 } else { 0xff818d }))
}
pub fn badge_dir() -> Rgba {
    Slot::Folder.ui(rgb(if active().light { 0x126298 } else { 0x71c9ff }))
}
pub fn badge_link() -> Rgba {
    Slot::Alias.ui(rgb(if active().light { 0x7240af } else { 0xc4a7ff }))
}
pub fn modal_backdrop() -> Hsla {
    Slot::Backdrop
        .ui(rgba(if active().light {
            0x13264352
        } else {
            0x030810ad
        }))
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
    gpui::solid_background(accent_cyan())
}
pub fn dot(active: bool) -> gpui::Div {
    use gpui::{div, prelude::*, px};
    div()
        .size(px(7.))
        .rounded_full()
        .bg(if active { accent_green() } else { text_muted() })
}

pub fn contrast(a: Rgba, b: Rgba) -> f32 {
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

/// Find the first 8-bit blend toward either endpoint that meets the text
/// target. Keep existing colors exact when no adjustment is necessary.
pub fn legible_foreground(ink: u32, paper: u32) -> u32 {
    let readable = |color| contrast(rgb(color), rgb(paper)) >= 4.5;
    if readable(ink) {
        return ink;
    }
    let endpoint = if readable(0xffffff) { 255u32 } else { 0 };
    let blend = |amount: u32| {
        let [_, r, g, b] = ink.to_be_bytes();
        let channel =
            |v: u8| ((u32::from(v) * (255 - amount) + endpoint * amount + 127) / 255) as u8;
        u32::from_be_bytes([0, channel(r), channel(g), channel(b)])
    };
    let (mut low, mut high) = (0, 255);
    while high - low > 1 {
        let mid = (low + high) / 2;
        if readable(blend(mid)) {
            high = mid;
        } else {
            low = mid;
        }
    }
    blend(high)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_color_names_are_unique_in_both_languages() {
        let mut chinese = std::collections::HashSet::new();
        let mut english = std::collections::HashSet::new();
        for preset in &SCHEMES {
            assert!(!preset.name.is_empty() && chinese.insert(preset.name));
            assert!(!preset.name_en.is_empty() && english.insert(preset.name_en));
        }
    }

    #[test]
    fn new_terminal_palettes_keep_text_and_cursor_legible() {
        // Preserve the five original palettes byte-for-byte for saved profiles.
        for preset in &SCHEMES[ITERM + 1..] {
            let readable = |ink, background| {
                assert!(
                    contrast(rgb(ink), rgb(background)) >= 4.5,
                    "{} #{ink:06x} on #{background:06x}",
                    preset.name
                );
            };
            readable(preset.foreground, preset.base);
            readable(preset.link, preset.base);
            readable(preset.cursor, preset.base);
            readable(preset.cursor_text, preset.cursor);
            readable(preset.selected_text, preset.selection);
            // ANSI black doubles as a dark background in full-screen programs.
            for color in &preset.ansi[usize::from(!preset.light)..] {
                readable(*color, preset.base);
            }
        }
    }

    #[test]
    fn interface_choice_is_independent_of_terminal_palette() {
        for (choice, system, expected) in [
            (UiAppearance::Light, WindowAppearance::Dark, 0xffffff),
            (UiAppearance::Dark, WindowAppearance::Light, 0x1e2024),
            (
                UiAppearance::System,
                WindowAppearance::VibrantLight,
                0xffffff,
            ),
            (
                UiAppearance::System,
                WindowAppearance::VibrantDark,
                0x1e2024,
            ),
        ] {
            for i in 0..SCHEMES.len() {
                activate(choice, system, i);
                assert_eq!(bg_base(), rgb(expected));
                for surface in [bg_base(), bg_surface(), bg_elevated(), bg_sidebar()] {
                    for text in [
                        text_primary(),
                        text_secondary(),
                        text_muted(),
                        accent_cyan(),
                        accent_green(),
                        accent_red(),
                        accent_blue(),
                        accent_amber(),
                    ] {
                        assert!(contrast(text, surface) >= 4.5, "{text:?} on {surface:?}");
                    }
                }
            }
        }
        activate(UiAppearance::Terminal, WindowAppearance::Light, ITERM);
    }

    #[test]
    fn system_accents_stay_legible_on_buttons_and_labels() {
        for light in [false, true] {
            for accent in [0x000000, 0xffffff, 0xffcc00, 0xff375f, 0x007aff, 0x989898] {
                ACTIVE.set(Palette::interface(light, Some(rgb(accent))));
                for surface in [
                    bg_base(),
                    bg_surface(),
                    bg_elevated(),
                    bg_sidebar(),
                    on_accent(),
                ] {
                    assert!(contrast(accent_cyan(), surface) >= 4.5);
                    let selected = mix(surface, accent_cyan(), SELECTION_TINT);
                    assert!(contrast(accent_cyan(), selected) >= 4.5);
                }
            }
        }
        activate(UiAppearance::Terminal, WindowAppearance::Light, ITERM);
    }

    #[test]
    fn reduce_transparency_does_not_erase_profile_settings() {
        use crate::terminal::Preferences;
        let mut prefs = Preferences::default();
        prefs.transparency = 32;
        prefs.blur = true;
        let original = DISPLAY.get();
        DISPLAY.set(DisplayPreferences {
            reduce_transparency: true,
            ..original
        });
        assert_eq!(prefs.appearance(), gpui::WindowBackgroundAppearance::Opaque);
        assert_eq!(prefs.background().a, 1.);
        assert_eq!(prefs.percent(), 32);
        DISPLAY.set(original);
        assert_eq!(
            prefs.appearance(),
            gpui::WindowBackgroundAppearance::Blurred
        );
        assert!(prefs.background().a < 1.);
    }

    #[test]
    fn ui_text_is_legible_across_profiles() {
        for (i, colors) in SCHEMES.iter().enumerate() {
            activate(UiAppearance::Terminal, WindowAppearance::Light, i);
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
            assert!(contrast(on_accent(), accent_cyan()) >= 4.5);
            assert!(contrast(text_primary(), bg_active()) >= 4.5);
        }
        activate(UiAppearance::Terminal, WindowAppearance::Light, ITERM);
    }

    #[test]
    fn file_sizes_keep_binary_units() {
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MiB");
    }
}
