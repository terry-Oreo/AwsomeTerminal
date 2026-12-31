use super::*;
use crate::i18n::tr;
use alacritty_terminal::{Term, sync::FairMutex, term::cell::Flags};
use alacritty_terminal::{
    grid::Dimensions,
    index::{Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{RegexIter, RegexSearch},
};
use gpui::Keystroke;
use std::sync::{
    Weak,
    atomic::{AtomicI64, Ordering},
};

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
    target: Option<SearchTarget>,
}

#[derive(Clone)]
struct SearchTarget {
    group: String,
    session: uuid::Uuid,
    start: Point,
    end: Point,
    scroll: i64,
    columns: usize,
}

impl SearchTarget {
    fn positions(&self, term: &Term<session::Listener>, scroll: i64) -> Option<(Point, Point)> {
        let delta = i32::try_from(scroll - self.scroll).ok()?;
        let (mut start, mut end) = (self.start, self.end);
        start.line.0 = start.line.0.checked_sub(delta)?;
        end.line.0 = end.line.0.checked_sub(delta)?;
        (self.columns == term.columns()
            && start.line >= term.topmost_line()
            && end.line <= term.bottommost_line())
        .then_some((start, end))
    }
}

#[derive(Default)]
pub(super) struct SearchPage {
    older: std::collections::HashMap<uuid::Uuid, SearchTarget>,
    invalid: bool,
    resized: bool,
}

const PAGE_SIZE: usize = 50;

struct SearchPane {
    session: uuid::Uuid,
    title: String,
    term: Arc<FairMutex<Term<session::Listener>>>,
    scrolled: Arc<AtomicI64>,
}

impl SearchPane {
    fn scan(
        &self,
        re: &mut RegexSearch,
        request: &Weak<()>,
        hits: &mut Vec<Hit>,
        page: &mut SearchPage,
    ) {
        let limit = hits.len() + PAGE_SIZE;
        let mut cursor = page.older.remove(&self.session);
        let mut next: Option<i64> = None;
        // Bound each critical section so rendering and output parsing can run
        // between blocks even on a miss across 200,000 history rows.
        while request.strong_count() > 0 {
            let term = self.term.lock();
            let scroll = self.scrolled.load(Ordering::Relaxed);
            let bottom = term.bottommost_line().0;
            // A continuation points at the first unseen match, even if it
            // shares a row with the last hit on the previous page.
            let (last, column) = if let Some(target) = cursor.take() {
                let Some((_, end)) = target.positions(&term, scroll) else {
                    page.resized = true;
                    return;
                };
                (i64::from(end.line.0), end.column)
            } else {
                (
                    next.map_or(i64::from(bottom), |row| row - scroll),
                    term.last_column(),
                )
            };
            if last < i64::from(term.topmost_line().0) {
                break;
            }
            let last = Line(last.min(i64::from(bottom)) as i32);
            let mut first = (last - 127i32).max(term.topmost_line());
            // Keep soft-wrapped lines together unless one line alone would
            // hold the lock for more than a second block.
            while first > term.topmost_line()
                && last.0 - first.0 < 255
                && term.grid()[Point::new(first - 1, term.last_column())]
                    .flags
                    .contains(Flags::WRAPLINE)
            {
                first -= 1i32;
            }
            let start = Point::new(last, column);
            let end = Point::new(first, Column(0));
            for m in RegexIter::new(start, end, Direction::Left, &term, re) {
                let target = SearchTarget {
                    group: self.title.clone(),
                    session: self.session,
                    start: *m.start(),
                    end: *m.end(),
                    scroll,
                    columns: term.columns(),
                };
                if hits.len() == limit {
                    page.older.insert(self.session, target);
                    return;
                }
                let text = term.bounds_to_string(
                    Point::new(m.start().line, Column(0)),
                    Point::new(m.end().line, term.last_column()),
                );
                hits.push(Hit {
                    label: text.trim().to_owned(),
                    value: None,
                    target: Some(target),
                });
            }
            next = Some(i64::from(first.0) - 1 + scroll);
        }
    }
}

impl Workspace {
    fn start_global_search(&mut self, cx: &mut Context<Self>) {
        if self.global_search.is_some() {
            return;
        }
        let mut page = std::mem::take(&mut self.global_page);
        let more = !page.older.is_empty();
        let pattern =
            super::input::build_search_pattern(&self.tool_query, self.tool_regex, self.tool_case);
        // Collect only thread-safe terminal handles here. Never borrow another
        // window or change the active session while the background search runs.
        let mut panes = Vec::new();
        let mut collect = |workspace: &Self, window: String| {
            for (t, tab) in workspace.tabs.iter().enumerate() {
                for (i, p) in tab.panes.iter().enumerate() {
                    if more && !page.older.contains_key(&p.session.id) {
                        continue;
                    }
                    let name = tab.name.as_deref().unwrap_or(&p.title);
                    panes.push(SearchPane {
                        title: format!("{}  ·  {}.{}  {}", window, t + 1, i + 1, name),
                        session: p.session.id,
                        term: p.session.term.clone(),
                        scrolled: p.session.scrolled.clone(),
                    });
                }
            }
        };
        collect(self, tf!("本窗口", "Here"));
        for (i, other) in cx
            .windows()
            .into_iter()
            .filter(|h| *h != self.main_window)
            .filter_map(|h| h.downcast::<Self>())
            .filter_map(|h| h.read(cx).ok())
            .enumerate()
        {
            collect(other, tf!("窗口 {}", "Window {}", i + 2));
        }
        // Only the current query owns a strong reference. Replacing it
        // cancels scans and invalidates results already waiting on the UI.
        let request = Arc::downgrade(self.global_search.insert(Arc::new(())));
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(70));
        let task = cx.background_executor().spawn(async move {
            delay.await;
            let mut hits = Vec::new();
            if request.strong_count() > 0 {
                page.older
                    .retain(|id, _| panes.iter().any(|p| p.session == *id));
                match RegexSearch::new(&pattern) {
                    Ok(mut re) => {
                        for pane in panes {
                            pane.scan(&mut re, &request, &mut hits, &mut page);
                        }
                    }
                    Err(_) => page.invalid = true,
                }
            }
            (request, hits, page)
        });
        cx.spawn(async move |this, cx| {
            let (request, hits, page) = task.await;
            let _ = this.update(cx, |s, cx| {
                if request.strong_count() > 0 && s.tool == Some(Tool::Global) {
                    s.global_search = None;
                    s.global_page = page;
                    if !more {
                        s.hits.clear();
                    }
                    if !hits.is_empty() {
                        s.tool_index = s.hits.len();
                        s.hits.extend(hits);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn start_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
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
        self.refresh_tool(cx);
    }
    pub(super) fn start_paste_edit(&mut self, text: String) {
        self.global_search = None;
        self.tool = Some(Tool::PasteEdit);
        self.tool_query = text.replace("\r\n", "\n");
        self.tool_prefix.clear();
        self.hits.clear();
        self.tool_index = 0;
    }
    pub(super) fn refresh_tool(&mut self, cx: &mut Context<Self>) {
        self.global_search = None;
        self.global_page = Default::default();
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
                    let quoted = shell::quote_local(&d);
                    let cmd = if cfg!(windows) {
                        "Set-Location -LiteralPath"
                    } else {
                        "cd"
                    };
                    Hit {
                        label: d,
                        value: Some(format!("{cmd} {quoted}")),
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
                self.start_global_search(cx);
                Vec::new()
            }
            Some(Tool::Integrate) => vec![Hit {
                label: tr("确认当前是空白 zsh / bash 提示符，按 ↵ 插入脚本，再按 ↵ 执行").into(),
                value: None,
                target: None,
            }],
            _ => vec![],
        }
    }
    pub(super) fn tool_input(&mut self, text: &str, cx: &mut Context<Self>) {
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
        self.refresh_tool(cx)
    }
    fn dismiss_tool(&mut self, cx: &mut Context<Self>) {
        self.global_search = None;
        self.tool = None;
        self.hits.clear();
        self.tool_query.clear();
        self.tool_prefix.clear();
        self.tool_index = 0;
        self.marked.clear();
        cx.notify();
    }

    fn reveal_search_target(
        &mut self,
        target: &SearchTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((tab, pane)) = self.session_position(target.session) else {
            return false;
        };
        if self.operations.is_some()
            || self.rename.is_some()
            || self.file_overlay(cx)
            || self.tool.is_some_and(|t| t != Tool::Global)
        {
            return false;
        }
        {
            let session = &self.tabs[tab].panes[pane].session;
            let mut term = session.term.lock();
            let Some((a, b)) = target.positions(&term, session.scrolled.load(Ordering::Relaxed))
            else {
                return false;
            };
            let mut selection = Selection::new(SelectionType::Simple, a, Side::Left);
            selection.update(b, Side::Right);
            term.selection = Some(selection);
            term.scroll_to_point(a);
        }
        self.show_files = false;
        self.tabs[tab].active = pane;
        self.maximized = false;
        self.action(Action::Select(tab), w, cx);
        w.activate_window();
        true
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
            self.dismiss_tool(cx);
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
        if let Some(target) = hit.target {
            // A tab can move or exit while results are visible. Resolve its
            // stable session ID again rather than trusting the displayed index.
            let found = self.reveal_search_target(&target, w, cx)
                || cx
                    .windows()
                    .into_iter()
                    .filter(|h| *h != self.main_window)
                    .filter_map(|h| h.downcast::<Self>())
                    .any(|other| {
                        other
                            .update(cx, |s, w, cx| s.reveal_search_target(&target, w, cx))
                            .unwrap_or(false)
                    });
            if !found {
                self.refresh_tool(cx);
                cx.notify();
                return;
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
        self.dismiss_tool(cx);
        self.checkpoint(w);
    }
    pub(super) fn panel_command(
        &mut self,
        cmd: shortcuts::Panel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use shortcuts::Panel::*;
        if let Some(search) = &mut self.search {
            match cmd {
                Regex | Case => {
                    if cmd == Regex {
                        search.regex = !search.regex;
                    } else {
                        search.case_sensitive = !search.case_sensitive;
                    }
                    self.find(false, false);
                }
                Previous | Next => self.find(cmd == Next, true),
                Close => {
                    self.search = None;
                    self.marked.clear();
                    w.focus(&self.focus, cx);
                }
                _ => return,
            }
        } else if self.tool.is_some() {
            match cmd {
                Regex | Case => {
                    if cmd == Regex {
                        self.tool_regex = !self.tool_regex;
                    } else {
                        self.tool_case = !self.tool_case;
                    }
                    self.refresh_tool(cx);
                }
                Previous => self.tool_index = self.tool_index.saturating_sub(1),
                Next => {
                    self.tool_index = (self.tool_index + 1).min(self.hits.len().saturating_sub(1))
                }
                Close => self.dismiss_tool(cx),
                More if !self.global_page.older.is_empty() => self.start_global_search(cx),
                Choose => self.choose_hit(self.tool_index, w, cx),
                EditHistory => {
                    if let Some(val) = self.hits.get(self.tool_index).and_then(|h| h.value.clone())
                    {
                        self.start_paste_edit(val);
                    }
                }
                Paste => self.choose_hit(0, w, cx),
                _ => return,
            }
        }
        cx.notify();
    }

    pub(super) fn tool_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if k.key == "escape" {
            self.dismiss_tool(cx);
            return true;
        }
        if matches!(self.tool, Some(Tool::History | Tool::PasteHistory)) {
            let switch = match self.prefs.shortcuts.action(k, false) {
                Some(Action::Tool(tool @ (Tool::History | Tool::PasteHistory))) => Some(tool),
                _ if k.key == "tab" && self.tool == Some(Tool::History) => Some(Tool::PasteHistory),
                _ if k.key == "tab" => Some(Tool::History),
                _ => None,
            };
            if let Some(next) = switch {
                self.tool = Some(next);
                self.refresh_tool(cx);
                cx.notify();
                return true;
            }
        }
        if self.tool == Some(Tool::PasteEdit) {
            match k.key.as_str() {
                "enter" if !k.modifiers.platform => self.tool_input("\n", cx),
                "backspace" => {
                    self.tool_query.pop();
                }
                "v" if k.modifiers.platform => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.tool_input(&t, cx);
                    }
                }
                _ => return k.modifiers.platform,
            }
            cx.notify();
            return true;
        }
        match k.key.as_str() {
            "enter" if k.modifiers.shift && self.tool == Some(Tool::Global) => {
                if !self.global_page.older.is_empty() {
                    self.start_global_search(cx);
                }
            }
            "enter" => self.choose_hit(self.tool_index, w, cx),
            "up" => self.tool_index = self.tool_index.saturating_sub(1),
            "down" | "tab" => {
                self.tool_index = (self.tool_index + 1).min(self.hits.len().saturating_sub(1))
            }
            "backspace" => {
                if self.tool_query.len() > self.tool_prefix.len() {
                    self.tool_query.pop();
                    self.refresh_tool(cx);
                }
            }
            "v" if k.modifiers.platform => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.tool_input(&t, cx)
                }
            }
            _ => return k.modifiers.platform,
        }
        cx.notify();
        true
    }

    pub(super) fn search_options(
        &self,
        inline: Option<&input::SearchState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let global = inline.is_none();
        let mut options = div().flex_none().flex().items_center().gap(px(3.));
        for (regex, label, hint, active) in [
            (
                true,
                ".*",
                tf!("正则表达式", "Regular expression"),
                inline.map_or(self.tool_regex, |search| search.regex),
            ),
            (
                false,
                "Aa",
                tf!("区分大小写", "Match case"),
                inline.map_or(self.tool_case, |search| search.case_sensitive),
            ),
        ] {
            options = options.child(
                div()
                    .id((
                        if global {
                            "global-option"
                        } else {
                            "search-option"
                        },
                        regex as usize,
                    ))
                    .flex()
                    .justify_center()
                    .items_center()
                    .w(px(28.))
                    .h(px(20.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .tooltip(tabs::hint(
                        self.prefs
                            .shortcuts
                            .hint(if regex { "regex" } else { "case" }, &hint),
                    ))
                    .font_family(theme::mono_font())
                    .text_size(px(12.))
                    .text_color(theme::text_secondary())
                    .when(active, |d| {
                        d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                    })
                    .when(!active, |d| d.hover(|d| d.bg(theme::bg_hover())))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            s.panel_command(
                                if regex {
                                    shortcuts::Panel::Regex
                                } else {
                                    shortcuts::Panel::Case
                                },
                                w,
                                cx,
                            );
                        }),
                    ),
            );
        }
        options
    }

    pub(super) fn tool_view(&self, tool: Tool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = match tool {
            Tool::Global => tr("全局搜索"),
            Tool::History => tr("命令历史"),
            Tool::Dirs => tr("历史目录 (↵ 填入 cd 命令)"),
            Tool::Complete => tr("自动补全"),
            Tool::PasteHistory => tr("粘贴历史"),
            Tool::PasteEdit => tr("粘贴前编辑"),
            Tool::Integrate => tr("启用当前 Shell 的目录与命令标记"),
        };
        let board = matches!(tool, Tool::History | Tool::PasteHistory);
        let rows = if board { 5 } else { 7 };
        let first = self.tool_index.saturating_sub(rows - 1);
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .when(!board, |d| d.bg(theme::modal_backdrop()))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.dismiss_tool(cx)),
            );
        let card =
            div()
                .w(px(if board { 496. } else { 660. }))
                .p(px(if board { 12. } else { 18. }))
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border())
                .rounded(px(12.))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(4.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mb(px(6.))
                        .text_color(theme::text_primary())
                        .text_size(px(13.))
                        .when(!board, |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                        })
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
                                        s.refresh_tool(cx);
                                        cx.notify();
                                    }),
                                ));
                            }
                            d.child(tabs).child(
                                div()
                                    .text_size(px(12.))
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
                        .when(!board && tool != Tool::PasteEdit, |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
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
                        })
                        .child(
                            crate::icons::popup_close("close-tool")
                                .on_click(cx.listener(|s, _, _, cx| s.dismiss_tool(cx))),
                        ),
                )
                .when(tool == Tool::PasteEdit, |d| {
                    d.child(
                        div()
                            .id("paste-edit-box")
                            .min_h(px(120.))
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::border_glow())
                            .font_family(theme::mono_font())
                            .text_size(px(13.))
                            .text_color(theme::text_primary())
                            .child(format!("{}{}▏", self.tool_query, self.marked)),
                    )
                    .child(
                        div()
                            .flex()
                            .mt(px(10.))
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("paste-cancel")
                                    .px(px(10.))
                                    .h(px(30.))
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_color(theme::text_secondary())
                                    .text_size(px(13.))
                                    .hover(|d| d.bg(theme::bg_hover()))
                                    .child(tr("取消"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|s, _, _, cx| s.dismiss_tool(cx)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("paste-confirm")
                                    .px(px(12.))
                                    .h(px(30.))
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(theme::accent_cyan())
                                    .text_color(theme::on_accent())
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .hover(|d| d.opacity(0.9))
                                    .child(self.prefs.shortcuts.hint(
                                        "paste_confirm",
                                        &tf!("粘贴到终端", "Paste into Terminal"),
                                    ))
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
                            .px(px(10.))
                            .h(px(35.))
                            .mb(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(8.))
                            .bg(theme::bg_base())
                            .child(Icon::Search.view(16.).text_color(theme::accent_cyan()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_ellipsis_start()
                                    .text_size(px(13.))
                                    .child(format!("{}{}▏", self.tool_query, self.marked)),
                            )
                            .when(tool == Tool::Global, |d| {
                                d.child(self.search_options(None, cx))
                            }),
                    )
                })
                .when(
                    tool == Tool::Global && !self.global_page.older.is_empty(),
                    |d| {
                        let count = self.global_page.older.len();
                        let label = tf!(
                            "{count} 个分屏还有更早的结果 · 继续加载 ⇧↩",
                            "Older results in {count} panes · Load more ⇧↩"
                        );
                        d.child(
                            div()
                                .id("more-global-matches")
                                .role(gpui::Role::Button)
                                .aria_label(label.clone())
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(theme::accent_cyan())
                                .px(px(10.))
                                .py(px(4.))
                                .child(label)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.start_global_search(cx);
                                    cx.notify();
                                })),
                        )
                    },
                )
                .when(tool == Tool::Global && self.global_page.resized, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::accent_amber())
                            .child(tf!(
                                "终端尺寸或历史已改变，请重新搜索",
                                "Terminal size or history changed. Search again."
                            )),
                    )
                })
                .when(
                    tool == Tool::Global && !self.hits.is_empty() && self.global_search.is_some(),
                    |d| d.child(div().text_size(px(12.)).child(tr("正在搜索…"))),
                )
                .when(tool != Tool::PasteEdit && self.hits.is_empty(), |d| {
                    if tool == Tool::Global && self.global_page.invalid {
                        return d.child(
                            div()
                                .py(px(14.))
                                .text_center()
                                .text_color(theme::accent_red())
                                .child(tf!(
                                    "正则表达式无效，请检查语法",
                                    "Invalid regular expression. Check the syntax."
                                )),
                        );
                    }
                    d.child(
                        div()
                            .py(px(14.))
                            .text_center()
                            .text_size(px(13.))
                            .text_color(theme::text_secondary())
                            .child(if tool == Tool::Global && self.tool_query.is_empty() {
                                tr("输入关键词，搜索所有标签和分屏")
                            } else if tool == Tool::Global && self.global_search.is_some() {
                                tr("正在搜索…")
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
                                .px(px(10.))
                                .h(px(30.))
                                .text_size(px(13.))
                                .rounded(px(7.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .cursor_pointer()
                                .when(i == self.tool_index, |d| {
                                    d.bg(theme::bg_selected()).text_color(theme::text_primary())
                                })
                                .when(i != self.tool_index, |d| {
                                    d.hover(|d| d.bg(theme::bg_hover()))
                                })
                                .when_some(hit.target.as_ref(), |d, target| {
                                    let first_in_group = i == first
                                        || self.hits[i - 1]
                                            .target
                                            .as_ref()
                                            .is_none_or(|prev| prev.session != target.session);
                                    d.child(
                                        div()
                                            .w(px(200.))
                                            .flex_none()
                                            .text_size(px(11.))
                                            .truncate()
                                            .text_color(theme::text_secondary())
                                            .when(first_in_group, |d| {
                                                d.child(target.group.clone())
                                            }),
                                    )
                                })
                                .child(div().flex_1().min_w_0().truncate().child(hit.label.clone()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixStream};

    #[test]
    fn global_search_can_stop_and_find_wrapped_results_in_old_history() {
        let (client, mut peer) = UnixStream::pair().unwrap();
        let text = format!(
            "head\r\nhead\r\n{}needle\r\n{}",
            " ".repeat(98),
            "other\r\n".repeat(383)
        );
        peer.write_all(&(text.len() as u32).to_be_bytes()).unwrap();
        peer.write_all(text.as_bytes()).unwrap();
        let (session, mut events) =
            Session::connect(uuid::Uuid::new_v4(), client, false, 1000).unwrap();
        events.blocking_recv().unwrap();
        let pane = SearchPane {
            title: "1 · 1".into(),
            session: session.id,
            term: session.term.clone(),
            scrolled: session.scrolled.clone(),
        };
        let mut hits = Vec::new();
        let active = Arc::new(());
        let request = Arc::downgrade(&active);
        pane.scan(
            &mut RegexSearch::new("needle").unwrap(),
            &request,
            &mut hits,
            &mut SearchPage::default(),
        );
        assert_eq!(hits.len(), 1);
        let target = hits[0].target.as_ref().unwrap();
        assert_eq!(target.group, "1 · 1");
        assert!(hits[0].label.contains("needle"));
        assert_eq!(target.end.line.0 - target.start.line.0, 1);
        let (start, _) = target
            .positions(&pane.term.lock(), target.scroll + 2)
            .unwrap();
        assert_eq!(start.line.0, target.start.line.0 - 2);
        let mut page = SearchPage::default();
        let mut re = RegexSearch::new("other").unwrap();
        pane.scan(&mut re, &request, &mut hits, &mut page);
        assert_eq!(hits.len(), 51);
        assert_eq!(page.older.len(), 1);
        let cursor = page.older[&session.id].start;
        pane.scan(&mut re, &request, &mut hits, &mut page);
        assert_eq!(hits[51].target.as_ref().unwrap().start, cursor);
        assert_eq!(hits.len(), 101);
        while !page.older.is_empty() {
            pane.scan(&mut re, &request, &mut hits, &mut page);
        }
        assert_eq!(hits.len(), 384);
        drop(active);
        pane.scan(&mut re, &request, &mut hits, &mut page);
        assert_eq!(hits.len(), 384);
    }
}
