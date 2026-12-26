//! Search both UI languages, regardless of the currently selected language.
//! A result identifies the actual control (or color editor), never a pixel offset.
use super::*;
use crate::{
    text_input::TextInput,
    theme::custom::{ANSI, INTERFACE, Slot, TERMINAL},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Control(&'static str),
    Color(Slot),
}

#[derive(Clone, Copy)]
struct Entry {
    page: Page,
    target: Target,
    label: &'static str,
}

pub(super) struct Finder {
    input: gpui::Entity<TextInput>,
    results: Vec<Entry>,
    selected: usize,
    scroll: gpui::ScrollHandle,
}

pub(super) struct Jump {
    id: &'static str,
    focus: gpui::FocusHandle,
    anchor: gpui::ScrollAnchor,
}

fn results(query: &str) -> Vec<Entry> {
    use Page::*;
    let query = query.to_lowercase().replace("高亮", "亮");
    let mut found = Vec::new();
    let mut push = |page, target, zh: &'static str, en: &'static str, aliases: &str| {
        let terms = format!("{zh} {en} {aliases}").to_lowercase();
        if query.split_whitespace().all(|q| terms.contains(q)) {
            found.push(Entry {
                page,
                target,
                label: if crate::i18n::english() { en } else { zh },
            });
        }
    };
    for (page, id, zh, en, aliases) in [
        (
            Appearance,
            "appearance",
            "界面外观",
            "Appearance",
            "跟随系统 浅色 深色 light dark system",
        ),
        (
            Appearance,
            "language",
            "语言",
            "Language",
            "英文 中文 english chinese",
        ),
        (
            Appearance,
            "prof",
            "当前标签配置",
            "Current profile",
            "配色方案 复制 副本 固定 主题 theme pin copy preset",
        ),
        (
            Appearance,
            "local-default",
            "新本地标签",
            "New local tabs",
            "默认 default",
        ),
        (
            Appearance,
            "ssh-default",
            "新 SSH 连接",
            "New SSH connections",
            "默认 远程 default remote",
        ),
        (
            Appearance,
            "transparency-slider",
            "背景透明度",
            "Background transparency",
            "opacity",
        ),
        (
            Appearance,
            "blur-slider",
            "原生磨砂 · 混合强度",
            "Native blur strength",
            "模糊 玻璃 frosted",
        ),
        (
            Appearance,
            "ansi",
            "保持 ANSI 底色不透明",
            "Opaque ANSI backgrounds",
            "",
        ),
        (
            Appearance,
            "pick",
            "背景图片",
            "Background image",
            "壁纸 wallpaper",
        ),
        (
            Appearance,
            "rule-name",
            "配置名称",
            "Profile name",
            "重命名 rename",
        ),
        (
            Appearance,
            "rule-host",
            "自动匹配主机",
            "Host rules",
            "自动切换 主机名 profile matching",
        ),
        (
            Appearance,
            "rule-path",
            "自动匹配路径",
            "Directory rules",
            "目录 路径 path profile matching",
        ),
        (
            Colors,
            "minimum-contrast",
            "增强前景对比度",
            "Enhance text contrast",
            "可读性 ansi minimum",
        ),
        (
            Colors,
            "bright-bold",
            "粗体使用高亮色",
            "Bright colors for bold text",
            "亮色 ANSI",
        ),
        (Text, "font", "终端字体", "Terminal font", "等宽 monospace"),
        (
            Text,
            "alt",
            "非 ASCII 字体",
            "Non-ASCII font",
            "中文 fallback",
        ),
        (Text, "plus", "字号", "Font size", "字体大小"),
        (
            Text,
            "sb-plus",
            "回滚行数",
            "Scrollback lines",
            "历史记录 缓冲",
        ),
        (Text, "cursor", "光标样式", "Cursor style", "形状 shape"),
        (Text, "blink", "光标闪烁", "Blinking cursor", ""),
        (
            Sessions,
            "side",
            "左右分屏",
            "Split left and right",
            "vertical 垂直",
        ),
        (
            Sessions,
            "stack",
            "上下分屏",
            "Split above and below",
            "horizontal 水平",
        ),
        (Sessions, "ssh-left", "SSH 侧栏", "SSH sidebar", "位置"),
        (
            Sessions,
            "restore",
            "恢复终端会话与窗口布局",
            "Restore sessions and windows",
            "启动 layout",
        ),
        (
            Sessions,
            "protect-unknown",
            "无法判断任务状态时，关闭前询问",
            "Ask before closing when job status is unknown",
            "关闭确认 保护 弹窗 confirm close protection",
        ),
        (
            Sessions,
            "debug-mode",
            "调试模式",
            "Debug mode",
            "日志 性能 log performance",
        ),
        (
            Status,
            "status-expanded",
            "状态栏资源显示",
            "Status bar resources",
            "监控 样式 高度 图表 monitor charts",
        ),
        (Status, "host", "主机", "Host", "状态栏 status"),
        (
            Status,
            "path",
            "工作目录",
            "Working directory",
            "状态栏 status path",
        ),
        (Status, "command", "命令状态", "Command status", "状态栏"),
        (
            Status,
            "encoding",
            "字号与编码",
            "Font and encoding",
            "状态栏 status",
        ),
        (Status, "cpu", "处理器", "CPU", "cpu 状态栏 status"),
        (Status, "memory", "内存", "Memory", "状态栏 status ram"),
        (Status, "disk", "系统盘", "Disk", "状态栏 磁盘 容量 status"),
        (Status, "swap", "交换空间", "Swap", "状态栏 status"),
        (
            Status,
            "download",
            "网络接收",
            "Network download",
            "状态栏 下载 status",
        ),
        (
            Status,
            "upload",
            "网络发送",
            "Network upload",
            "状态栏 上传 status",
        ),
        (
            Shortcuts,
            "filter-keys",
            "快捷键",
            "Shortcuts",
            "全局呼出 按键映射 键盘 hotkey key mappings keyboard",
        ),
        (
            Mcp,
            "mcp",
            "MCP 服务和分屏权限",
            "MCP service and pane access",
            "共享 配置 读写 ai http stdio",
        ),
    ] {
        push(page, Target::Control(id), zh, en, aliases);
    }
    for (slots, aliases) in [
        (TERMINAL.as_slice(), "终端 配色 terminal colors"),
        (INTERFACE.as_slice(), "界面 配色 interface colors"),
        (ANSI.as_slice(), "ANSI 色表 配色 colors"),
    ] {
        for &slot in slots {
            let (zh, en) = slot.labels();
            push(Colors, Target::Color(slot), zh, en, aliases);
        }
    }
    found
}

impl Workspace {
    pub(super) fn setting_target(
        &self,
        id: &'static str,
        node: gpui::Stateful<gpui::Div>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(jump) = self
            .settings
            .as_ref()
            .and_then(|s| s.jump.as_ref())
            .filter(|j| j.id == id)
        else {
            return node;
        };
        node.track_focus(&jump.focus)
            .anchor_scroll(Some(jump.anchor.clone()))
            .focus(|d| d.border_color(theme::accent_cyan()))
    }

    pub(super) fn open_finder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.commit_settings_field(cx);
        self.finish_slider(cx);
        let Some(state) = self.settings.as_mut() else {
            return;
        };
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            TextInput::new(tf!("搜索所有设置", "Search all settings"), cx)
                .search(80)
                .on_change(move |value, _, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if let Some(finder) = s.settings.as_mut().and_then(|st| st.finder.as_mut())
                        {
                            finder.results = results(value);
                            finder.selected = 0;
                            finder.scroll.set_offset(Default::default());
                            cx.notify();
                        }
                    });
                })
        });
        state.keys.searching = false;
        state.finder = Some(Finder {
            input: input.clone(),
            results: results(""),
            selected: 0,
            scroll: Default::default(),
        });
        input.update(cx, |input, cx| input.focus_and_select(None, w, cx));
        cx.notify();
    }

    pub(super) fn finder_key(&mut self, ks: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.settings.as_mut() else {
            return;
        };
        let Some(finder) = state.finder.as_mut() else {
            return;
        };
        if finder.input.read(cx).composing() {
            return;
        }
        match ks.key.as_str() {
            "escape" => state.finder = None,
            "w" if ks.modifiers.platform => self.action(Action::Settings, w, cx),
            "f" if ks.modifiers.platform => finder
                .input
                .update(cx, |f, cx| f.focus_and_select(None, w, cx)),
            "up" | "down" => {
                finder.selected = if ks.key == "up" {
                    finder.selected.saturating_sub(1)
                } else {
                    (finder.selected + 1).min(finder.results.len().saturating_sub(1))
                };
                finder.scroll.scroll_to_item(finder.selected);
            }
            "enter" => {
                if let Some(&entry) = finder.results.get(finder.selected) {
                    self.select_result(entry, w, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }

    fn select_result(&mut self, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        self.select_settings_page(entry.page, cx);
        let Some(state) = self.settings.as_mut() else {
            return;
        };
        state.finder = None;
        state.font = None;
        state.guide = None;
        state.keys.mapping_page = false;
        state.scroll.set_offset(Default::default());
        match entry.target {
            Target::Color(slot) => self.jump_to_color(slot, w, cx),
            Target::Control(id) => {
                state.details = match id {
                    "rule-name" | "rule-host" | "rule-path" => Some(Details::Profile),
                    "pick" => Some(Details::Image),
                    _ => None,
                };
                if entry.page == Page::Colors {
                    state.colors.show_ansi();
                }
                let focus = cx.focus_handle();
                let anchor = gpui::ScrollAnchor::for_handle(state.scroll.clone());
                state.jump = Some(Jump {
                    id,
                    focus: focus.clone(),
                    anchor: anchor.clone(),
                });
                // A next-frame callback runs before layout. Anchor scrolling
                // schedules one more frame, after the new page was measured.
                w.focus(&focus, cx);
                w.on_next_frame(move |w, cx| {
                    if focus.is_focused(w) {
                        anchor.scroll_to(w, cx);
                        w.on_next_frame(|w, _| w.refresh());
                    }
                });
            }
        }
        cx.notify();
    }

    pub(super) fn finder_view(&self, finder: &Finder, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div()
            .id("settings-results")
            .role(gpui::Role::ListBox)
            .flex_1()
            .min_h_0()
            .track_scroll(&finder.scroll)
            .overflow_y_scroll();
        for (i, &entry) in finder.results.iter().enumerate() {
            let (icon, category) = entry.page.category();
            let active = finder.selected == i;
            list = list.child(
                button_base(
                    div().id(("setting-match", i)),
                    format!("{category} · {}", entry.label),
                )
                .role(gpui::Role::ListBoxOption)
                .aria_selected(active)
                .tab_stop(false)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .h(px(34.))
                .rounded(px(7.))
                .when(active, |d| {
                    d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                })
                .when(!active, |d| d.hover(|d| d.bg(theme::bg_hover())))
                .child(icon.view(16.))
                .child(entry.label)
                .child(div().flex_1())
                .child(caption(category))
                .on_click(cx.listener(move |s, _, w, cx| s.select_result(entry, w, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.))
            .px(px(24.))
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .child(div().flex_1().child(finder.input.clone()))
                    .child(
                        colors::button("cancel-settings-search", tr("取消"), false).on_click(
                            cx.listener(|s, _, _, cx| {
                                if let Some(st) = s.settings.as_mut() {
                                    st.finder = None;
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .when(finder.results.is_empty(), |d| {
                d.child(caption(tf!("没有匹配的设置", "No matching settings")))
            })
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_find_controls_and_exact_color_slots_in_either_language() {
        for (query, expected) in [
            ("模糊", Target::Control("blur-slider")),
            ("blur", Target::Control("blur-slider")),
            ("SSH 默认", Target::Control("ssh-default")),
            ("SSH default", Target::Control("ssh-default")),
            ("选区", Target::Color(Slot::Selection)),
            ("selection", Target::Color(Slot::Selection)),
            ("高亮蓝", Target::Color(Slot::BrightBlue)),
            ("bright blue", Target::Color(Slot::BrightBlue)),
        ] {
            assert_eq!(results(query)[0].target, expected, "{query}");
        }
        assert_eq!(
            results("")
                .iter()
                .filter(|e| matches!(e.target, Target::Color(_)))
                .count(),
            48
        );
    }
}
