use crate::i18n::tr;
use super::{Action, Workspace, appearance::*, tools::Tool};
use crate::{icons::Icon, theme};
use gpui::{
    App, Bounds, Context, KeyBinding, Keystroke, Menu, MenuItem, MouseButton, Window, canvas, div,
    prelude::*, px, rgb, rgba,
};
use serde::{Deserialize, Serialize};

gpui::actions!(oreoterm, [ShowSettings, ToggleDebugMode, Quit]);

pub fn install_menu(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-,", ShowSettings, None),
        KeyBinding::new("cmd-alt-i", ToggleDebugMode, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    update_menu(cx);
}

fn update_menu(cx: &mut App) {
    cx.set_menus([Menu::new("OreoTerm").items([
        MenuItem::action(tr("设置…"), ShowSettings),
        MenuItem::action(tr("调试模式"), ToggleDebugMode),
        MenuItem::separator(),
        MenuItem::action(tr("退出 OreoTerm"), Quit),
    ])]);
}

const COMMANDS: [(&str, Action, char); 8] = [
    ("新建标签", Action::Tab, 't'),
    ("关闭分屏或标签", Action::Close, 'w'),
    ("左右分屏", Action::Split(false), 'd'),
    ("上下分屏", Action::Split(true), 'D'),
    ("切换透明背景", Action::Toggle, 'u'),
    ("终端内查找", Action::Find, 'f'),
    ("切换文件传输", Action::Files, 'F'),
    ("显示或隐藏传输进度", Action::Progress, 'j'),
];

/// Uppercase denotes Shift in addition to Command.
#[derive(Serialize, Deserialize, Copy, Clone)]
pub(super) struct Shortcuts([char; COMMANDS.len()]);

impl Default for Shortcuts {
    fn default() -> Self {
        Self(COMMANDS.map(|(_, _, key)| key))
    }
}

fn chord(ks: &Keystroke) -> Option<char> {
    let m = ks.modifiers;
    if !m.platform || m.control || m.alt || ks.key.len() != 1 {
        return None;
    }
    let key = ks.key.chars().next()?.to_ascii_lowercase();
    key.is_ascii_alphabetic().then_some(if m.shift {
        key.to_ascii_uppercase()
    } else {
        key
    })
}

impl Shortcuts {
    pub(super) fn valid(&self) -> bool {
        self.0.iter().enumerate().all(|(i, k)| {
            k.is_ascii_alphabetic() && !"acvkhmqrGIOCHVPL".contains(*k) && !self.0[..i].contains(k)
        })
    }

    pub(super) fn action(&self, ks: &Keystroke, files: bool) -> Option<Action> {
        let key = chord(ks)?;
        let i = self.0.iter().position(|&k| k == key)?;
        let action = COMMANDS[i].1.clone();
        if files && matches!(action, Action::Find | Action::Toggle | Action::Split(_)) {
            return None;
        }
        Some(action)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleKind {
    Name,
    Host,
    Path,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Appearance,
    Text,
    Sessions,
    Shortcuts,
    Mcp,
}

#[derive(Default)]
pub(super) struct Settings {
    pub(super) input_bounds: Option<Bounds<gpui::Pixels>>,
    pub(super) font: Option<bool>,
    pub(super) font_query: String,
    pub(super) font_mono_only: bool,
    pub(super) editing_field: Option<(RuleKind, String)>,
    page: Page,
    recording: Option<usize>,
    mcp_copied: Option<super::mcp::Config>,
    warning: Option<&'static str>,
}

// Keep one preferences window for the lifetime of the workspace. AppKit may
// still deliver key-up and modifier events after the window leaves the screen.
fn hide_settings(window: &mut Window, cx: &App) -> bool {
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

struct SettingsWindow {
    owner: gpui::WeakEntity<Workspace>,
    focus: gpui::FocusHandle,
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let Ok(view) = self.owner.update(cx, |s, cx| {
            theme::activate(s.prefs.scheme);
            let state = s.settings.as_ref().expect("settings window state");
            let owner = cx.weak_entity();
            let input_focus = focus.clone();
            div()
                .size_full()
                .relative()
                .track_focus(&focus)
                .font_family(".SystemUIFont")
                .text_color(theme::text_primary())
                .text_size(px(13.))
                .on_action(cx.listener(|_, _: &ShowSettings, w, _| w.activate_window()))
                .on_action(
                    cx.listener(|s, _: &ToggleDebugMode, w, cx| s.action(Action::DebugMode, w, cx)),
                )
                .capture_key_down(cx.listener(Self::handle_key))
                .on_mouse_move(cx.listener(|s, e: &gpui::MouseMoveEvent, w, cx| {
                    if s.sliding {
                        if e.pressed_button == Some(MouseButton::Left) {
                            s.set_slider(e.position.x, w, cx);
                        } else {
                            s.finish_slider(cx);
                        }
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|s, _, _, cx| s.finish_slider(cx)),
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
        let ks = &ev.keystroke;
        if ks.modifiers.platform
            && (ks.key == "q" || ks.key == "," || (ks.modifiers.alt && ks.key == "i"))
        {
            return;
        }
        if !s.settings_marked.is_empty() {
            return;
        }
        s.settings_key(ks, w, cx);
        let editing = s
            .settings
            .as_ref()
            .is_some_and(|st| st.font.is_some() || st.editing_field.is_some());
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
        self.commit_settings_field(cx);
        self.finish_slider(cx);
        self.show_settings(cx);
        if let Some(settings) = &mut self.settings {
            *settings = Settings { page: Page::Mcp, ..Default::default() };
        }
        self.settings_marked.clear();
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
        self.settings = Some(Settings::default());
        self.settings_marked.clear();
        self.error = None;
        let owner = cx.weak_entity();
        let main_id = self.main_window.window_id();
        let bounds = Bounds::centered(None, gpui::size(px(736.), px(670.)), cx);
        let task = cx.open_window(
            gpui::WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(tr("OreoTerm 设置").into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                window_min_size: Some(gpui::size(px(640.), px(440.))),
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
                    SettingsWindow { owner, focus }
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.settings = None;
                    s.settings_window = None;
                    s.error = Some(tf!("无法打开设置窗口 · {e}", "Could not open Settings · {e}"));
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
        if let Some((_, buf)) = settings.editing_field.as_mut() {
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
        if ks.modifiers.platform && ks.key == "w" && settings.recording.is_none() {
            self.action(Action::Settings, w, cx);
            return;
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
            if settings.recording.take().is_some() {
                settings.warning = None;
                cx.notify();
            } else {
                self.action(Action::Settings, w, cx);
            }
            return;
        }
        if let Some(i) = settings.recording {
            let mut keys = self.prefs.shortcuts;
            if let Some(k) = chord(ks) {
                keys.0[i] = k;
                if keys.valid() {
                    settings.recording = None;
                    settings.warning = None;
                    self.prefs.shortcuts = keys;
                    self.save(cx, None);
                } else {
                    settings.warning = Some(tr("组合键已占用，请换一个字母。"));
                }
            } else {
                settings.warning = Some(tr("请按 ⌘ 或 ⌘⇧ 加一个英文字母。"));
            }
            cx.notify();
        }
    }

    pub(super) fn slider_view(
        &self,
        width_px: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let pct = self.prefs.percent();
        div()
            .id("transparency")
            .w(px(width_px))
            .flex_none()
            .h(px(28.))
            .cursor_pointer()
            .flex()
            .items_center()
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        entity.update(cx, |s, _| s.slider = b);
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
                        for (r, color) in [(6., theme::accent_cyan()), (4., theme::bg_elevated())] {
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
                cx.listener(|s, e: &gpui::MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    s.sliding = true;
                    s.set_slider(e.position.x, w, cx)
                }),
            )
    }

    fn shortcut_list(
        &self,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut list = div().flex().flex_col().gap(px(4.));
        for (i, (name, _, _)) in COMMANDS.iter().enumerate() {
            let k = self.prefs.shortcuts.0[i];
            let recording = settings.recording == Some(i);
            let label = if recording {
                tr("请按组合键…").to_owned()
            } else {
                format!(
                    "⌘{}{}",
                    if k.is_uppercase() { "⇧" } else { "" },
                    k.to_ascii_uppercase()
                )
            };
            list = list.child(
                row(tr(name)).child(
                    div()
                        .id(("record", i))
                        .w(px(112.))
                        .h(px(26.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(theme::bg_elevated())
                        .text_color(if recording { theme::accent_cyan() } else { theme::text_primary() })
                        .hover(|d| d.bg(theme::bg_hover()))
                        .child(label)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, _, cx| {
                                let settings = s.settings.as_mut().unwrap();
                                settings.recording = Some(i);
                                settings.warning = None;
                                cx.notify();
                            }),
                        ),
                ),
            );
        }
        list.child(
            div()
                .mt(px(10.))
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child(tr("⌘1–9 选择标签　⌘[ / ] 切换分屏　⌘+ / − / 0 调整字号")),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child(tr("⌘A / C / V 全选、复制、粘贴　⌘K 清屏　⌘, 打开设置")),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child(tr("⌘⇧G 全局搜索　⌘R 命令历史　⌘⇧P 历史目录　⌘; 补全　⌘↵ 放大或还原")),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child(tr("⌘⇧C 复制模式　⌘⇧H 粘贴历史　⌘⇧V 编辑后粘贴　⌘+Click 打开链接/路径")),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child(tr("⌘⇧↑/↓ 跳转提示符　⌘⇧L 选命令输出　⌘⇧I Shell 集成　⌘⇧O 打开当前目录　⌥⌘I 调试模式")),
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
        canvas(|_, _, _| (), move |bounds, _, _, cx| {
            let _ = owner.update(cx, |s, _| {
                if let Some(state) = s.settings.as_mut() {
                    state.input_bounds = Some(bounds);
                }
            });
        }).absolute().inset_0()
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
                    if kind == RuleKind::Name { profile_label(value) } else { value }.to_owned()
                }
            });
        let initial = value.to_owned();
        let active = editing.is_some();
        let muted = editing.is_none() && value.is_empty();
        div()
            .id(id)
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    s.commit_settings_field(cx);
                    if let Some(st) = s.settings.as_mut() {
                        st.editing_field = Some((kind, initial.clone()));
                        st.font = None;
                        cx.notify();
                    }
                }),
            )
    }

    fn language_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use crate::i18n::Language;
        let mut options = div().flex().gap(px(6.));
        for (lang, label) in [(Language::Chinese, "简体中文"), (Language::English, "English")] {
            options = options.child(
                div().id(label).px(px(12.)).py(px(5.)).rounded(px(6.)).cursor_pointer()
                    .when(self.prefs.language == lang, |d| d.bg(theme::bg_selected()).text_color(theme::accent_cyan()))
                    .hover(|d| d.bg(theme::bg_hover())).child(label)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |s, _, w, cx| {
                        if s.prefs.language == lang { return; }
                        s.commit_settings_field(cx);
                        s.prefs.language = lang;
                        lang.activate();
                        s.save(cx, None);
                        w.set_window_title(tr("OreoTerm 设置"));
                        update_menu(cx);
                        cx.refresh_windows();
                        cx.notify();
                    })),
            );
        }
        row(tr("语言")).child(options)
    }

    fn scheme_picker(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut cards = div().flex().gap(px(8.)).w_full().flex_none();
        // Display the default first without changing persisted scheme IDs.
        for i in [theme::ITERM, 0, 1, 2, 3] {
            let colors = theme::scheme(i);
            let selected = self.prefs.scheme == i;
            cards = cards.child(
                div()
                    .id(("scheme", i))
                    .flex_1().min_w_0().flex().flex_col().gap(px(8.))
                    .p(px(9.)).rounded(px(9.))
                    .bg(rgb(colors.base)).border_2()
                    .border_color(if selected { theme::accent_cyan() } else { theme::border() })
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme::accent_cyan()))
                    .child(div().flex().items_center().justify_between()
                        .text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(colors.foreground))
                        .child(tr(colors.name))
                        .when(selected, |d| d.child(Icon::Check.view(15.).text_color(rgb(colors.accent)))))
                    .child(div().flex().items_center().gap(px(4.))
                        .font_family(theme::mono_font()).text_size(px(12.))
                        .text_color(rgb(colors.foreground))
                        .child(div().text_color(rgb(colors.accent)).child("❯"))
                        .child("ls -a")
                        .child(div().w(px(6.)).h(px(12.)).bg(rgb(colors.cursor))))
                    .child(div().flex().gap(px(3.)).children(
                        colors.ansi[9..15].iter().map(|&c| div().flex_1().h(px(5.)).rounded(px(2.)).bg(rgb(c)))
                    ))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.action(Action::Scheme(i), w, cx);
                    })),
            );
        }
        cards
    }

    fn appearance_controls(
        &self,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &self.prefs;
        let selected = p.selected.min(p.profiles.len() - 1);
        let state = |on| if on { tr("开启") } else if crate::i18n::english() { "Off" } else { "关闭" };
        let image = p
            .image
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr("选择图片…").into());
        let mut profile_chips = div().flex().min_w_0().items_center().justify_end().gap(px(4.)).flex_wrap();
        for (i, prof) in p.profiles.iter().enumerate() {
            let label = profile_label(&prof.name).to_owned();
            profile_chips = profile_chips.child(
                div()
                    .id(("prof", i))
                    .flex_none()
                    .px(px(8.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .when(selected == i, |d| {
                        d.bg(theme::bg_selected())
                            .border_1()
                            .border_color(theme::border_glow())
                            .text_color(theme::accent_cyan())
                    })
                    .when(selected != i, |d| {
                        d.text_color(theme::text_secondary())
                            .hover(|s| s.bg(theme::bg_hover()))
                    })
                    .child(div().max_w(px(155.)).truncate().child(label))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.action(Action::Profile(i), w, cx)
                        }),
                    ),
            );
        }
        profile_chips = profile_chips
            .child(self.button("prof-add", "＋", false, Action::NewProfile, cx))
            .when(p.profiles.len() > 1, |d| {
                d.child(self.button(
                    "prof-del",
                    tr("删除"),
                    false,
                    Action::DeleteProfile(selected),
                    cx,
                ))
            });
        div().flex().flex_col().gap(px(6.))
            .when(settings.page == Page::Appearance, |d| d.child(self.language_row(cx)).child(rule()))
            .when(settings.page != Page::Sessions, |d| d
                .child(row(tr("当前标签配置")).child(profile_chips))
                .child(rule()))
            .when(settings.page == Page::Appearance, |d| d
            .child(div().flex().items_center().justify_between().text_size(px(12.)).text_color(theme::text_secondary())
                .child(tr("配色方案"))
                .child(div().font_family(theme::mono_font()).text_color(theme::accent_cyan())
                    .child(format!("{}   #{:06X}", tr(p.colors().name), p.colors().base))))
            .child(self.scheme_picker(cx))
            .child(rule())
            .child(row(tr("配置名称")).child(self.rule_chip(
                "rule-name",
                RuleKind::Name,
                &p.name,
                tr("配置名"),
                settings,
                cx,
            )))
            .child(row(tr("自动匹配主机")).child(self.rule_chip(
                "rule-host",
                RuleKind::Host,
                &p.match_host,
                tr("例: prod*, *.internal"),
                settings,
                cx,
            )))
            .child(row(tr("自动匹配路径")).child(self.rule_chip(
                "rule-path",
                RuleKind::Path,
                &p.match_path,
                tr("例: ~/work, /srv/app"),
                settings,
                cx,
            )))
            .child(rule())
            .child(row(tr("背景透明度"))
                .child(self.button("toggle",state(p.percent()>0),p.percent()>0,Action::Toggle,cx))
                .child(self.slider_view(174.,cx))
                .child(div().ml(px(6.)).w(px(44.)).text_right().font_family(theme::mono_font()).text_color(theme::accent_cyan()).child(format!("{}%",p.percent()))))
            .child(row(tr("原生磨砂 · 混合强度"))
                .child(self.button("blur",state(p.blur),p.blur,Action::Blur,cx))
                .child(self.button("weaker","−",false,Action::Strength(-10),cx))
                .child(format!("{}%",p.blur_strength))
                .child(self.button("stronger","＋",false,Action::Strength(10),cx)))
            .child(row(tr("保持 ANSI 底色不透明")).child(self.button("ansi",state(p.solid_ansi),p.solid_ansi,Action::SolidAnsi,cx)))
            .child(row(tr("背景图片")).child(div().max_w(px(260.)).truncate().child(self.button("pick",image,true,Action::Image,cx)))
                .when(p.image.is_some(),|d|d.child(self.button("remove",tr("移除"),false,Action::RemoveImage,cx))))
            .when(p.image.is_some(),|d|d.child(row(tr("图片布局与不透明度"))
                .child(self.button("fit",tr(IMAGES[p.fit]),true,Action::Fit,cx))
                .child(self.button("dim","−",false,Action::Mix(-5),cx)).child(format!("{}%",p.opacity))
                .child(self.button("bright","＋",false,Action::Mix(5),cx))))
            )
            .when(settings.page == Page::Text, |d| d
            .child(row(tr("终端字体")).child(self.button("font",format!("{}  ›",p.font),true,Action::Font(false),cx)))
            .child(row(tr("非 ASCII 字体")).child(self.button("alt",format!("{}  ›",p.alternate),true,Action::Font(true),cx)))
            .child(row(tr("字号")).child(self.button("minus","−",false,Action::Zoom(-1),cx)).child(format!("{} pt",p.font_size))
                .child(self.button("plus","＋",false,Action::Zoom(1),cx)).child(self.button("reset-size",tr("重置"),false,Action::ResetZoom,cx)))
            .child(row(tr("回滚行数"))
                .child(self.button("sb-minus","−",false,Action::Scrollback(-1),cx))
                .child(div().min_w(px(72.)).text_center().font_family(theme::mono_font()).child(tf!("{} 行", "{} lines",p.scrollback)))
                .child(self.button("sb-plus","＋",false,Action::Scrollback(1),cx)))
            .child(row(tr("光标样式")).child(self.button("cursor",format!("{}  ›",tr(CURSORS[p.cursor])),true,Action::Cursor,cx))
                .child(self.button("blink",if p.blink{tr("闪烁")}else{tr("常亮")},p.blink,Action::Blink,cx)))
            )
            .when(settings.page == Page::Sessions, |d| d
            .child(row(tr("当前分屏")).child(self.button("side",tr("左右分屏"),true,Action::Split(false),cx))
                .child(self.button("stack",tr("上下分屏"),true,Action::Split(true),cx))
                .child(self.button("max",if self.maximized{tr("还原")}else{tr("放大")},false,Action::Maximize,cx)))
            .child(rule())
            .child(row(tr("SSH 侧栏  ⌥⌘S"))
                .child(self.button("ssh-left",tr("左侧"),!p.ssh_sidebar_right,Action::SidebarRight(false),cx))
                .child(self.button("ssh-right",tr("右侧"),p.ssh_sidebar_right,Action::SidebarRight(true),cx)))
            .child(row(tr("恢复终端会话与窗口布局")).child(self.button("restore",state(p.restore),p.restore,Action::Restore,cx)))
            .child(div().text_size(px(12.)).text_color(theme::text_secondary()).child(tr("启用后，退出应用会保留后台终端进程和最近输出，最长 24 小时。关闭单个分屏仍会结束它的进程。")))
            .child(rule())
            .child(row(tr("调试模式")).child(self.button("debug-mode",state(p.debug_mode),p.debug_mode,Action::DebugMode,cx)))
            .child(div().text_size(px(12.)).text_color(theme::text_secondary()).child(tr("开启后在窗口右上角显示 CPU、内存、FPS 等性能指标，并可点击下拉展开实时日志（快捷键 ⌥⌘I）。")))
            .child(rule())
            .when(!self.show_files,|d|d.child(row(tr("终端工具")).flex_wrap()
                .child(self.button("global",tr("全局搜索"),false,Action::Tool(Tool::Global),cx))
                .child(self.button("hist",tr("历史"),false,Action::Tool(Tool::History),cx))
                .child(self.button("dirs",tr("目录"),false,Action::Tool(Tool::Dirs),cx))
                .child(self.button("complete",tr("补全"),false,Action::Tool(Tool::Complete),cx))
                .child(self.button("paste-hist",tr("粘贴历史"),false,Action::Tool(Tool::PasteHistory),cx))
                .child(self.button("copy-mode",tr("复制模式"),false,Action::CopyMode,cx)))))
    }
    fn mcp_settings(&self, settings: &Settings, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use super::mcp::{Access, Config};
        let copy = |kind: Config, label: &'static str| {
            div()
                .id(label)
                .px(px(9.))
                .py(px(5.))
                .rounded(px(6.))
                .bg(theme::bg_elevated())
                .text_color(theme::accent_cyan())
                .cursor_pointer()
                .hover(|d| d.bg(theme::bg_hover()))
                .child(if settings.mcp_copied == Some(kind) { tr("已复制") } else { label })
                .on_mouse_down(MouseButton::Left, cx.listener(move |s, _, _, cx| {
                    match kind.copy_text(s.mcp_http.as_ref()) {
                        Ok(text) => {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            if let Some(st) = &mut s.settings {
                                st.mcp_copied = Some(kind);
                            }
                            s.error = None;
                        }
                        Err(e) => s.error = Some(e.to_string()),
                    }
                    cx.notify();
                }))
        };
        let enabled = self.mcp_http.is_some();
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(row("stdio")
                .child(copy(Config::Json, tr("通用 JSON")))
                .child(copy(Config::VsCode, "VS Code"))
                .child(copy(Config::Toml, "Codex TOML"))
                .child(copy(Config::Path, tr("复制路径"))))
            .child(div().text_size(px(12.)).text_color(theme::text_secondary())
                .child(tr("点击复制客户端配置。手动配置时，命令填可执行文件路径，参数填 --mcp。")))
            .child(rule())
            .child(row("Streamable HTTP")
                .when(enabled, |d| d
                    .child(copy(Config::Url, tr("复制 URL")))
                    .child(copy(Config::Token, tr("复制令牌"))))
                .child(div().id("mcp-http").cursor_pointer().px(px(9.)).py(px(5.))
                    .rounded(px(6.)).bg(theme::bg_elevated())
                    .text_color(if enabled { theme::accent_amber() } else { theme::accent_cyan() })
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(if enabled { tr("停止服务") } else { tr("开启本机服务") })
                    .on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, cx| {
                        s.error = s.toggle_mcp_http(cx).err().map(|e| format!("MCP · {e}"));
                        if let Some(st) = &mut s.settings {
                            st.mcp_copied = None;
                        }
                        cx.notify();
                    }))))
            .when_some(self.mcp_http.as_ref(), |d, http| d.child(
                div().font_family(theme::mono_font()).child(http.url())))
            .child(div().text_size(px(12.)).text_color(theme::text_secondary())
                .child(tr("仅限本机。请求头使用 Authorization: Bearer <令牌>。每次开启都会更换地址和令牌。")))
            .child(rule())
            .child(tr("选择允许 AI 访问的终端分屏"))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_secondary())
                    .child(tr(
                        "共享后，本机同一用户的程序可以读取屏幕和回滚记录，包括共享前的内容。",
                    )),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::accent_amber())
                    .child(tr(
                        "读写允许直接执行命令，包括在 SSH 会话中。请仅共享可信分屏。",
                    )),
            )
            .child(rule());
        let mut count = 0;
        for (ti, tab) in self.tabs.iter().enumerate() {
            for (pi, pane) in tab.panes.iter().enumerate().filter(|(_, p)| !p.exited) {
                count += 1;
                let id = pane.id;
                let current = pane.mcp.as_ref().map_or(Access::Off, |g| g.access);
                let target = pane
                    .active_remote()
                    .map(|r| format!("SSH · {}", r.host))
                    .unwrap_or_else(|| tr("本地").into());
                let mut line = div()
                    .id(("mcp", id))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(36.))
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .text_color(if ti == self.active && pi == tab.active {
                                theme::accent_cyan()
                            } else {
                                theme::text_secondary()
                            })
                            .child(format!("{}.{}", ti + 1, pi + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{target}   {}", pane.title)),
                    );
                for (access, label) in [
                    (Access::Off, tr("不共享")),
                    (Access::ReadOnly, tr("只读")),
                    (Access::ReadWrite, tr("读写")),
                ] {
                    line = line.child(
                        div()
                            .id(label)
                            .cursor_pointer()
                            .rounded(px(5.))
                            .px(px(9.))
                            .py(px(5.))
                            .text_color(theme::text_secondary())
                            .when(access == current, |d| {
                                if access == Access::ReadWrite {
                                    d.bg(rgba(0xf59e0b22)).text_color(theme::accent_amber())
                                } else {
                                    d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                                }
                            })
                            .hover(|d| d.bg(theme::bg_hover()))
                            .child(label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, _, _, cx| {
                                    s.error = s
                                        .set_mcp_access(id, access, cx)
                                        .err()
                                        .map(|e| format!("MCP · {e}"));
                                    cx.notify();
                                }),
                            ),
                    );
                }
                body = body.child(line);
            }
        }
        body.when(count == 0, |d| d.child(tr("没有运行中的终端会话")))
    }

    pub(super) fn settings_view(
        &self,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let keys = settings.page == Page::Shortcuts;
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
                            div()
                                .id("font-mono-toggle")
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
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|s, _, _, cx| {
                                        if let Some(st) = s.settings.as_mut() {
                                            st.font_mono_only = !st.font_mono_only;
                                            cx.notify();
                                        }
                                    }),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::text_secondary())
                        .child(tf!("匹配 {} 款字体 · 当前: {current}", "{} matches · Current font: {current}", filtered.len())),
                )
                .children(filtered.into_iter().enumerate().map(|(i, font)| {
                    let face = font.clone();
                    let active = font == current;
                    div()
                        .id(("font", i))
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
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, w, cx| {
                                s.action(Action::Face(alt, face.clone()), w, cx)
                            }),
                        )
                }))
                .into_any_element()
        } else if settings.page == Page::Mcp {
            self.mcp_settings(settings, cx).into_any_element()
        } else if keys {
            self.shortcut_list(settings, cx).into_any_element()
        } else {
            self.appearance_controls(settings, cx).into_any_element()
        };
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .bg(theme::bg_base())
            .p(px(4.))
            .rounded(px(10.));
        for (page, icon, label) in [
            (Page::Appearance, Icon::Palette, tr("配置与外观")),
            (Page::Text, Icon::Text, tr("字体与光标")),
            (Page::Sessions, Icon::Split, tr("分屏与会话")),
            (Page::Shortcuts, Icon::Keyboard, tr("快捷键")),
            (Page::Mcp, Icon::Network, "MCP"),
        ] {
            header = header.child(
                div()
                    .id(label)
                    .flex_1()
                    .flex().items_center().justify_center().gap(px(6.))
                    .text_size(px(12.))
                    .px(px(4.))
                    .py(px(7.))
                    .child(icon.view(15.).text_color(if settings.page == page {
                        theme::accent_cyan()
                    } else { theme::text_secondary() }))
                    .cursor_pointer()
                    .rounded(px(7.))
                    .when(settings.page == page, |d| {
                        d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                    })
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, _, cx| {
                            s.commit_settings_field(cx);
                            s.settings_marked.clear();
                            s.settings = Some(Settings {
                                page,
                                ..Default::default()
                            });
                            cx.notify();
                        }),
                    ),
            );
        }
        let hint = self.error.clone().unwrap_or_else(|| {
            settings
                .warning
                .unwrap_or(if keys {
                    tr("点击组合键后按 ⌘ 或 ⌘⇧ 加字母，Esc 取消。")
                } else if settings.page == Page::Mcp {
                    tr("仅本次共享。关闭分屏或退出应用后，需重新授权。")
                } else if settings.font.is_some() {
                    tr("输入字体名称搜索，按 Esc 返回。")
                } else {
                    tr("更改自动保存，立即生效。")
                })
                .to_owned()
        });
        div()
            .size_full()
            .px(px(24.))
            .py(px(18.))
            .bg(theme::bg_sidebar())
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(header.flex_none())
            .child(
                div()
                    .id((
                        "settings-body",
                        if settings.font.is_some() {
                            5usize
                        } else {
                            settings.page as usize
                        },
                    ))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(if settings.warning.is_some() || self.error.is_some() {
                                theme::accent_amber()
                            } else {
                                theme::text_secondary()
                            })
                            .child(hint),
                    )
                    .when(keys, |d| {
                        d.child(
                            div()
                                .id("reset-keys")
                                .cursor_pointer()
                                .text_color(theme::text_secondary())
                                .child(tr("恢复默认"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|s, _, _, cx| {
                                        s.settings = Some(Settings {
                                            page: Page::Shortcuts,
                                            ..Default::default()
                                        });
                                        s.prefs.shortcuts = Shortcuts::default();
                                        s.save(cx, None);
                                        cx.notify();
                                    }),
                                ),
                        )
                    })
                    .child(self.button("done", tr("完成"), true, Action::Settings, cx)),
            )
    }
}

fn profile_label(name: &str) -> &str {
    match name {
        "本地" | "远端" | "演示" => tr(name),
        _ => name,
    }
}

fn rule() -> gpui::Div {
    div().h(px(1.)).flex_none().bg(theme::border()).my(px(4.))
}

fn row(name: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .min_h(px(32.))
        .gap(px(10.))
        .child(div().flex_none().child(name))
        .child(div().flex_1())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_validate_and_follow_the_visible_page() {
        let mut keys = Shortcuts::default();
        assert!(keys.valid());
        let d = Keystroke::parse("cmd-shift-d").unwrap();
        assert!(matches!(keys.action(&d, false), Some(Action::Split(true))));
        assert!(keys.action(&d, true).is_none());
        keys.0[3] = 'd';
        assert!(!keys.valid());
        keys.0[3] = 'v';
        assert!(!keys.valid());
        keys.0[3] = 'b';
        assert!(keys.valid());
        assert!(keys.action(&d, false).is_none());
        assert!(matches!(
            keys.action(&Keystroke::parse("cmd-b").unwrap(), false),
            Some(Action::Split(true))
        ));
    }
}
