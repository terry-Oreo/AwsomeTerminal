use super::{Action, MINT, Workspace, appearance::*, tools::Tool};
use crate::theme;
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
    cx.set_menus([Menu::new("OreoTerm").items([
        MenuItem::action("设置…", ShowSettings),
        MenuItem::action("调试模式", ToggleDebugMode),
        MenuItem::separator(),
        MenuItem::action("退出 OreoTerm", Quit),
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
    pub(super) fn label(&self, i: usize) -> String {
        let k = self.0[i];
        format!(
            "⌘{}{}",
            if k.is_uppercase() { "⇧" } else { "" },
            k.to_ascii_uppercase()
        )
    }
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

#[derive(Default)]
pub(super) struct Settings {
    pub(super) font: Option<bool>,
    pub(super) font_query: String,
    pub(super) font_mono_only: bool,
    pub(super) editing_field: Option<(RuleKind, String)>,
    keys: bool,
    recording: Option<usize>,
    warning: Option<&'static str>,
}

impl Workspace {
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

    pub(super) fn commit_settings_field(&mut self) {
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
        self.save();
    }

    pub(super) fn settings_key(&mut self, ks: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        if settings.editing_field.is_some() {
            match ks.key.as_str() {
                "escape" => {
                    settings.editing_field = None;
                }
                "enter" => {
                    self.commit_settings_field();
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
        if ks.key == "escape"
            || (ks.modifiers.platform && ks.key == "w" && settings.recording.is_none())
        {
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
                    self.save();
                } else {
                    settings.warning = Some("组合键已占用，请换一个字母。");
                }
            } else {
                settings.warning = Some("请按 ⌘ 或 ⌘⇧ 加一个英文字母。");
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
                        for (r, color) in [(6., MINT), (4., 0xffffff)] {
                            w.paint_quad(
                                gpui::fill(
                                    Bounds::new(
                                        gpui::point(b.left() + width - px(r), y - px(r)),
                                        gpui::size(px(2. * r), px(2. * r)),
                                    ),
                                    rgb(color),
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
                "请按组合键…".to_owned()
            } else {
                format!(
                    "⌘{}{}",
                    if k.is_uppercase() { "⇧" } else { "" },
                    k.to_ascii_uppercase()
                )
            };
            list = list.child(
                row(name).child(
                    div()
                        .id(("record", i))
                        .w(px(112.))
                        .h(px(26.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(0x1a2538))
                        .text_color(rgb(if recording { MINT } else { 0xe5ebf7 }))
                        .hover(|d| d.bg(rgb(0x3a485d)))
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
                .text_color(rgb(0x94a3b8))
                .child("⌘1–9 选择标签　⌘[ / ] 切换分屏　⌘+ / − / 0 调整字号"),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(rgb(0x94a3b8))
                .child("⌘A / C / V 全选、复制、粘贴　⌘K 清屏　⌘, 打开设置"),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child("⌘⇧G 全局搜索　⌘R 命令历史　⌘⇧P 历史目录　⌘; 补全　⌘↵ 放大或还原"),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child("⌘⇧C 复制模式　⌘⇧H 粘贴历史　⌘⇧V 编辑后粘贴　⌘+Click 打开链接/路径"),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_secondary())
                .child("⌘⇧↑/↓ 跳转提示符　⌘⇧L 选命令输出　⌘⇧I Shell 集成　⌘⇧O 打开当前目录　⌥⌘I 调试模式"),
        )
    }

    pub(super) fn pick_image(&mut self, cx: &mut Context<Self>) {
        let index = self.prefs.selected;
        let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择背景图".into()),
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
                        s.error = Some("请选择 PNG、JPEG、WebP 或 GIF 图片".into());
                    } else {
                        s.prefs.profiles[index].image = Some(path);
                        s.save();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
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
            .map(|v| format!("{v}{}▏", self.marked))
            .unwrap_or_else(|| {
                if value.is_empty() {
                    placeholder.to_owned()
                } else {
                    value.to_owned()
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
            .child(shown)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if let Some(st) = s.settings.as_mut() {
                        st.editing_field = Some((kind, initial.clone()));
                        st.font = None;
                        cx.notify();
                    }
                }),
            )
    }

    fn appearance_controls(
        &self,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = &self.prefs;
        let selected = p.selected.min(p.profiles.len() - 1);
        let state = |on| if on { "开启" } else { "关闭" };
        let image = p
            .image
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "选择图片…".into());
        let mut profile_chips = div().flex().items_center().gap(px(4.)).flex_wrap();
        for (i, prof) in p.profiles.iter().enumerate() {
            let label = prof.name.clone();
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
                        d.bg(rgba(0x22d3ee18))
                            .border_1()
                            .border_color(rgba(0x22d3ee66))
                            .text_color(rgb(MINT))
                    })
                    .when(selected != i, |d| {
                        d.text_color(rgb(0xc4ccdc))
                            .hover(|s| s.bg(rgba(0x213048ff)))
                    })
                    .child(label)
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
                    "删",
                    false,
                    Action::DeleteProfile(selected),
                    cx,
                ))
            });
        div().flex().flex_col().gap(px(6.))
            .child(row("当前标签配置").child(profile_chips))
            .child(row("配置名称").child(self.rule_chip(
                "rule-name",
                RuleKind::Name,
                &p.name,
                "配置名",
                settings,
                cx,
            )))
            .child(row("自动匹配主机").child(self.rule_chip(
                "rule-host",
                RuleKind::Host,
                &p.match_host,
                "例: prod*, *.internal",
                settings,
                cx,
            )))
            .child(row("自动匹配路径").child(self.rule_chip(
                "rule-path",
                RuleKind::Path,
                &p.match_path,
                "例: ~/work, /srv/app",
                settings,
                cx,
            )))
            .child(rule())
            .child(row("背景透明度")
                .child(self.button("toggle",state(p.percent()>0),p.percent()>0,Action::Toggle,cx))
                .child(self.slider_view(174.,cx))
                .child(div().ml(px(6.)).w(px(44.)).text_right().font_family(theme::mono_font()).text_color(theme::accent_cyan()).child(format!("{}%",p.percent()))))
            .child(row("原生磨砂 · 混合强度")
                .child(self.button("blur",state(p.blur),p.blur,Action::Blur,cx))
                .child(self.button("weaker","−",false,Action::Strength(-10),cx))
                .child(format!("{}%",p.blur_strength))
                .child(self.button("stronger","＋",false,Action::Strength(10),cx)))
            .child(row("配色方案").child(self.button("scheme",format!("{}  ›",SCHEMES[p.scheme]),true,Action::Scheme,cx)))
            .child(row("保持 ANSI 底色不透明").child(self.button("ansi",state(p.solid_ansi),p.solid_ansi,Action::SolidAnsi,cx)))
            .child(row("背景图片").child(div().max_w(px(260.)).truncate().child(self.button("pick",image,true,Action::Image,cx)))
                .when(p.image.is_some(),|d|d.child(self.button("remove","移除",false,Action::RemoveImage,cx))))
            .when(p.image.is_some(),|d|d.child(row("图片布局与不透明度")
                .child(self.button("fit",IMAGES[p.fit],true,Action::Fit,cx))
                .child(self.button("dim","−",false,Action::Mix(-5),cx)).child(format!("{}%",p.opacity))
                .child(self.button("bright","＋",false,Action::Mix(5),cx))))
            .child(rule())
            .child(row("终端字体").child(self.button("font",format!("{}  ›",p.font),true,Action::Font(false),cx)))
            .child(row("非 ASCII 字体").child(self.button("alt",format!("{}  ›",p.alternate),true,Action::Font(true),cx)))
            .child(row("字号").child(self.button("minus","−",false,Action::Zoom(-1),cx)).child(format!("{} pt",p.font_size))
                .child(self.button("plus","＋",false,Action::Zoom(1),cx)).child(self.button("reset-size","重置",false,Action::ResetZoom,cx)))
            .child(row("回滚行数")
                .child(self.button("sb-minus","−",false,Action::Scrollback(-1),cx))
                .child(div().min_w(px(72.)).text_center().font_family(theme::mono_font()).child(format!("{} 行",p.scrollback)))
                .child(self.button("sb-plus","＋",false,Action::Scrollback(1),cx)))
            .child(row("光标样式").child(self.button("cursor",format!("{}  ›",CURSORS[p.cursor]),true,Action::Cursor,cx))
                .child(self.button("blink",if p.blink{"闪烁"}else{"常亮"},p.blink,Action::Blink,cx)))
            .child(rule())
            .child(row("当前分屏").child(self.button("side","左右分屏",true,Action::Split(false),cx))
                .child(self.button("stack","上下分屏",true,Action::Split(true),cx))
                .child(self.button("max",if self.maximized{"还原"}else{"放大"},false,Action::Maximize,cx)))
            .child(row("恢复终端会话与窗口布局").child(self.button("restore",state(p.restore),p.restore,Action::Restore,cx)))
            .child(div().text_size(px(12.)).text_color(theme::text_secondary()).child("启用后，退出应用会保留后台终端进程和最近输出，最长 24 小时。关闭单个分屏仍会结束它的进程。"))
            .child(row("调试模式 (Debug)").child(self.button("debug-mode",state(p.debug_mode),p.debug_mode,Action::DebugMode,cx)))
            .child(div().text_size(px(12.)).text_color(theme::text_secondary()).child("开启后在窗口右上角显示 CPU、内存、FPS 等性能指标，并可点击下拉展开实时日志（快捷键 ⌥⌘I）。"))
            .when(!self.show_files,|d|d.child(row("终端工具")
                .child(self.button("global","全局搜索",false,Action::Tool(Tool::Global),cx))
                .child(self.button("hist","历史",false,Action::Tool(Tool::History),cx))
                .child(self.button("dirs","目录",false,Action::Tool(Tool::Dirs),cx))
                .child(self.button("complete","补全",false,Action::Tool(Tool::Complete),cx))
                .child(self.button("paste-hist","粘贴历史",false,Action::Tool(Tool::PasteHistory),cx))
                .child(self.button("copy-mode","复制模式",false,Action::CopyMode,cx))))
    }
    pub(super) fn settings_view(
        &self,
        settings: &Settings,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let keys = settings.keys;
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
                                .child(if settings.font_query.is_empty() && self.marked.is_empty() {
                                    "输入字体名筛选… (Esc 返回)".into()
                                } else {
                                    format!("{}{}▏", settings.font_query, self.marked)
                                }),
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
                                    d.bg(rgba(0x22d3ee18))
                                        .border_1()
                                        .border_color(rgba(0x22d3ee66))
                                        .text_color(rgb(MINT))
                                })
                                .when(!settings.font_mono_only, |d| {
                                    d.bg(theme::bg_elevated())
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .text_color(theme::text_secondary())
                                })
                                .child(if settings.font_mono_only {
                                    "仅等宽"
                                } else {
                                    "全部字体"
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
                        .child(format!("匹配 {} 款字体 · 当前: {current}", filtered.len())),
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
        } else if keys {
            self.shortcut_list(settings, cx).into_any_element()
        } else {
            self.appearance_controls(settings, cx).into_any_element()
        };
        let mut header = div()
            .flex()
            .gap(px(8.))
            .items_center()
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("设置"),
            )
            .child(div().flex_1());
        for (page, label) in [(false, "外观与分屏"), (true, "快捷键")] {
            header = header.child(
                div()
                    .id(label)
                    .px(px(12.))
                    .py(px(5.))
                    .cursor_pointer()
                    .rounded(px(7.))
                    .when(keys == page, |d| {
                        d.bg(rgba(0x22d3ee24)).text_color(rgb(MINT))
                    })
                    .hover(|d| d.bg(rgba(0xffffff15)))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, _, cx| {
                            s.settings = Some(Settings {
                                keys: page,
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
                    "点击组合键后按 ⌘ 或 ⌘⇧ 加字母，Esc 取消。"
                } else {
                    "设置自动保存，仅终端背景参与透明度调整。"
                })
                .to_owned()
        });
        let height =
            (window.viewport_size().height - px(68.)).min(px(if keys { 558. } else { 708. }));
        div()
            .id("settings-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| s.action(Action::Settings, w, cx)),
            )
            .child(
                div()
                    .w(px(580.))
                    .h(height)
                    .p(px(20.))
                    .rounded(px(15.))
                    .bg(rgb(0x0f1623))
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(0x2e405c))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header.flex_none())
                    .child(
                        div()
                            .id((
                                "settings-body",
                                if settings.font.is_some() {
                                    2usize
                                } else {
                                    keys as usize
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
                                    .text_color(rgb(
                                        if settings.warning.is_some() || self.error.is_some() {
                                            0xffbb88
                                        } else {
                                            0x94a3b8
                                        },
                                    ))
                                    .child(hint),
                            )
                            .when(keys, |d| {
                                d.child(
                                    div()
                                        .id("reset-keys")
                                        .cursor_pointer()
                                        .text_color(rgb(0xb7c7de))
                                        .child("恢复默认")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|s, _, _, cx| {
                                                s.settings = Some(Settings {
                                                    keys: true,
                                                    ..Default::default()
                                                });
                                                s.prefs.shortcuts = Shortcuts::default();
                                                s.save();
                                                cx.notify();
                                            }),
                                        ),
                                )
                            })
                            .child(self.button("done", "完成", true, Action::Settings, cx)),
                    ),
            )
    }
}

fn rule() -> gpui::Div {
    div().h(px(1.)).flex_none().bg(theme::border()).my(px(5.))
}

fn row(name: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(34.))
        .gap(px(10.))
        .child(name)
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
