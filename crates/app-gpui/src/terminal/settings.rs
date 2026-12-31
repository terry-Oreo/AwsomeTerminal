mod client_setup;
mod colors;
mod commands;
pub(super) use colors::Group as ColorGroup;
pub(super) use commands::OptionCommand;
mod finder;
mod keys;
mod mcp_panel;
mod profiles;
mod status_panel;
use super::{Action, Workspace, appearance::*, tools::Tool};
use crate::i18n::tr;
use crate::{icons::Icon, theme};
use gpui::{
    App, Bounds, Context, Focusable, Keystroke, MouseButton, Window, canvas, div, prelude::*, px,
    rgb,
};
pub(super) use mcp_panel::McpCommand;
pub(super) use status_panel::StatusCommand;

gpui::actions!(
    oreoterm,
    [
        ShowSettings,
        ShowStatusBar,
        ToggleDebugMode,
        NamedLayouts,
        Broadcast,
        Tmux,
        Quit
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleKind {
    Name,
    Host,
    Path,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Page {
    Colors,
    Text,
    Sessions,
    Status,
    Shortcuts,
    Mcp,
    #[default]
    #[serde(other)]
    Appearance,
}

impl Page {
    const ALL: [Self; 7] = [
        Self::Appearance,
        Self::Colors,
        Self::Text,
        Self::Sessions,
        Self::Status,
        Self::Shortcuts,
        Self::Mcp,
    ];

    fn adjacent(index: usize, key: &str) -> Option<Self> {
        let next = match key {
            "left" => index.checked_sub(1)?,
            "right" => index + 1,
            _ => return None,
        };
        Self::ALL.get(next).copied()
    }

    fn category(self) -> (Icon, &'static str) {
        match self {
            Self::Appearance => (Icon::Globe, tr("配置与外观")),
            Self::Colors => (
                Icon::Palette,
                if crate::i18n::english() {
                    "Colors"
                } else {
                    "配色"
                },
            ),
            Self::Text => (Icon::Text, tr("字体与光标")),
            Self::Sessions => (Icon::Split, tr("分屏与会话")),
            Self::Status => (Icon::Sliders, tr("状态栏")),
            Self::Shortcuts => (Icon::Keyboard, tr("快捷键")),
            Self::Mcp => (Icon::Network, "MCP"),
        }
    }
}

#[derive(Clone, Copy, Default)]
enum Slider {
    #[default]
    Transparency,
    Blur,
}

impl Slider {
    fn percent(self, prefs: &super::Preferences) -> u8 {
        match self {
            Self::Transparency => prefs.percent(),
            Self::Blur => prefs.blur_strength,
        }
    }

    fn set(self, prefs: &mut super::Preferences, percent: u8) {
        match self {
            Self::Transparency => {
                prefs.transparency = percent;
                prefs.opaque = false;
            }
            Self::Blur => {
                prefs.blur_strength = percent;
                prefs.blur = percent > 0;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Details {
    Profile,
    Image,
}

#[derive(Default)]
pub(super) struct Settings {
    pub(super) input_bounds: Option<Bounds<gpui::Pixels>>,
    pub(super) font: Option<bool>,
    pub(super) font_query: String,
    pub(super) font_mono_only: bool,
    pub(super) editing_field: Option<(RuleKind, String)>,
    page: Page,
    details: Option<Details>,
    scroll: gpui::ScrollHandle,
    offsets: [gpui::Point<gpui::Pixels>; Page::ALL.len()],
    finder: Option<finder::Finder>,
    jump: Option<finder::Jump>,
    slider: Slider,
    slider_bounds: [Bounds<gpui::Pixels>; 2],
    colors: colors::Editor,
    profile_edit: Option<profiles::ProfileEdit>,
    keys: keys::Editor,
    mcp_client: super::mcp::Config,
    setup: mcp_panel::Setup,
    guide: Option<mcp_panel::Guide>,
    mcp_copied: Option<super::mcp::Config>,
}

// Keep one preferences window for the lifetime of the workspace. AppKit may
// still deliver key-up and modifier events after the window leaves the screen.
fn hide_settings(window: &mut Window, cx: &App) -> bool {
    #[cfg(not(target_os = "macos"))]
    let _ = (window, cx);
    #[cfg(target_os = "macos")]
    {
        use objc2::{msg_send, rc::Retained, runtime::AnyObject};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        {
            // The view is borrowed from this live GPUI window on the main thread.
            unsafe {
                let view = handle.ns_view.as_ptr().cast::<AnyObject>();
                let native: *mut AnyObject = msg_send![view, window];
                if let Some(native) = Retained::retain(native) {
                    // orderOut can synchronously redraw the main window. Release
                    // GPUI's App borrow first, as GPUI does for activate_window.
                    cx.foreground_executor()
                        .spawn(async move {
                            let _: () =
                                msg_send![&*native, orderOut: std::ptr::null_mut::<AnyObject>()];
                        })
                        .detach();
                    return true;
                }
            }
        }
    }
    false
}

impl Settings {
    fn toggle_details(&mut self, details: Details) {
        self.details = (self.details != Some(details)).then_some(details);
        if self.details.is_some() {
            // Reveal controls below the fold at the minimum window height.
            self.scroll.scroll_to_bottom();
        }
    }

    fn scroll_page(&self, key: &str) -> bool {
        let mut offset = self.scroll.offset();
        let page = self.scroll.bounds().size.height - px(28.);
        offset.y = match key {
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => -self.scroll.max_offset().y,
            _ => return false,
        }
        .clamp(-self.scroll.max_offset().y, px(0.));
        self.scroll.set_offset(offset);
        true
    }

    pub(super) fn editing_text(&self) -> bool {
        self.font.is_some() || self.editing_field.is_some() || self.keys.searching
    }
}

struct SettingsWindow {
    _key_guard: gpui::Subscription,
    title: String,
    _activation: gpui::Subscription,
    owner: gpui::WeakEntity<Workspace>,
    focus: gpui::FocusHandle,
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let Ok(view) = self.owner.update(cx, |s, cx| {
            s.prefs.activate_theme(window);
            let state = s.settings.as_ref().expect("settings window state");
            let title = if state.finder.is_some() {
                tf!("搜索设置", "Search Settings")
            } else {
                state.page.category().1.to_owned()
            };
            let title = format!("{title} · {}", tr("OreoTerm 设置"));
            if self.title != title {
                window.set_window_title(&title);
                self.title = title;
            }
            let owner = cx.weak_entity();
            // Keyboard navigation may leave focus on a field or the button
            // that opened the font search. Keep IME input attached to it.
            let input_focus = if state.finder.is_none() && state.editing_text() {
                window.focused(cx).unwrap_or_else(|| focus.clone())
            } else {
                focus.clone()
            };
            div()
                .size_full()
                .relative()
                .track_focus(&focus)
                .tab_group()
                .tab_stop(false)
                .font_family(".SystemUIFont")
                .text_color(theme::text_primary())
                .text_size(px(13.))
                .on_action(cx.listener(|s, _: &ShowStatusBar, _, cx| {
                    s.select_settings_page(Page::Status, cx)
                }))
                .on_action(cx.listener(|s, _: &super::menu::ShortcutHelp, _, cx| {
                    s.select_settings_page(Page::Shortcuts, cx)
                }))
                .on_action(
                    cx.listener(|_, _: &super::menu::Fullscreen, w, _| w.toggle_fullscreen()),
                )
                .on_action(cx.listener(|_, _: &super::menu::Minimize, w, _| w.minimize_window()))
                .on_action(cx.listener(|_, _: &super::menu::ZoomWindow, w, _| w.zoom_window()))
                .on_action(cx.listener(|_, _: &ShowSettings, w, _| w.activate_window()))
                .on_action(
                    cx.listener(|s, _: &ToggleDebugMode, w, cx| s.action(Action::DebugMode, w, cx)),
                )
                .capture_key_down(cx.listener(Self::handle_key))
                .on_mouse_move(cx.listener(|s, e: &gpui::MouseMoveEvent, _, cx| {
                    s.drag_color(e, cx);
                    if s.sliding {
                        if e.pressed_button == Some(MouseButton::Left) {
                            s.drag_slider(e.position.x, cx);
                        } else {
                            s.finish_slider(cx);
                        }
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| {
                        s.stop_color_drag();
                        s.finish_slider(cx);
                    }),
                )
                .child(s.settings_view(state, cx))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, w, cx| {
                            if let Some(entity) = owner.upgrade() {
                                w.handle_input(
                                    &input_focus,
                                    gpui::ElementInputHandler::new(bounds, entity),
                                    cx,
                                );
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
        }) else {
            window.remove_window();
            return div().into_any_element();
        };
        view.into_any_element()
    }
}

impl SettingsWindow {
    fn handle_key(
        s: &mut Workspace,
        ev: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        #[cfg(windows)]
        let ev = &super::shortcuts::windows_key(ev);
        let ks = &ev.keystroke;
        if s.settings
            .as_ref()
            .is_some_and(|st| st.keys.recording.is_some())
        {
            s.record_key(ks, cx);
            if let Some(editor) = s.settings.as_ref().map(|st| &st.keys)
                && editor.recording.is_none()
                && let Some(draft) = &editor.draft
            {
                w.focus(&draft.input.focus_handle(cx), cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if !s.settings_marked.is_empty() {
            return;
        }
        if ks.modifiers.platform
            && !(crate::text_input::editing_shortcut(ks)
                && w.context_stack()
                    .iter()
                    .any(|c| c.contains("OreoTextInput")))
            && let Some(action) = s.prefs.shortcuts.settings_action(ks)
        {
            let guarded = s.settings.as_ref().is_some_and(|st| {
                st.keys.draft.is_some() || st.colors.editing() || st.finder.is_some()
            });
            let allowed = action.application_key()
                || matches!(action, Action::Options(OptionCommand::Close))
                || (!guarded
                    || (s.settings.as_ref().is_some_and(|st| st.finder.is_some())
                        && matches!(
                            action,
                            Action::Options(OptionCommand::Find | OptionCommand::Search)
                        )));
            if allowed && (!ev.is_held || action.repeatable()) {
                if matches!(action, Action::Settings) {
                    w.activate_window();
                } else {
                    s.action(action, w, cx);
                }
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if s.settings
            .as_ref()
            .is_some_and(|state| state.finder.is_some())
        {
            s.finder_key(ks, w, cx);
            return;
        }
        if s.handling_color_key(ks, w, cx) {
            return;
        }
        let draft = s.settings.as_ref().and_then(|st| st.keys.draft.as_ref());
        if draft.is_some_and(|d| d.input.read(cx).composing()) {
            return;
        }
        let modifiers = ks.modifiers;
        let plain = !modifiers.platform && !modifiers.control && !modifiers.alt;
        if plain && ks.key == "tab" {
            s.commit_settings_field(cx);
            if let Some(state) = &mut s.settings {
                state.keys.searching = false;
            }
            if modifiers.shift {
                w.focus_prev(cx);
            } else {
                w.focus_next(cx);
            }
            cx.notify();
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if let Some(draft) = draft {
            match ks.key.as_str() {
                "escape" => s.finish_mapping(false, cx),
                "enter" if draft.input.focus_handle(cx).is_focused(w) => s.finish_mapping(true, cx),
                _ => return, // Leave text editing and IME input to the draft's field.
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if plain
            && s.settings
                .as_ref()
                .is_some_and(|state| !state.editing_text() && state.scroll_page(&ks.key))
        {
            cx.notify();
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if plain
            && matches!(ks.key.as_str(), "enter" | "space" | "left" | "right")
            && !s.settings.as_ref().is_some_and(|state| {
                state.keys.searching
                    || state.editing_field.is_some()
                    || (state.font.is_some() && ks.key != "enter")
            })
        {
            return; // Let the focused control handle keyboard activation.
        }
        s.settings_key(ks, w, cx);
        let editing = s.settings.as_ref().is_some_and(Settings::editing_text);
        if !editing
            || ks.modifiers.platform
            || matches!(ks.key.as_str(), "escape" | "enter" | "backspace")
        {
            cx.stop_propagation();
            w.prevent_default();
        }
    }
}

impl Workspace {
    fn finish_slider(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.sliding) {
            self.save(cx, None);
        }
    }

    pub(super) fn dismiss_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.finish_slider(cx);
        self.commit_settings_field(cx);
        self.settings_marked.clear();
        if let Some(state) = &mut self.settings {
            *state = Settings {
                page: state.page,
                ..Default::default()
            };
        }
        cx.notify();
        hide_settings(w, cx)
    }

    pub(super) fn open_mcp_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_page(Page::Mcp, cx);
    }

    pub(super) fn open_status_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_page(Page::Status, cx);
    }

    pub(super) fn open_shortcut_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_page(Page::Shortcuts, cx);
    }

    fn open_settings_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.show_settings(cx);
        self.select_settings_page(page, cx);
    }

    fn select_settings_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if let Some(st) = self.settings.as_mut()
            && st.page == page
        {
            if st.finder.take().is_some() {
                cx.notify();
            }
            return;
        }
        self.commit_settings_field(cx);
        self.finish_slider(cx);
        if let Some(settings) = &mut self.settings {
            let mut offsets = settings.offsets;
            if settings.font.is_none() && !settings.colors.editing() {
                offsets[settings.page as usize] = settings.scroll.offset();
            }
            *settings = Settings {
                page,
                offsets,
                ..Default::default()
            };
            settings.scroll.set_offset(offsets[page as usize]);
        }
        self.settings_marked.clear();
        self.error = None;
        if self.prefs.settings_page != page {
            self.prefs.settings_page = page;
            self.save(cx, None);
        }
        cx.notify();
    }

    pub(super) fn show_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.settings_window {
            if handle.update(cx, |_, w, _| w.activate_window()).is_ok() {
                return;
            }
        } else if self.settings.is_some() {
            return; // A window creation task is already queued.
        }
        self.settings = Some(Settings {
            page: self.prefs.settings_page,
            ..Default::default()
        });
        self.settings_marked.clear();
        self.error = None;
        let owner = cx.weak_entity();
        let main_id = self.main_window.window_id();
        let bounds = Bounds::centered(None, gpui::size(px(838.), px(680.)), cx);
        let task = cx.open_window(
            gpui::WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(tr("OreoTerm 设置").into()),
                    ..Default::default()
                }),
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(738.), px(460.))),
                ..Default::default()
            },
            move |w, cx| {
                let handle = w.window_handle();
                let focus = cx.focus_handle();
                w.focus(&focus, cx);
                if owner
                    .update(cx, |s, _| s.settings_window = Some(handle))
                    .is_err()
                {
                    w.remove_window();
                }
                let on_close = owner.clone();
                w.on_window_should_close(cx, move |w, cx| {
                    !on_close
                        .update(cx, |s, cx| s.dismiss_settings(w, cx))
                        .unwrap_or(false)
                });
                cx.new(|cx| {
                    // Removing the mapping editor also removes the focused text field.
                    cx.on_focus_lost(w, |view: &mut SettingsWindow, w, cx| {
                        w.focus(&view.focus, cx);
                    })
                    .detach();
                    let subscription = cx.on_window_closed(move |cx, closed| {
                        if closed == main_id {
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, w, _| w.remove_window());
                            });
                        }
                    });
                    cx.on_release(move |view: &mut SettingsWindow, cx| {
                        drop(subscription);
                        let _ = view.owner.update(cx, |s, cx| {
                            if s.settings_window == Some(handle) {
                                s.finish_slider(cx);
                                s.commit_settings_field(cx);
                                s.settings = None;
                                s.settings_window = None;
                                s.settings_marked.clear();
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    // During recording, even bound menu keys (especially ⌘Q)
                    // must reach the recorder without executing their menu actions.
                    let recorder = owner.clone();
                    let guard = cx.intercept_keystrokes(move |_, w, cx| {
                        if w.window_handle() == handle
                            && recorder.upgrade().is_some_and(|s| {
                                s.read(cx)
                                    .settings
                                    .as_ref()
                                    .is_some_and(|state| state.keys.recording.is_some())
                            })
                        {
                            cx.stop_propagation();
                            w.prevent_default();
                        }
                    });
                    cx.observe_window_appearance(w, |_: &mut SettingsWindow, _, cx| {
                        theme::refresh_display_preferences();
                        cx.notify();
                    })
                    .detach();
                    let activation =
                        cx.observe_window_activation(w, |view: &mut SettingsWindow, w, cx| {
                            if w.is_window_active() {
                                theme::refresh_display_preferences();
                                cx.notify();
                            } else {
                                let _ = view.owner.update(cx, |s, cx| {
                                    s.finish_slider(cx);
                                    s.stop_color_drag();
                                    if let Some(state) = &mut s.settings
                                        && state.keys.recording.is_some()
                                    {
                                        state.keys.cancel();
                                        cx.notify();
                                    }
                                });
                            }
                        });
                    SettingsWindow {
                        owner,
                        focus,
                        _key_guard: guard,
                        title: String::new(),
                        _activation: activation,
                    }
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.settings = None;
                    s.settings_window = None;
                    s.error = Some(tf!(
                        "无法打开设置窗口 · {e}",
                        "Could not open Settings · {e}"
                    ));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn settings_input(&mut self, text: &str) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let clean = text.chars().filter(|c| !c.is_control());
        if settings.keys.searching {
            let cap = 64usize.saturating_sub(settings.keys.query.chars().count());
            settings.keys.query.extend(clean.take(cap));
        } else if let Some((_, buf)) = settings.editing_field.as_mut() {
            let cap = 256usize.saturating_sub(buf.chars().count());
            buf.extend(clean.take(cap));
        } else if settings.font.is_some() {
            let cap = 64usize.saturating_sub(settings.font_query.chars().count());
            settings.font_query.extend(clean.take(cap));
        }
    }

    pub(super) fn commit_settings_field(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let Some((kind, value)) = settings.editing_field.take() else {
            return;
        };
        let trimmed = value.trim().to_owned();
        let idx = self.prefs.selected.min(self.prefs.profiles.len() - 1);
        match kind {
            RuleKind::Name => {
                if !trimmed.is_empty() {
                    self.prefs.profiles[idx].name = trimmed;
                }
            }
            RuleKind::Host => self.prefs.profiles[idx].match_host = trimmed,
            RuleKind::Path => self.prefs.profiles[idx].match_path = trimmed,
        }
        self.save(cx, None);
    }

    pub(super) fn settings_key(&mut self, ks: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        if settings.page == Page::Shortcuts && !settings.keys.mapping_page {
            if settings.keys.searching {
                match ks.key.as_str() {
                    "escape" => {
                        settings.keys.query.clear();
                        settings.keys.searching = false;
                    }
                    "enter" => settings.keys.searching = false,
                    "backspace" => {
                        settings.keys.query.pop();
                    }
                    "v" if ks.modifiers.platform => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            self.settings_input(&text);
                        }
                    }
                    _ => return,
                }
                cx.notify();
                return;
            }
        }
        if settings.editing_field.is_some() {
            match ks.key.as_str() {
                "escape" => {
                    settings.editing_field = None;
                }
                "enter" => {
                    self.commit_settings_field(cx);
                }
                "backspace" => {
                    if let Some((_, buf)) = settings.editing_field.as_mut() {
                        buf.pop();
                    }
                }
                "v" if ks.modifiers.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.settings_input(&t);
                    }
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        if settings.font.is_some() {
            match ks.key.as_str() {
                "escape" => {
                    settings.font = None;
                    settings.font_query.clear();
                }
                "backspace" => {
                    settings.font_query.pop();
                }
                "v" if ks.modifiers.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.settings_input(&t);
                    }
                }
                _ => {}
            }
            cx.notify();
            return;
        }
        if ks.key == "escape" {
            if settings.profile_edit.take().is_some() || settings.details.take().is_some() {
                cx.notify();
            } else {
                self.action(Action::Settings, w, cx);
            }
        }
    }

    fn drag_slider(&mut self, x: gpui::Pixels, cx: &mut Context<Self>) {
        let Some(state) = &self.settings else { return };
        let kind = state.slider;
        let bounds = state.slider_bounds[kind as usize];
        if bounds.size.width <= px(0.) {
            return;
        }
        let ratio = ((x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        self.set_percentage(kind, (ratio * 100.).round() as u8, cx);
    }

    fn set_percentage(&mut self, kind: Slider, percent: u8, cx: &mut Context<Self>) {
        kind.set(&mut self.prefs, percent);
        let _ = self
            .main_window
            .update(cx, |_, main, _| self.prefs.apply(main));
        if !self.sliding {
            self.save(cx, None);
        }
        cx.notify();
    }

    fn adjust_slider(&mut self, kind: Slider, step: i8, cx: &mut Context<Self>) {
        let percent = kind
            .percent(&self.prefs)
            .saturating_add_signed(step)
            .min(100);
        self.set_percentage(kind, percent, cx);
    }

    fn slider_view(&self, kind: Slider, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let pct = kind.percent(&self.prefs);
        let label = match kind {
            Slider::Transparency => tr("背景透明度"),
            Slider::Blur => tr("原生磨砂 · 混合强度"),
        };
        let owner = cx.weak_entity();
        let second_owner = owner.clone();
        self.setting_target(
            match kind {
                Slider::Transparency => "transparency-slider",
                Slider::Blur => "blur-slider",
            },
            div().id(("visual-slider", kind as usize)),
        )
        .role(gpui::Role::Slider)
        .aria_label(label)
        .aria_numeric_value(f64::from(pct))
        .aria_value(format!("{pct}%"))
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .aria_numeric_value_step(1.)
        .aria_orientation(gpui::Orientation::Horizontal)
        .tab_index(0)
        .rounded(px(6.))
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|d| d.border_color(theme::accent_cyan()))
        .on_key_down(cx.listener(move |s, e: &gpui::KeyDownEvent, w, cx| {
            let step = match e.keystroke.key.as_str() {
                "left" => -1,
                "right" => 1,
                _ => return,
            };
            s.adjust_slider(kind, step, cx);
            cx.stop_propagation();
            w.prevent_default();
        }))
        .on_a11y_action(gpui::AccessibleAction::Increment, move |_, _, cx| {
            let _ = owner.update(cx, |s, cx| s.adjust_slider(kind, 1, cx));
        })
        .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, _, cx| {
            let _ = second_owner.update(cx, |s, cx| s.adjust_slider(kind, -1, cx));
        })
        .w(px(174.))
        .px(px(9.))
        .flex_none()
        .h(px(28.))
        .cursor_pointer()
        .flex()
        .items_center()
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, cx| {
                    entity.update(cx, |s, _| {
                        if let Some(state) = &mut s.settings {
                            state.slider_bounds[kind as usize] = b;
                        }
                    });
                    let width = b.size.width * pct as f32 / 100.;
                    let y = b.center().y;
                    for (len, color) in [
                        (b.size.width, gpui::solid_background(theme::border())),
                        (width, theme::gradient()),
                    ] {
                        w.paint_quad(
                            gpui::fill(
                                Bounds::new(
                                    gpui::point(b.left(), y - px(2.)),
                                    gpui::size(len, px(4.)),
                                ),
                                color,
                            )
                            .corner_radii(px(2.)),
                        );
                    }
                    for (r, color) in [(7., theme::accent_cyan()), (5.5, rgb(0xffffff))] {
                        w.paint_quad(
                            gpui::fill(
                                Bounds::new(
                                    gpui::point(b.left() + width - px(r), y - px(r)),
                                    gpui::size(px(2. * r), px(2. * r)),
                                ),
                                color,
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
                cx.stop_propagation();
                s.commit_settings_field(cx);
                if let Some(state) = &mut s.settings {
                    state.slider = kind;
                    s.sliding = true;
                    s.drag_slider(e.position.x, cx);
                }
            }),
        )
    }

    pub(super) fn pick_image(&mut self, cx: &mut Context<Self>) {
        let index = self.prefs.selected;
        let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择背景图").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = selection.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |s, cx| {
                    let ext = path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                        s.error = Some(tr("请选择 PNG、JPEG、WebP 或 GIF 图片").into());
                    } else if let Some(profile) = s.prefs.profiles.get_mut(index) {
                        profile.image = Some(path);
                        s.save(cx, None);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn input_anchor(cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |bounds, _, _, cx| {
                let _ = owner.update(cx, |s, _| {
                    if let Some(state) = s.settings.as_mut() {
                        state.input_bounds = Some(bounds);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn rule_chip(
        &self,
        id: &'static str,
        kind: RuleKind,
        value: &str,
        placeholder: &'static str,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let editing = settings
            .editing_field
            .as_ref()
            .filter(|(k, _)| *k == kind)
            .map(|(_, v)| v.clone());
        let shown = editing
            .clone()
            .map(|v| format!("{v}{}▏", self.settings_marked))
            .unwrap_or_else(|| {
                if value.is_empty() {
                    placeholder.to_owned()
                } else {
                    if kind == RuleKind::Name {
                        profile_label(value)
                    } else {
                        value
                    }
                    .to_owned()
                }
            });
        let initial = value.to_owned();
        let active = editing.is_some();
        let muted = editing.is_none() && value.is_empty();
        self.setting_target(id, div().id(id))
            .role(gpui::Role::TextInput)
            .aria_label(match kind {
                RuleKind::Name => tr("配置名称"),
                RuleKind::Host => tr("自动匹配主机"),
                RuleKind::Path => tr("自动匹配路径"),
            })
            .aria_value(editing.clone().unwrap_or_else(|| initial.clone()))
            .aria_placeholder(placeholder)
            .tab_index(0)
            .focus_visible(|d| d.border_color(theme::accent_cyan()))
            .w(px(265.))
            .max_w(px(280.))
            .h(px(26.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(if active {
                theme::border_glow()
            } else {
                theme::border()
            })
            .flex()
            .items_center()
            .cursor_text()
            .text_size(px(12.))
            .font_family(theme::mono_font())
            .text_color(if muted {
                theme::text_muted()
            } else {
                theme::text_primary()
            })
            .truncate()
            .relative()
            .child(shown)
            .when(active, |d| d.child(Self::input_anchor(cx)))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.commit_settings_field(cx);
                if let Some(st) = s.settings.as_mut() {
                    st.editing_field = Some((kind, initial.clone()));
                    st.font = None;
                    cx.notify();
                }
            }))
    }

    fn settings_button(
        &self,
        id: &'static str,
        label: impl Into<gpui::SharedString>,
        highlighted: bool,
        action: Action,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label = label.into();
        let name: gpui::SharedString = match id {
            "prof-add" => tf!("为当前标签复制配置", "Copy profile for this tab").into(),
            "weaker" => tf!("减弱磨砂", "Decrease blur").into(),
            "stronger" => tf!("增强磨砂", "Increase blur").into(),
            "dim" => tf!("降低图片不透明度", "Decrease image opacity").into(),
            "bright" => tf!("提高图片不透明度", "Increase image opacity").into(),
            "minus" => tf!("减小字号", "Decrease font size").into(),
            "plus" => tf!("增大字号", "Increase font size").into(),
            "sb-minus" => tf!("减少回滚行数", "Decrease scrollback").into(),
            "sb-plus" => tf!("增加回滚行数", "Increase scrollback").into(),
            _ => label.clone(),
        };
        self.setting_target(id, button_base(div().id(id), name))
            .px(px(8.))
            .min_w(px(28.))
            .max_w(px(310.))
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .bg(theme::bg_elevated())
            .border_color(theme::border())
            .when(highlighted, |d| {
                d.bg(theme::bg_selected())
                    .border_color(theme::tint(theme::accent_cyan(), 0.28))
                    .text_color(theme::accent_cyan())
            })
            .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
            .child(div().truncate().child(label))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.action(action.clone(), w, cx)
            }))
    }

    fn interface_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        use theme::UiAppearance::*;
        let title = tf!("界面外观", "Appearance");
        let mut options = segmented(title.clone());
        for (choice, label) in [
            (System, tf!("跟随系统", "System")),
            (Light, tf!("浅色", "Light")),
            (Dark, tf!("深色", "Dark")),
            (Terminal, tf!("沿用终端配色", "Match terminal")),
        ] {
            options = options.child(
                segment(
                    ("interface", choice as usize),
                    label,
                    self.prefs.ui_appearance == choice,
                )
                .when(self.prefs.ui_appearance == choice, |d| {
                    self.setting_target("appearance", d)
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.set_interface(choice, cx);
                })),
            );
        }
        row(title).child(options)
    }

    fn language_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        use crate::i18n::Language;
        let mut options = segmented(tr("语言"));
        for (lang, label) in [
            (Language::Chinese, "简体中文"),
            (Language::English, "English"),
        ] {
            options = options.child(
                segment(label, label, self.prefs.language == lang)
                    .when(self.prefs.language == lang, |d| {
                        self.setting_target("language", d)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.set_language(lang, w, cx);
                    })),
            );
        }
        row(tr("语言")).child(options)
    }

    fn switch(
        &self,
        id: &'static str,
        enabled: bool,
        action: Action,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label = match action {
            Action::Toggle => tr("背景透明度"),
            Action::Blur => tr("原生磨砂 · 混合强度"),
            Action::SolidAnsi => tr("保持 ANSI 底色不透明"),
            Action::Restore => tr("恢复终端会话与窗口布局"),
            Action::ProtectUnknown => {
                if crate::i18n::english() {
                    "Ask before closing when job status is unknown"
                } else {
                    "无法判断任务状态时，关闭前询问"
                }
            }
            Action::DebugMode => tr("调试模式"),
            _ => id,
        };
        self.setting_target(id, switch_control(id, label, enabled))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                s.action(action.clone(), w, cx)
            }))
    }

    fn font_preview(&self) -> gpui::Div {
        let look = &self.prefs;
        let size = f32::from(look.font_size);
        let colors = look.colors();
        let cursor = div()
            .bg(rgb(colors.cursor))
            .flex_none()
            .w(px(if look.cursor == 2 { 2. } else { size * 0.6 }))
            .h(px(if look.cursor == 3 { 2. } else { size * 1.18 }));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(5.))
            .bg(rgb(colors.base))
            .text_color(rgb(colors.foreground))
            .p(px(18.))
            .rounded(px(9.))
            .overflow_hidden()
            .font_family(look.font.clone())
            .text_size(px(size))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().text_color(rgb(colors.accent)).child("~/OreoTerm"))
                    .child("❯")
                    .child(cursor.when(look.cursor == 3, |d| d.self_end().mb(px(size * 0.18)))),
            )
            .child(div().truncate().child("Aa Bb Cc  0O 1Il  {} [] <>  #!"))
            .child(
                div()
                    .font_family(look.alternate.clone())
                    .truncate()
                    .child("终端字体  日本語  한글  π  →  ✓"),
            )
    }

    fn profile_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        self.profile_choice(None, cx)
    }

    fn profile_choice(&self, remote: Option<bool>, cx: &mut Context<Self>) -> gpui::Div {
        let p = &self.prefs;
        let (selected, title, id) = match remote {
            Some(true) => (
                p.remote_default_index(),
                tf!("新 SSH 连接", "New SSH connections"),
                "ssh-default",
            ),
            Some(false) => (
                p.local_default_index(),
                tf!("新本地标签", "New local tabs"),
                "local-default",
            ),
            None => (p.selected, tr("当前标签配置").into(), "prof"),
        };
        let mut profile_chips = div()
            .flex()
            .min_w_0()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .flex_wrap();
        for (i, prof) in p.profiles.iter().enumerate() {
            let label = p.profile_title(i);
            profile_chips = profile_chips.child(
                div()
                    .id((id, i))
                    .when(selected == i, |d| self.setting_target(id, d))
                    .role(gpui::Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_toggled((selected == i).into())
                    .tab_index(0)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|d| d.border_color(theme::accent_cyan()))
                    .flex_none()
                    .px(px(8.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .when(selected == i, |d| {
                        d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                    })
                    .when(selected != i, |d| {
                        d.text_color(theme::text_secondary())
                            .hover(|s| s.bg(theme::bg_hover()))
                    })
                    .gap(px(5.))
                    .child(
                        div()
                            .size(px(9.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border_strong())
                            .bg(rgb(prof.colors().base)),
                    )
                    .child(div().max_w(px(155.)).truncate().child(label))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Some(remote) = remote {
                            s.commit_settings_field(cx);
                            s.prefs.set_default_profile(remote, i);
                            s.save(cx, None);
                            cx.notify();
                        } else {
                            s.action(Action::Profile(i), w, cx);
                        }
                    })),
            );
        }
        if remote.is_some() {
            return row(title).child(profile_chips);
        }
        if p.profiles.len() > 1 {
            profile_chips = profile_chips.child(self.delete_profile_button(selected, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(row(title).child(profile_chips))
            .child(self.profile_scope(cx))
    }

    fn profile_rules(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let p = &self.prefs;
        let mut rules = section();
        for (id, kind, label, value, placeholder) in [
            (
                "rule-name",
                RuleKind::Name,
                tr("配置名称"),
                &p.name,
                tr("配置名"),
            ),
            (
                "rule-host",
                RuleKind::Host,
                tr("自动匹配主机"),
                &p.match_host,
                tr("例: prod*, *.internal"),
            ),
            (
                "rule-path",
                RuleKind::Path,
                tr("自动匹配路径"),
                &p.match_path,
                tr("例: ~/work, /srv/app"),
            ),
        ] {
            rules = rules.child(row(label).child(self.rule_chip(
                id,
                kind,
                value,
                placeholder,
                settings,
                cx,
            )));
        }
        rules.child(caption(tf!(
            "主机名完整匹配，* 可匹配任意字符。主机优先于路径，同类规则取首项。离开匹配目录后恢复之前的配置。",
            "Host names match exactly. Use * for a wildcard. Host rules take priority, then paths. The previous profile returns when a match ends."
        )))
    }

    fn background_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = &self.prefs;
        let percent = |value| {
            div()
                .w(px(44.))
                .text_right()
                .font_family(theme::mono_font())
                .child(format!("{value}%"))
        };
        let transparency = row(tr("背景透明度"))
            .child(self.slider_view(Slider::Transparency, cx))
            .child(percent(p.percent()))
            .child(self.switch("toggle", p.percent() > 0, Action::Toggle, cx));
        let blur = row(tr("原生磨砂 · 混合强度"))
            .child(self.settings_button("weaker", "−", false, Action::Strength(-10), cx))
            .child(self.settings_button("stronger", "＋", false, Action::Strength(10), cx))
            .child(self.slider_view(Slider::Blur, cx))
            .child(percent(p.blur_strength))
            .child(self.switch("blur", p.blur, Action::Blur, cx));
        section()
            .when(theme::reduce_transparency(), |d| {
                d.child(caption(tf!(
                    "系统已开启“降低透明度”。关闭后将恢复下方设置。",
                    "Reduce Transparency is on in macOS. These settings apply when you turn it off."
                )))
            })
            .child(transparency)
            .child(blur)
            .child(row(tr("保持 ANSI 底色不透明")).child(self.switch(
                "ansi",
                p.solid_ansi,
                Action::SolidAnsi,
                cx,
            )))
    }

    fn image_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = &self.prefs;
        let image = p
            .image
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr("选择图片…").into());
        let image_row = row(tr("背景图片"))
            .child(self.settings_button("pick", image, true, Action::Image, cx))
            .when(p.image.is_some(), |d| {
                d.child(self.settings_button("remove", tr("移除"), false, Action::RemoveImage, cx))
            });
        section().child(image_row).when(p.image.is_some(), |d| {
            d.child(
                row(tr("图片布局与不透明度"))
                    .child(self.settings_button("fit", tr(IMAGES[p.fit]), true, Action::Fit, cx))
                    .child(self.settings_button("dim", "−", false, Action::Mix(-5), cx))
                    .child(format!("{}%", p.opacity))
                    .child(self.settings_button("bright", "＋", false, Action::Mix(5), cx)),
            )
        })
    }

    fn appearance_controls(&self, settings: &Settings, cx: &mut Context<Self>) -> gpui::Div {
        let interface = section()
            .child(self.interface_row(cx))
            .child(self.language_row(cx));
        let terminal = section()
            .child(self.profile_row(cx))
            .child(self.scheme_picker(cx))
            .child(self.color_settings_link(cx));
        let defaults = section()
            .child(self.profile_choice(Some(false), cx))
            .child(self.profile_choice(Some(true), cx))
            .child(caption(tf!(
                "新标签优先使用匹配主机或路径的配置。分屏沿用当前标签配置。",
                "Host and path rules take priority. Splits keep their tab’s profile."
            )));
        let mut more = div().flex().items_center().gap(px(8.)).flex_wrap();
        for (kind, label) in [
            (
                Details::Profile,
                tf!("配置名称与自动匹配", "Profile name and matching"),
            ),
            (Details::Image, tr("背景图片").to_string()),
        ] {
            let expanded = settings.details == Some(kind);
            let chevron = if expanded {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            };
            more = more.child(
                button_base(div().id(("settings-details", kind as usize)), label.clone())
                    .aria_expanded(expanded)
                    .text_color(if expanded {
                        theme::accent_cyan()
                    } else {
                        theme::text_secondary()
                    })
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(7.))
                    .h(px(28.))
                    .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
                    .child(chevron.view(14.))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.commit_settings_field(cx);
                        if let Some(state) = &mut s.settings {
                            state.toggle_details(kind);
                            cx.notify();
                        }
                    })),
            );
        }
        sections()
            .child(interface)
            .child(terminal)
            .child(defaults)
            .child(self.background_controls(cx))
            .child(more)
            .when(settings.details == Some(Details::Profile), |d| {
                d.child(self.profile_rules(settings, cx))
            })
            .when(settings.details == Some(Details::Image), |d| {
                d.child(self.image_controls(cx))
            })
    }

    fn text_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = &self.prefs;
        let fonts = section()
            .child(row(tr("终端字体")).child(self.settings_button(
                "font",
                format!("{}  ›", p.font),
                true,
                Action::Font(false),
                cx,
            )))
            .child(row(tr("非 ASCII 字体")).child(self.settings_button(
                "alt",
                format!("{}  ›", p.alternate),
                true,
                Action::Font(true),
                cx,
            )));
        let size = row(tr("字号"))
            .child(self.settings_button("minus", "−", false, Action::Zoom(-1), cx))
            .child(format!("{} pt", p.font_size))
            .child(self.settings_button("plus", "＋", false, Action::Zoom(1), cx))
            .child(self.settings_button("reset-size", tr("重置"), false, Action::ResetZoom, cx));
        let scrollback = row(tr("回滚行数"))
            .child(self.settings_button("sb-minus", "−", false, Action::Scrollback(-1), cx))
            .child(
                div()
                    .min_w(px(72.))
                    .text_center()
                    .font_family(theme::mono_font())
                    .child(tf!("{} 行", "{} lines", p.scrollback)),
            )
            .child(self.settings_button("sb-plus", "＋", false, Action::Scrollback(1), cx));
        let cursor = row(tr("光标样式"))
            .child(self.settings_button(
                "cursor",
                format!("{}  ›", tr(CURSORS[p.cursor])),
                true,
                Action::Cursor,
                cx,
            ))
            .child(self.settings_button(
                "blink",
                if p.blink { tr("闪烁") } else { tr("常亮") },
                p.blink,
                Action::Blink,
                cx,
            ));
        sections()
            .child(section().child(self.profile_row(cx)))
            .child(fonts.child(size).child(scrollback).child(cursor))
            .child(self.font_preview())
    }

    fn session_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = &self.prefs;
        let panes = row(tr("当前分屏"))
            .child(self.settings_button("side", tr("左右分屏"), true, Action::Split(false), cx))
            .child(self.settings_button("stack", tr("上下分屏"), true, Action::Split(true), cx))
            .child(self.settings_button(
                "max",
                if self.maximized {
                    tr("还原")
                } else {
                    tr("放大")
                },
                false,
                Action::Maximize,
                cx,
            ));
        let sidebar = row(tr("SSH 侧栏"))
            .child(self.settings_button(
                "ssh-left",
                tr("左侧"),
                !p.ssh_sidebar_right,
                Action::SidebarRight(false),
                cx,
            ))
            .child(self.settings_button(
                "ssh-right",
                tr("右侧"),
                p.ssh_sidebar_right,
                Action::SidebarRight(true),
                cx,
            ));
        let restore = row(tr("恢复终端会话与窗口布局")).child(self.switch(
            "restore",
            p.restore,
            Action::Restore,
            cx,
        ));
        let debug = row(tr("调试模式"))
            .child(caption(self.prefs.shortcuts.label("debug_mode")))
            .child(
                self.switch("debug-mode", p.debug_mode, Action::DebugMode, cx)
                    .tooltip(super::hint(tf!(
                        "显示性能指标与实时日志",
                        "Show performance metrics and live logs"
                    ))),
            );
        sections()
            .child(section().child(panes).child(rule()).child(sidebar))
            .child(section().child(restore)
                .child(caption(tr("启用后，退出应用会保留后台终端进程和最近输出，最长 24 小时。关闭单个分屏仍会结束它的进程。")))
                .child(rule())
                .child(row(tf!("无法判断任务状态时，关闭前询问", "Ask before closing when job status is unknown"))
                    .child(self.switch("protect-unknown", p.confirm_unknown, Action::ProtectUnknown, cx)))
                .child(rule()).child(debug))
            .when(!self.show_files, |d| {
                let mut tools = row(tr("终端工具")).flex_wrap();
                for (id, label, action) in [
                    ("global", tr("全局搜索"), Action::Tool(Tool::Global)),
                    ("hist", tr("历史"), Action::Tool(Tool::History)),
                    ("dirs", tr("目录"), Action::Tool(Tool::Dirs)),
                    ("complete", tr("补全"), Action::Tool(Tool::Complete)),
                    ("paste-hist", tr("粘贴历史"), Action::Tool(Tool::PasteHistory)),
                    ("copy-mode", tr("复制模式"), Action::CopyMode),
                ] {
                    tools = tools.child(self.settings_button(id, label, false, action, cx));
                }
                d.child(section().child(tools))
            })
    }

    pub(super) fn settings_view(
        &self,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let keys = settings.page == Page::Shortcuts;
        let mappings = keys && settings.keys.mapping_page;
        let editing_mapping = mappings && settings.keys.draft.is_some();
        let body = if let Some(alt) = settings.font {
            let source = if settings.font_mono_only {
                self.mono_fonts.as_deref().unwrap_or(&self.fonts)
            } else {
                &self.fonts
            };
            let q = settings.font_query.to_ascii_lowercase();
            let filtered: Vec<&String> = source
                .iter()
                .filter(|name| q.is_empty() || name.to_ascii_lowercase().contains(&q))
                .collect();
            let current = if alt {
                &self.prefs.alternate
            } else {
                &self.prefs.font
            };
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::border_glow())
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .text_color(if settings.font_query.is_empty() {
                                    theme::text_muted()
                                } else {
                                    theme::text_primary()
                                })
                                .truncate()
                                .relative()
                                .child(Self::input_anchor(cx))
                                .child(
                                    if settings.font_query.is_empty()
                                        && self.settings_marked.is_empty()
                                    {
                                        tr("输入字体名筛选… (Esc 返回)").into()
                                    } else {
                                        format!("{}{}▏", settings.font_query, self.settings_marked)
                                    },
                                ),
                        )
                        .child(
                            button_base(div().id("font-mono-toggle"), tr("仅等宽"))
                                .role(gpui::Role::CheckBox)
                                .aria_toggled(settings.font_mono_only.into())
                                .flex_none()
                                .px(px(8.))
                                .h(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .when(settings.font_mono_only, |d| {
                                    d.bg(theme::bg_selected())
                                        .border_1()
                                        .border_color(theme::border_glow())
                                        .text_color(theme::accent_cyan())
                                })
                                .when(!settings.font_mono_only, |d| {
                                    d.bg(theme::bg_elevated())
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .text_color(theme::text_secondary())
                                })
                                .child(if settings.font_mono_only {
                                    tr("仅等宽")
                                } else {
                                    tr("全部字体")
                                })
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some(st) = s.settings.as_mut() {
                                        st.font_mono_only = !st.font_mono_only;
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(tf!(
                            "匹配 {} 款字体 · 当前: {current}",
                            "{} matches · Current font: {current}",
                            filtered.len()
                        )),
                )
                .children(filtered.into_iter().enumerate().map(|(i, font)| {
                    let face = font.clone();
                    let active = font == current;
                    button_base(div().id(("font", i)), font.clone())
                        .role(gpui::Role::RadioButton)
                        .aria_toggled(active.into())
                        .flex_none()
                        .h(px(30.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .when(active, |d| {
                            d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                        })
                        .hover(|d| d.bg(theme::bg_hover()))
                        .child(font.clone())
                        .when(active, |d| d.child("✓"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.action(Action::Face(alt, face.clone()), w, cx)
                        }))
                }))
                .into_any_element()
        } else if settings.page == Page::Colors {
            self.color_panel(settings, cx).into_any_element()
        } else if settings.page == Page::Sessions {
            self.session_controls(cx).into_any_element()
        } else if settings.page == Page::Text {
            self.text_controls(cx).into_any_element()
        } else if settings.page == Page::Status {
            self.status_panel(cx).into_any_element()
        } else if settings.page == Page::Mcp {
            self.mcp_settings(settings, cx).into_any_element()
        } else if mappings {
            self.mapping_list(&settings.keys, cx).into_any_element()
        } else if keys {
            self.shortcut_list(settings, cx).into_any_element()
        } else {
            self.appearance_controls(settings, cx).into_any_element()
        };
        let mut navigation = div()
            .id("settings-categories")
            .role(gpui::Role::TabList)
            .aria_label(tr("OreoTerm 设置"))
            .aria_orientation(gpui::Orientation::Horizontal)
            .w_full()
            .h(px(62.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .bg(theme::bg_sidebar())
            .border_b_1()
            .border_color(theme::border());
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let (icon, label) = page.category();
            let active = settings.page == page;
            navigation = navigation.child(
                button_base(div().id(("settings-category", page as usize)), label)
                    .role(gpui::Role::Tab)
                    .when(page == Page::Mcp, |d| self.setting_target("mcp", d))
                    .aria_selected(active)
                    .h(px(50.))
                    .min_w(px(82.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap(px(3.))
                    .px(px(10.))
                    .text_size(px(12.))
                    .rounded(px(9.))
                    .child(icon.view(19.).text_color(if active {
                        theme::accent_cyan()
                    } else {
                        theme::text_muted()
                    }))
                    .when(active, |d| {
                        d.bg(theme::bg_selected())
                            .text_color(theme::accent_cyan())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| {
                        d.text_color(theme::text_secondary())
                            .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
                    })
                    .child(label)
                    .on_key_down(cx.listener(move |s, event: &gpui::KeyDownEvent, w, cx| {
                        let key = event.keystroke.key.as_str();
                        let Some(next) = Page::adjacent(i, key) else {
                            return;
                        };
                        if key == "left" {
                            w.focus_prev(cx);
                        } else {
                            w.focus_next(cx);
                        }
                        s.select_settings_page(next, cx);
                        cx.stop_propagation();
                        w.prevent_default();
                    }))
                    .on_click(cx.listener(move |s, _, _, cx| s.select_settings_page(page, cx))),
            );
        }
        if !editing_mapping && !settings.colors.editing() && settings.keys.recording.is_none() {
            let title = tf!("搜索所有设置", "Search all settings");
            navigation = navigation.child(
                button_base(div().id("settings-search"), title.clone())
                    .aria_keyshortcuts(self.prefs.shortcuts.label("settings_search"))
                    .tooltip(super::hint(
                        self.prefs.shortcuts.hint("settings_search", &title),
                    ))
                    .rounded(px(7.))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(Icon::Search.view(17.))
                    .on_click(cx.listener(|s, _, w, cx| s.open_finder(w, cx))),
            );
        }
        let warning = self.error.as_ref().or(settings.keys.warning.as_ref());
        let message = warning.cloned().or_else(|| {
            (settings.keys.recording.is_some() || editing_mapping).then(|| settings.keys.hint())
        });
        let header = div()
            .flex_none()
            .h(px(30.))
            .mb(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .when_some(settings.keys.draft.as_ref(), |d, draft| {
                d.child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(draft.title()),
                )
            })
            .when(keys && !editing_mapping, |d| {
                d.child(self.mapping_tabs(&settings.keys, cx))
            })
            .when(mappings && !editing_mapping, |d| {
                d.child(self.new_mapping_button(cx))
            })
            .when(keys && !mappings, |d| {
                d.child(
                    button_base(div().id("reset-keys"), tr("恢复默认"))
                        .cursor_pointer()
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_color(theme::text_secondary())
                        .hover(|d| d.bg(theme::bg_hover()))
                        .child(Icon::Undo.view(15.))
                        .child(tr("恢复默认"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            cx.stop_propagation();
                            s.reset_keys(cx);
                        })),
                )
            });
        let scroll_id = if let Some(guide) = settings.guide {
            Page::ALL.len() + 2 + guide.index()
        } else if settings.font.is_some() {
            Page::ALL.len()
        } else if settings.colors.editing() {
            Page::ALL.len() + 1
        } else {
            settings.page as usize
        };
        let content = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .px(px(24.))
            .pt(px(12.))
            .when(keys, |d| d.child(header))
            .when(keys && !mappings, |d| {
                d.child(self.key_filters(&settings.keys, cx))
            })
            .child(
                div()
                    .id((
                        if editing_mapping {
                            "mapping-editor"
                        } else if mappings {
                            "mapping-list"
                        } else {
                            "settings-body"
                        },
                        scroll_id,
                    ))
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&settings.scroll)
                    .overflow_y_scroll()
                    .child(div().pb(px(10.)).child(body)),
            )
            .when_some(message, |d, message| {
                d.child(
                    div()
                        .id("settings-feedback")
                        .role(if warning.is_some() {
                            gpui::Role::Alert
                        } else {
                            gpui::Role::Status
                        })
                        .aria_label(message.clone())
                        .flex_none()
                        .py(px(9.))
                        .border_t_1()
                        .border_color(theme::border())
                        .text_size(px(12.))
                        .text_color(if warning.is_some() {
                            theme::accent_amber()
                        } else {
                            theme::text_secondary()
                        })
                        .child(message),
                )
            });
        div()
            .size_full()
            .bg(theme::bg_surface())
            .flex()
            .flex_col()
            .child(navigation)
            .child(if let Some(finder) = &settings.finder {
                self.finder_view(finder, cx)
            } else {
                content
            })
    }
}

fn profile_label(name: &str) -> &str {
    if crate::i18n::english()
        && let Some(preset) = theme::SCHEMES.iter().find(|p| p.name == name)
    {
        preset.name_en
    } else {
        name
    }
}

fn rule() -> gpui::Div {
    div().h(px(1.)).flex_none().bg(theme::border()).my(px(4.))
}

fn row(name: impl Into<gpui::SharedString>) -> gpui::Div {
    let name = name.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .min_h(px(32.))
        .gap(px(10.))
        .child(div().flex_none().child(name))
        .child(div().flex_1())
}

fn sections() -> gpui::Div {
    div().flex().flex_col().gap(px(8.))
}

fn caption(text: impl Into<gpui::SharedString>) -> gpui::Div {
    let text = text.into();
    div()
        .text_size(px(12.))
        .text_color(theme::text_secondary())
        .child(text)
}

fn section() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(4.))
        .px(px(14.))
        .py(px(6.))
        .rounded(px(10.))
        .bg(theme::bg_base())
        .border_1()
        .border_color(theme::border())
}

pub(super) fn switch_control(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    button_base(div().id(id), label)
        .role(gpui::Role::Switch)
        .aria_toggled(enabled.into())
        .flex_none()
        .w(px(36.))
        .h(px(22.))
        .p(px(2.))
        .rounded_full()
        .flex()
        .items_center()
        .bg(if enabled {
            theme::accent_cyan()
        } else {
            theme::border_strong()
        })
        .focus_visible(|d| d.border_color(theme::text_primary()))
        .when(enabled, |d| d.justify_end())
        .hover(|d| d.opacity(0.88))
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(rgb(0xffffff))
                .shadow_sm(),
        )
}

fn button_base(
    node: gpui::Stateful<gpui::Div>,
    label: impl Into<gpui::SharedString>,
) -> gpui::Stateful<gpui::Div> {
    node.role(gpui::Role::Button)
        .aria_label(label)
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|d| d.border_color(theme::accent_cyan()))
        .cursor_pointer()
        .active(|d| d.opacity(0.78))
}

fn segmented(label: impl Into<gpui::SharedString>) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    div()
        .id(label.clone())
        .role(gpui::Role::RadioGroup)
        .aria_label(label)
        .flex()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(8.))
        .bg(theme::bg_active())
}

fn segment(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    button_base(div().id(id), label.clone())
        .role(gpui::Role::RadioButton)
        .aria_toggled(selected.into())
        .px(px(12.))
        .h(px(26.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .when(selected, |d| {
            d.bg(theme::bg_elevated())
                .text_color(theme::text_primary())
                .shadow_sm()
        })
        .when(!selected, |d| {
            d.text_color(theme::text_secondary())
                .hover(|d| d.bg(theme::bg_hover()))
        })
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{super::Preferences, Details, Page, Settings, Slider};

    #[test]
    fn category_keys_move_in_visible_order_and_stop_at_the_ends() {
        assert_eq!(Page::ALL.len(), 7);
        assert_eq!(Page::adjacent(0, "left"), None);
        assert_eq!(Page::adjacent(Page::ALL.len() - 1, "right"), None);
        assert_eq!(Page::adjacent(1, "tab"), None);
        for (i, pages) in Page::ALL.windows(2).enumerate() {
            assert_eq!(Page::adjacent(i, "right"), Some(pages[1]));
            assert_eq!(Page::adjacent(i + 1, "left"), Some(pages[0]));
        }
    }

    #[test]
    fn optional_appearance_controls_open_one_at_a_time() {
        let mut state = Settings::default();
        assert!(state.details.is_none());
        state.toggle_details(Details::Profile);
        assert!(state.details == Some(Details::Profile));
        state.toggle_details(Details::Image);
        assert!(state.details == Some(Details::Image));
        state.toggle_details(Details::Image);
        assert!(state.details.is_none());
        for key in ["home", "pageup", "pagedown", "end"] {
            assert!(state.scroll_page(key));
        }
        assert!(!state.scroll_page("tab"));
        assert!(!state.scroll_page("enter"));
    }

    #[test]
    fn slider_changes_apply_only_to_the_active_profile_and_effect() {
        let mut prefs = Preferences::default();
        prefs.profiles[1].transparency = 5;
        prefs.opaque = true;
        prefs.blur = false;
        prefs.blur_strength = 70;
        Slider::Transparency.set(&mut prefs, 30);
        assert_eq!(prefs.percent(), 30);
        assert_eq!(prefs.blur_strength, 70);
        assert!(!prefs.blur);
        Slider::Blur.set(&mut prefs, 47);
        assert_eq!(prefs.percent(), 30);
        assert_eq!(prefs.blur_strength, 47);
        assert!(prefs.blur);
        Slider::Blur.set(&mut prefs, 0);
        assert!(!prefs.blur);
        prefs.selected = 1;
        assert_eq!(prefs.percent(), 5);
        assert_eq!(prefs.blur_strength, 80);
    }
}
