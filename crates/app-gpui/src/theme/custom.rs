//! Sparse, per-preset edits. UI light and dark appearances never share color
//! values. In "Match terminal" mode the chrome has its own entries in `preset`.
use super::{Scheme, UiAppearance};
use gpui::{Rgba, rgb};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap};

macro_rules! slots {
    ($($key:ident => $zh:literal, $en:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Slot { $($key,)* }
        impl Slot {
            pub fn label(self) -> &'static str {
                let (zh, en) = self.labels();
                if crate::i18n::english() { en } else { zh }
            }
            pub fn labels(self) -> (&'static str, &'static str) {
                match self { $(Self::$key => ($zh, $en),)* }
            }
        }
    }
}

slots! {
    Background => "背景", "Background";
    Foreground => "文字", "Text";
    Link => "链接下划线", "Link underline";
    Cursor => "光标", "Cursor";
    CursorText => "光标文字", "Cursor text";
    CopyCursor => "复制模式光标", "Copy cursor";
    Selection => "选区", "Selection";
    SelectedText => "选区文字", "Selected text";
    CopyText => "复制模式文字", "Copy text";
    Black => "黑", "Black";
    Red => "红", "Red";
    Green => "绿", "Green";
    Yellow => "黄", "Yellow";
    Blue => "蓝", "Blue";
    Magenta => "洋红", "Magenta";
    Cyan => "青", "Cyan";
    White => "白", "White";
    BrightBlack => "亮黑", "Bright black";
    BrightRed => "亮红", "Bright red";
    BrightGreen => "亮绿", "Bright green";
    BrightYellow => "亮黄", "Bright yellow";
    BrightBlue => "亮蓝", "Bright blue";
    BrightMagenta => "亮洋红", "Bright magenta";
    BrightCyan => "亮青", "Bright cyan";
    BrightWhite => "亮白", "Bright white";
    Window => "内容背景", "Content";
    Sidebar => "侧栏与工具栏", "Sidebar & bar";
    Surface => "面板背景", "Panels";
    Elevated => "弹窗背景", "Popovers";
    Control => "活动标签", "Active tab";
    Backdrop => "遮罩", "Backdrop";
    Primary => "主要文字", "Primary text";
    Secondary => "次要文字", "Secondary";
    Muted => "辅助文字", "Hints";
    Accent => "强调色", "Accent";
    OnAccent => "按钮文字", "Button text";
    Focus => "焦点环", "Focus ring";
    Hover => "指针悬停", "Hover";
    Pressed => "按下", "Pressed";
    Highlight => "选中高亮", "Highlight";
    Border => "分隔线", "Separators";
    StrongBorder => "控件边框", "Borders";
    Info => "信息", "Information";
    Success => "成功", "Success";
    Warning => "警告", "Warning";
    Error => "错误", "Error";
    Folder => "文件夹", "Folder";
    Alias => "符号链接", "Symlink";
}

use Slot::*;

pub const TERMINAL: [Slot; 9] = [
    Background,
    Foreground,
    Link,
    Cursor,
    CursorText,
    CopyCursor,
    Selection,
    SelectedText,
    CopyText,
];
pub const ANSI: [Slot; 16] = [
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
];
pub const INTERFACE: [Slot; 23] = [
    Window,
    Sidebar,
    Surface,
    Elevated,
    Control,
    Backdrop,
    Primary,
    Secondary,
    Muted,
    Accent,
    OnAccent,
    Focus,
    Hover,
    Pressed,
    Highlight,
    Border,
    StrongBorder,
    Info,
    Success,
    Warning,
    Error,
    Folder,
    Alias,
];

#[derive(Debug, Default, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Edits {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub preset: BTreeMap<Slot, u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub light: BTreeMap<Slot, u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dark: BTreeMap<Slot, u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bright_bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_contrast: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Preset,
    Light,
    Dark,
}

impl Scope {
    pub fn interface(ui: UiAppearance) -> Self {
        match ui {
            UiAppearance::Terminal => Self::Preset,
            UiAppearance::Light => Self::Light,
            UiAppearance::Dark => Self::Dark,
            UiAppearance::System if super::active().light => Self::Light,
            UiAppearance::System => Self::Dark,
        }
    }
}

impl Edits {
    pub fn colors(&self, scope: Scope) -> &BTreeMap<Slot, u32> {
        match scope {
            Scope::Preset => &self.preset,
            Scope::Light => &self.light,
            Scope::Dark => &self.dark,
        }
    }

    pub fn colors_mut(&mut self, scope: Scope) -> &mut BTreeMap<Slot, u32> {
        match scope {
            Scope::Preset => &mut self.preset,
            Scope::Light => &mut self.light,
            Scope::Dark => &mut self.dark,
        }
    }

    pub fn apply(&self, scheme: &mut Scheme) {
        for (&key, &color) in &self.preset {
            if let Some(component) = key.terminal_component(scheme) {
                *component = color & 0xffffff;
            }
        }
        if let Some(enabled) = self.bright_bold {
            scheme.bright_bold = enabled;
        }
    }
}

thread_local! {
    // Indexed once per window activation, never looked up in a map per widget.
    static UI: RefCell<[Option<u32>; INTERFACE.len()]> = const { RefCell::new([None; INTERFACE.len()]) };
}

pub(super) fn activate(ui: UiAppearance, edits: Option<&Edits>) {
    let scope = Scope::interface(ui);
    UI.with_borrow_mut(|slots| {
        slots.fill(None);
        if let Some(edits) = edits {
            for (&key, &color) in edits.colors(scope).range(Window..) {
                slots[key as usize - Window as usize] = Some(color);
            }
        }
    });
}

impl Slot {
    fn terminal_component(self, scheme: &mut Scheme) -> Option<&mut u32> {
        Some(match self {
            Background => &mut scheme.base,
            Foreground => &mut scheme.foreground,
            Link => &mut scheme.link,
            Cursor => &mut scheme.cursor,
            CursorText => &mut scheme.cursor_text,
            CopyCursor => &mut scheme.copy_cursor,
            CopyText => &mut scheme.copy_text,
            Selection => &mut scheme.selection,
            SelectedText => &mut scheme.selected_text,
            key if (Black..=BrightWhite).contains(&key) => {
                &mut scheme.ansi[key as usize - Black as usize]
            }
            _ => return None,
        })
    }

    pub(super) fn ui(self, fallback: Rgba) -> Rgba {
        let color = UI.with_borrow(|slots| slots[self as usize - Window as usize]);
        color.map_or(fallback, |value| Rgba {
            a: fallback.a,
            ..rgb(value & 0xffffff)
        })
    }

    /// Read the same resolved sRGB values that are currently painted.
    pub fn value(self, mut scheme: Scheme) -> u32 {
        let color = match self {
            Window => super::bg_base(),
            Sidebar => super::bg_sidebar(),
            Surface => super::bg_surface(),
            Elevated => super::bg_elevated(),
            Control => super::control_surface(),
            Backdrop => super::modal_backdrop().to_rgb(),
            Primary => super::text_primary(),
            Secondary => super::text_secondary(),
            Muted => super::text_muted(),
            Accent => super::accent_cyan(),
            OnAccent => super::on_accent(),
            Focus => super::border_glow(),
            Hover => super::bg_hover(),
            Pressed => super::bg_active(),
            Highlight => super::bg_selected().to_rgb(),
            Border => super::border(),
            StrongBorder => super::border_strong(),
            Info => super::accent_blue(),
            Success => super::accent_green(),
            Warning => super::accent_amber(),
            Error => super::accent_red(),
            Folder => super::badge_dir(),
            Alias => super::badge_link(),
            _ => return *self.terminal_component(&mut scheme).unwrap(),
        };
        let byte = |v: f32| (v * 255.).round() as u8;
        u32::from_be_bytes([0, byte(color.r), byte(color.g), byte(color.b)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;
    use gpui::WindowAppearance;

    #[test]
    fn each_color_well_round_trips_and_window_activation_clears_overrides() {
        let mut edits = Edits::default();
        let mut palette = *theme::scheme(0);
        for (n, key) in TERMINAL.iter().chain(&ANSI).chain(&INTERFACE).enumerate() {
            assert!(edits.preset.insert(*key, 0x106080 + n as u32).is_none());
        }
        edits.apply(&mut palette);
        theme::activate_colors(
            UiAppearance::Terminal,
            WindowAppearance::Light,
            &palette,
            Some(&edits),
        );
        for (&key, &color) in &edits.preset {
            assert_eq!(key.value(palette), color, "{key:?}");
        }
        for (i, key) in ANSI.iter().enumerate() {
            assert_eq!(palette.ansi[i], edits.preset[key]);
        }
        let other = *theme::scheme(1);
        theme::activate_colors(UiAppearance::Terminal, WindowAppearance::Dark, &other, None);
        assert_eq!(Slot::Window.value(other), other.base);
        assert_eq!(Slot::Accent.value(other), other.accent);
    }

    #[test]
    fn system_appearance_selects_only_its_matching_edits() {
        let mut edits = Edits::default();
        edits.preset.insert(Slot::Accent, 0x2211ff);
        edits.light.insert(Slot::Accent, 0x093466);
        edits.dark.insert(Slot::Accent, 0x99bbff);
        let colors = theme::scheme(0);
        for (mode, system, expected) in [
            (UiAppearance::Light, WindowAppearance::Dark, 0x093466),
            (UiAppearance::Dark, WindowAppearance::Light, 0x99bbff),
            (UiAppearance::System, WindowAppearance::Light, 0x093466),
            (UiAppearance::System, WindowAppearance::Dark, 0x99bbff),
            (UiAppearance::Terminal, WindowAppearance::Light, 0x2211ff),
        ] {
            theme::activate_colors(mode, system, colors, Some(&edits));
            assert_eq!(Slot::Accent.value(*colors), expected);
        }
        theme::activate_colors(UiAppearance::Terminal, WindowAppearance::Dark, colors, None);
    }
}
