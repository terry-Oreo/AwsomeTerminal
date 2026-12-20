use super::*;
use crate::i18n::tr;
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{RegexIter, RegexSearch},
};
use gpui::Keystroke;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tool {
    Global,
    History,
    Dirs,
    Complete,
    PasteHistory,
    PasteEdit,
    Integrate,
}
#[derive(Clone)]
pub(super) struct Hit {
    label: String,
    value: Option<String>,
    target: Option<(usize, usize, Point, Point)>,
}
impl Workspace {
    pub(super) fn start_tool(&mut self, tool: Tool) {
        self.tool = Some(tool);
        self.tool_query.clear();
        self.tool_prefix.clear();
        match tool {
            Tool::Complete => {
                if let Some(p) = self.current() {
                    let term = p.session.term.lock();
                    let pos = term.grid().cursor.point;
                    if pos.column.0 > 0 {
                        let line = term.bounds_to_string(
                            Point::new(pos.line, Column(0)),
                            Point::new(pos.line, Column(pos.column.0 - 1)),
                        );
                        drop(term);
                        self.tool_prefix =
                            line.rsplit(|c: char| !word(c)).next().unwrap_or("").into();
                        self.tool_query = self.tool_prefix.clone();
                    }
                }
            }
            Tool::PasteEdit => {}
            _ => {}
        }
        self.refresh_tool();
    }
    pub(super) fn start_paste_edit(&mut self, text: String) {
        self.tool = Some(Tool::PasteEdit);
        self.tool_query = text.replace("\r\n", "\n");
        self.tool_prefix.clear();
        self.hits.clear();
        self.tool_index = 0;
    }
    pub(super) fn refresh_tool(&mut self) {
        self.tool_index = 0;
        let query = self.tool_query.to_lowercase();
        self.hits = match self.tool {
            Some(Tool::History) => self
                .current()
                .into_iter()
                .flat_map(|p| p.shell.records.commands.iter().rev())
                .filter(|cmd| cmd.to_lowercase().contains(&query))
                .map(|cmd| Hit {
                    label: cmd.clone(),
                    value: None,
                    target: None,
                })
                .collect(),
            Some(Tool::Dirs) => self
                .current()
                .into_iter()
                .flat_map(|p| p.shell.dirs.iter().rev())
                .map(|d| d.to_string_lossy().into_owned())
                .filter(|d| self.tool_query.is_empty() || d.to_lowercase().contains(&query))
                .map(|d| {
                    let quoted = core_model::shell_quote_str(&d);
                    Hit {
                        label: d,
                        value: Some(format!("cd {quoted}")),
                        target: None,
                    }
                })
                .collect(),
            Some(Tool::PasteHistory) => self
                .current()
                .into_iter()
                .flat_map(|p| p.shell.records.pastes.iter().rev())
                .filter(|t| self.tool_query.is_empty() || t.to_lowercase().contains(&query))
                .map(|t| {
                    let lines = t.lines().count();
                    let first = t.lines().next().unwrap_or("").trim();
                    let label = if lines > 1 {
                        tf!("[{lines} 行] {first}", "[{lines} lines] {first}")
                    } else {
                        t.clone()
                    };
                    Hit {
                        label,
                        value: Some(t.clone()),
                        target: None,
                    }
                })
                .collect(),
            Some(Tool::Complete) => {
                let mut hits = Vec::new();
                if let Some(p) = self.current() {
                    let term = p.session.term.lock();
                    let text = term.bounds_to_string(
                        Point::new(term.topmost_line().max(Line(-1500)), Column(0)),
                        Point::new(term.bottommost_line(), term.last_column()),
                    );
                    for candidate in text.rsplit(|c| !word(c)).chain(
                        p.shell
                            .records
                            .commands
                            .iter()
                            .rev()
                            .flat_map(|s| s.split(|c| !word(c))),
                    ) {
                        if candidate.len() > self.tool_query.len().max(1)
                            && candidate.starts_with(&self.tool_query)
                            && !hits.iter().any(|h: &Hit| h.label == candidate)
                        {
                            hits.push(Hit {
                                label: candidate.to_owned(),
                                value: None,
                                target: None,
                            });
                            if hits.len() == 100 {
                                break;
                            }
                        }
                    }
                }
                hits
            }
            Some(Tool::Global) if !self.tool_query.is_empty() => {
                let mut hits = vec![];
                let pattern = super::input::build_search_pattern(
                    &self.tool_query,
                    self.tool_regex,
                    self.tool_case,
                );
                if let Ok(mut re) = RegexSearch::new(&pattern) {
                    for (t, tab) in self.tabs.iter().enumerate() {
                        for (i, p) in tab.panes.iter().enumerate() {
                            let term = p.session.term.lock();
                            let start = Point::new(term.bottommost_line(), term.last_column());
                            let end = Point::new(term.topmost_line(), Column(0));
                            for m in
                                RegexIter::new(start, end, Direction::Left, &term, &mut re).take(50)
                            {
                                let text = term.bounds_to_string(
                                    Point::new(m.start().line, Column(0)),
                                    Point::new(m.end().line, term.last_column()),
                                );
                                hits.push(Hit {
                                    label: format!(
                                        "{} · {}    {}    {}",
                                        t + 1,
                                        i + 1,
                                        p.title,
                                        text.trim()
                                    ),
                                    value: None,
                                    target: Some((t, i, *m.start(), *m.end())),
                                });
                            }
                        }
                    }
                }
                hits
            }
            Some(Tool::Integrate) => vec![Hit {
                label: tr("确认当前是空白 zsh / bash 提示符，按 ↵ 插入脚本，再按 ↵ 执行").into(),
                value: None,
                target: None,
            }],
            _ => vec![],
        }
    }
    pub(super) fn tool_input(&mut self, text: &str) {
        if self.tool == Some(Tool::Integrate) {
            return;
        }
        if self.tool == Some(Tool::PasteEdit) {
            self.tool_query.extend(
                text.chars()
                    .filter(|c| *c == '\n' || !c.is_control())
                    .take(8192usize.saturating_sub(self.tool_query.chars().count())),
            );
            return;
        }
        self.tool_query.extend(
            text.chars()
                .filter(|c| !c.is_control())
                .take(256usize.saturating_sub(self.tool_query.chars().count())),
        );
        self.refresh_tool()
    }
    fn choose_hit(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tool == Some(Tool::PasteEdit) {
            let text = self.tool_query.clone();
            if !text.is_empty() {
                if let Some(p) = self.current_mut() {
                    p.record_paste(&text);
                    p.session.paste(&text);
                }
            }
            self.tool = None;
            self.hits.clear();
            cx.notify();
            return;
        }
        let Some(hit) = self.hits.get(i).cloned() else {
            return;
        };
        if self.tool == Some(Tool::PasteHistory)
            && let Some(value) = hit.value.as_ref()
            && value.contains(['\n', '\r', '\t'])
        {
            self.start_paste_edit(value.clone());
            cx.notify();
            return;
        }
        if let Some((t, p, a, b)) = hit.target {
            self.commit_settings_field(cx);
            self.active = t;
            self.tabs[t].active = p;
            self.maximized = false;
            self.prefs.selected = self.tabs[t].profile;
            self.prefs.apply(w);
            let mut term = self.tabs[t].panes[p].session.term.lock();
            if a.line >= term.topmost_line()
                && b.line <= term.bottommost_line()
                && b.column <= term.last_column()
            {
                let mut sel = Selection::new(SelectionType::Simple, a, Side::Left);
                sel.update(b, Side::Right);
                term.selection = Some(sel);
                term.scroll_to_point(a);
            }
        } else if let Some(p) = self.current() {
            match self.tool {
                Some(Tool::Integrate) => p.session.paste(&shell::integration()),
                Some(Tool::Complete) => p.session.paste(
                    hit.label
                        .strip_prefix(&self.tool_prefix)
                        .unwrap_or(&hit.label),
                ),
                Some(Tool::Dirs) => {
                    if let Some(cmd) = hit.value {
                        p.session.paste(&cmd);
                    }
                }
                Some(Tool::PasteHistory) => {
                    if let Some(val) = hit.value {
                        p.session.paste(&val);
                    }
                }
                _ => p.session.paste(&hit.label),
            }
        }
        self.tool = None;
        self.hits.clear();
        self.checkpoint(w);
        cx.notify();
    }
    pub(super) fn tool_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(self.tool, Some(Tool::History | Tool::PasteHistory)) {
            let switch = match k.key.as_str() {
                "r" if k.modifiers.platform => Some(Tool::History),
                "h" if k.modifiers.platform && k.modifiers.shift => Some(Tool::PasteHistory),
                "tab" if self.tool == Some(Tool::History) => Some(Tool::PasteHistory),
                "tab" => Some(Tool::History),
                _ => None,
            };
            if let Some(next) = switch {
                self.tool = Some(next);
                self.refresh_tool();
                cx.notify();
                return true;
            }
        }
        if self.tool == Some(Tool::PasteEdit) {
            match k.key.as_str() {
                "escape" => {
                    self.tool = None;
                    self.hits.clear();
                }
                "enter" if k.modifiers.platform => self.choose_hit(0, w, cx),
                "enter" => self.tool_input("\n"),
                "backspace" => {
                    self.tool_query.pop();
                }
                "v" if k.modifiers.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.tool_input(&t);
                    }
                }
                _ => return k.modifiers.platform,
            }
            cx.notify();
            return true;
        }
        match k.key.as_str() {
            "escape" => {
                self.tool = None;
                self.hits.clear();
            }
            "enter" => self.choose_hit(self.tool_index, w, cx),
            "up" => self.tool_index = self.tool_index.saturating_sub(1),
            "down" | "tab" => {
                self.tool_index = (self.tool_index + 1).min(self.hits.len().saturating_sub(1))
            }
            "e" if k.modifiers.platform && self.tool == Some(Tool::Global) => {
                self.tool_regex = !self.tool_regex;
                self.refresh_tool();
            }
            "i" if k.modifiers.platform && self.tool == Some(Tool::Global) => {
                self.tool_case = !self.tool_case;
                self.refresh_tool();
            }
            "e" if k.modifiers.platform && self.tool == Some(Tool::PasteHistory) => {
                if let Some(val) = self.hits.get(self.tool_index).and_then(|h| h.value.clone()) {
                    self.start_paste_edit(val);
                }
            }
            "backspace" => {
                if self.tool_query.len() > self.tool_prefix.len() {
                    self.tool_query.pop();
                    self.refresh_tool();
                }
            }
            "v" if k.modifiers.platform => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.tool_input(&t)
                }
            }
            _ => return k.modifiers.platform,
        }
        cx.notify();
        true
    }
    pub(super) fn tool_view(&self, tool: Tool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = match tool {
            Tool::Global => tr("全部终端"),
            Tool::History => tr("命令历史"),
            Tool::Dirs => tr("历史目录 (↵ 填入 cd 命令)"),
            Tool::Complete => tr("自动补全"),
            Tool::PasteHistory => tr("粘贴历史 (⌘E 编辑后粘贴)"),
            Tool::PasteEdit => tr("编辑后粘贴 (⌘↵ 粘贴 · Esc 取消)"),
            Tool::Integrate => tr("启用当前 Shell 的目录与命令标记"),
        };
        let board = matches!(tool, Tool::History | Tool::PasteHistory);
        let rows = if board { 5 } else { 7 };
        let first = self.tool_index.saturating_sub(rows - 1);
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.tool = None;
                    s.hits.clear();
                    cx.notify();
                }),
            );
        let card =
            div()
                .w(px(if board { 476. } else { 660. }))
                .p(px(14.))
                .bg(theme::bg_sidebar())
                .border_1()
                .border_color(theme::border_strong())
                .rounded(px(10.))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(6.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(theme::accent_cyan())
                        .text_size(px(13.))
                        .when(!board, |d| d.child(div().flex_1().child(title)))
                        .when(board, |d| {
                            let mut tabs = div().flex().flex_1().h(px(26.)).items_center();
                            for (id, label, tab) in [
                                ("cmd-records", tr("命令历史"), Tool::History),
                                ("paste-records", tr("粘贴历史"), Tool::PasteHistory),
                            ] {
                                tabs = tabs.child(crate::app::tab_btn(
                                    id,
                                    label,
                                    tool == tab,
                                    cx.listener(move |s, _, _, cx| {
                                        s.tool = Some(tab);
                                        s.refresh_tool();
                                        cx.notify();
                                    }),
                                ));
                            }
                            d.child(tabs).child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "{} / {}   {}",
                                        if self.hits.is_empty() {
                                            0
                                        } else {
                                            self.tool_index + 1
                                        },
                                        self.hits.len(),
                                        tr("↑↓ 选择 · ↵ 填入")
                                    )),
                            )
                        })
                        .when(tool == Tool::Global, |d| {
                            d.child(
                                div()
                                    .id("global-regex")
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .font_family(theme::mono_font())
                                    .text_size(px(11.))
                                    .bg(if self.tool_regex {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_elevated().into()
                                    })
                                    .text_color(if self.tool_regex {
                                        theme::accent_cyan()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(".*")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|s, _, _, cx| {
                                            s.tool_regex = !s.tool_regex;
                                            s.refresh_tool();
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("global-case")
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .font_family(theme::mono_font())
                                    .text_size(px(11.))
                                    .bg(if self.tool_case {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_elevated().into()
                                    })
                                    .text_color(if self.tool_case {
                                        theme::accent_cyan()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child("Aa")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|s, _, _, cx| {
                                            s.tool_case = !s.tool_case;
                                            s.refresh_tool();
                                            cx.notify();
                                        }),
                                    ),
                            )
                        })
                        .when(!board && tool != Tool::PasteEdit, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme::text_secondary())
                                    .child(tf!(
                                        "{} / {}   ↑↓ 选择   ↵ 确认   Esc 关闭",
                                        "{} / {}   ↑↓ Select   ↵ Confirm   Esc Close",
                                        if self.hits.is_empty() {
                                            0
                                        } else {
                                            self.tool_index + 1
                                        },
                                        self.hits.len()
                                    )),
                            )
                        }),
                )
                .when(tool == Tool::PasteEdit, |d| {
                    d.child(
                        div()
                            .id("paste-edit-box")
                            .min_h(px(120.))
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .p(px(10.))
                            .rounded(px(6.))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::border_glow())
                            .font_family(theme::mono_font())
                            .text_size(px(12.5))
                            .text_color(theme::text_primary())
                            .child(format!("{}{}▏", self.tool_query, self.marked)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("paste-cancel")
                                    .px(px(10.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_secondary())
                                    .text_size(px(12.))
                                    .hover(|d| d.bg(theme::bg_hover()))
                                    .child(tr("取消"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|s, _, _, cx| {
                                            s.tool = None;
                                            s.hits.clear();
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("paste-confirm")
                                    .px(px(12.))
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(theme::accent_blue())
                                    .text_color(theme::bg_base())
                                    .text_size(px(12.))
                                    .child(tr("粘贴到终端 (⌘↵)"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|s, _, w, cx| s.choose_hit(0, w, cx)),
                                    ),
                            ),
                    )
                })
                .when(!matches!(tool, Tool::Integrate | Tool::PasteEdit), |d| {
                    d.child(
                        div()
                            .p(px(9.))
                            .rounded(px(6.))
                            .bg(theme::bg_base())
                            .truncate()
                            .child(format!("{}{}▏", self.tool_query, self.marked)),
                    )
                })
                .when(tool != Tool::PasteEdit && self.hits.is_empty(), |d| {
                    d.child(
                        div()
                            .p(px(8.))
                            .text_size(px(13.))
                            .text_color(theme::text_secondary())
                            .child(if tool == Tool::Global && self.tool_query.is_empty() {
                                tr("输入关键词，搜索所有标签和分屏")
                            } else {
                                tr("没有匹配项")
                            }),
                    )
                })
                .when(tool != Tool::PasteEdit, |d| {
                    d.children(self.hits.iter().enumerate().skip(first).take(rows).map(
                        |(i, hit)| {
                            div()
                                .id(("hit", i))
                                .px(px(8.))
                                .py(px(5.))
                                .text_size(px(13.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .cursor_pointer()
                                .when(i == self.tool_index, |d| {
                                    d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                                })
                                .hover(|d| d.bg(theme::bg_hover()))
                                .child(div().flex_1().truncate().child(hit.label.clone()))
                                .when(tool == Tool::PasteHistory, |d| {
                                    let val = hit.value.clone().unwrap_or_default();
                                    d.child(crate::app::tiny_btn(
                                        ("edit-paste", i),
                                        tr("编辑"),
                                        cx.listener(move |s, _, _, cx| {
                                            s.start_paste_edit(val.clone());
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, w, cx| s.choose_hit(i, w, cx)),
                                )
                        },
                    ))
                });
        if board && let Some(pane) = self.current() {
            overlay.child(
                gpui::anchored()
                    .attach(pane.cursor, gpui::Anchor::BottomLeft)
                    .offset(gpui::point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
        } else {
            overlay.child(card)
        }
    }
}
fn word(c: char) -> bool {
    c.is_alphanumeric() || "_./~-:".contains(c)
}
