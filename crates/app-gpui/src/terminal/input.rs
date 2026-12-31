use super::{Action, Pane, Workspace, links, session::special_key, shortcuts::MappingKind};
use crate::text_input::{TextInput, editing_shortcut};
use alacritty_terminal::{
    grid::Scroll,
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::TermMode,
    vi_mode::ViMotion,
};
use gpui::AppContext;
use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, ScrollEvent, UTF16Selection, Window, px,
};
use std::ops::Range;

pub(super) struct SearchState {
    pub input: gpui::Entity<TextInput>,
    pub query: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub invalid_regex: bool,
    pub match_count: usize,
    pub from_copy_mode: bool,
}

pub(super) fn build_search_pattern(query: &str, use_regex: bool, case_sensitive: bool) -> String {
    let body = if use_regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    if case_sensitive {
        format!("(?-i){body}")
    } else {
        format!("(?i){body}")
    }
}

fn mouse_code(button: Option<MouseButton>) -> u8 {
    match button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        _ => 3,
    }
}

fn mouse_bytes(mode: TermMode, code: u8, x: usize, y: usize, release: bool) -> Vec<u8> {
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{code};{x};{y}{}", if release { 'm' } else { 'M' }).into_bytes();
    }
    let mut bytes = b"\x1b[M".to_vec();
    bytes.push(32 + if release { (code & !3) | 3 } else { code });
    for n in [x, y] {
        if mode.contains(TermMode::UTF8_MOUSE) && n <= 2015 {
            let ch = char::from_u32((n + 32) as u32).unwrap();
            bytes.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
        } else if n <= 223 {
            bytes.push((32 + n) as u8);
        } else {
            return Vec::new();
        }
    }
    bytes
}

impl Pane {
    fn report_mouse(
        &self,
        pos: gpui::Point<Pixels>,
        mods: gpui::Modifiers,
        code: u8,
        release: bool,
    ) -> bool {
        let mode = *self.session.term.lock().mode();
        if !mode.intersects(TermMode::MOUSE_MODE) || mods.shift && !release {
            return false;
        }
        let point = self.position(pos).0;
        if point.line.0 < 0 {
            return false;
        }
        let code = code + 8 * mods.alt as u8 + 16 * mods.control as u8;
        self.session.send_bytes(&mouse_bytes(
            mode,
            code,
            point.column.0 + 1,
            point.line.0 as usize + 1,
            release,
        ));
        true
    }

    fn position(&self, pos: gpui::Point<Pixels>) -> (Point, Side) {
        let size = self.session.size;
        let x = ((pos.x - self.bounds.left()) / px(size.cell_width as f32)).max(0.);
        let y = ((pos.y - self.bounds.top()) / px(size.cell_height as f32)).max(0.);
        let offset = self.session.term.lock().grid().display_offset();
        (
            Point::new(
                Line((y as i32).min(size.num_lines as i32 - 1) - offset as i32),
                Column((x as usize).min(size.num_cols as usize - 1)),
            ),
            if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            },
        )
    }
}

impl Workspace {
    pub(super) fn find(&mut self, forward: bool, advance: bool) {
        use alacritty_terminal::{
            grid::Dimensions,
            index::{Boundary, Direction},
            term::search::{RegexIter, RegexSearch},
        };
        self.error = None;
        let Some(search) = self.search.as_mut() else {
            return;
        };
        search.invalid_regex = false;
        search.match_count = 0;
        let query = search.query.clone();
        let use_regex = search.regex;
        let case_sensitive = search.case_sensitive;
        let from_copy = search.from_copy_mode;
        let Some(pane) = self.current() else { return };
        let mut term = pane.session.term.lock();
        let previous = term.selection.take().and_then(|sel| sel.to_range(&term));
        if query.is_empty() {
            return;
        }
        let pattern = build_search_pattern(&query, use_regex, case_sensitive);
        let Ok(mut regex) = RegexSearch::new(&pattern) else {
            drop(term);
            if let Some(s) = self.search.as_mut() {
                s.invalid_regex = true;
            }
            return;
        };
        let total = RegexIter::new(
            Point::new(term.topmost_line(), Column(0)),
            Point::new(term.bottommost_line(), term.last_column()),
            Direction::Right,
            &term,
            &mut regex,
        )
        .take(500)
        .count();
        let (origin, direction) = if forward {
            (
                previous
                    .filter(|_| advance)
                    .map(|r| r.end.add(&*term, Boundary::None, 1))
                    .unwrap_or_else(|| Point::new(term.topmost_line(), Column(0))),
                Direction::Right,
            )
        } else {
            (
                previous
                    .filter(|_| advance)
                    .map(|r| r.start.sub(&*term, Boundary::None, 1))
                    .unwrap_or_else(|| Point::new(term.bottommost_line(), term.last_column())),
                Direction::Left,
            )
        };
        let matched = term.search_next(&mut regex, origin, direction, Side::Left, None);
        if let Some(m) = matched {
            let mut selection = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
            selection.update(*m.end(), Side::Right);
            if from_copy && term.mode().contains(TermMode::VI) {
                term.vi_goto_point(*m.start());
            } else {
                term.scroll_to_point(*m.start());
            }
            term.selection = Some(selection);
            drop(term);
            if let Some(s) = self.search.as_mut() {
                s.match_count = total;
            }
        } else {
            drop(term);
            if let Some(s) = self.search.as_mut() {
                s.match_count = 0;
            }
        }
    }

    pub(super) fn open_find(
        &mut self,
        from_copy_mode: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            TextInput::new("终端内查找", cx)
                .embedded()
                .search(512)
                .on_change(move |query, _, cx| {
                    let field = cx.entity_id();
                    let _ = owner.update(cx, |s, cx| {
                        if let Some(search) = &mut s.search
                            && search.input.entity_id() == field
                        {
                            search.query = query.to_owned();
                            s.find(false, false);
                            cx.notify();
                        }
                    });
                })
        });
        w.focus(&input.focus_handle(cx), cx);
        self.search = Some(SearchState {
            input,
            query: String::new(),
            regex: false,
            case_sensitive: false,
            invalid_regex: false,
            match_count: 0,
            from_copy_mode,
        });
    }

    fn handle_copy_mode_key(
        &mut self,
        ks: &gpui::Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = ks.key.as_str();
        let m = ks.modifiers;
        let Some(pane) = self.current() else {
            return false;
        };
        let term_arc = pane.session.term.clone();
        let num_lines = pane.session.size.num_lines;
        if !term_arc.lock().mode().contains(TermMode::VI) {
            return false;
        }
        if m.platform {
            return false;
        }
        let mut copied: Option<String> = None;
        let mut open_search = false;
        let mut exit_mode = false;
        let mut motion: Option<ViMotion> = None;
        let mut visual_toggle: Option<SelectionType> = None;
        let mut jump_top = false;
        let mut jump_bottom = false;
        let mut scroll_delta: Option<Scroll> = None;

        if m.control {
            match key {
                "u" => {
                    let half = (num_lines as i32 / 2).max(1);
                    scroll_delta = Some(Scroll::Delta(half));
                }
                "d" => {
                    let half = (num_lines as i32 / 2).max(1);
                    scroll_delta = Some(Scroll::Delta(-half));
                }
                "b" => scroll_delta = Some(Scroll::PageUp),
                "f" => scroll_delta = Some(Scroll::PageDown),
                "v" => visual_toggle = Some(SelectionType::Block),
                _ => return true,
            }
        } else {
            let ch = ks.key_char.as_deref().unwrap_or("");
            match (key, ch, m.shift) {
                ("escape", _, _) | ("q", _, false) => exit_mode = true,
                ("y", _, false) | ("enter", _, _) => {
                    copied = term_arc.lock().selection_to_string();
                    exit_mode = true;
                }
                ("h", _, false) | ("left", _, _) => motion = Some(ViMotion::Left),
                ("j", _, false) | ("down", _, _) => motion = Some(ViMotion::Down),
                ("k", _, false) | ("up", _, _) => motion = Some(ViMotion::Up),
                ("l", _, false) | ("right", _, _) => motion = Some(ViMotion::Right),
                ("w", _, false) => motion = Some(ViMotion::SemanticRight),
                ("b", _, false) => motion = Some(ViMotion::SemanticLeft),
                ("e", _, false) => motion = Some(ViMotion::SemanticRightEnd),
                ("w", _, true) => motion = Some(ViMotion::WordRight),
                ("b", _, true) => motion = Some(ViMotion::WordLeft),
                ("e", _, true) => motion = Some(ViMotion::WordRightEnd),
                ("0", _, false) => motion = Some(ViMotion::First),
                (_, "^", _) => motion = Some(ViMotion::FirstOccupied),
                (_, "$", _) => motion = Some(ViMotion::Last),
                ("h", _, true) => motion = Some(ViMotion::High),
                ("m", _, true) => motion = Some(ViMotion::Middle),
                ("l", _, true) => motion = Some(ViMotion::Low),
                ("g", _, false) => jump_top = true,
                ("g", _, true) => jump_bottom = true,
                (_, "%", _) => motion = Some(ViMotion::Bracket),
                (_, "{", _) => motion = Some(ViMotion::ParagraphUp),
                (_, "}", _) => motion = Some(ViMotion::ParagraphDown),
                ("v", _, false) => visual_toggle = Some(SelectionType::Simple),
                ("v", _, true) => visual_toggle = Some(SelectionType::Lines),
                (_, "/" | "?", _) => open_search = true,
                ("n", _, false) => {
                    self.find(true, true);
                    cx.notify();
                    return true;
                }
                ("n", _, true) => {
                    self.find(false, true);
                    cx.notify();
                    return true;
                }
                _ => return true,
            }
        }

        if let Some(mot) = motion {
            let mut term = term_arc.lock();
            term.vi_motion(mot);
            let pt = term.vi_mode_cursor.point;
            term.scroll_to_point(pt);
        } else if let Some(sd) = scroll_delta {
            let mut term = term_arc.lock();
            term.scroll_display(sd);
            let line = -(term.grid().display_offset() as i32);
            let col = term.vi_mode_cursor.point.column;
            term.vi_goto_point(Point::new(Line(line), col));
        } else if jump_top {
            use alacritty_terminal::grid::Dimensions;
            let mut term = term_arc.lock();
            let top = Point::new(term.topmost_line(), Column(0));
            term.vi_goto_point(top);
        } else if jump_bottom {
            use alacritty_terminal::grid::Dimensions;
            let mut term = term_arc.lock();
            let bot = Point::new(term.bottommost_line(), Column(0));
            term.vi_goto_point(bot);
        } else if let Some(kind) = visual_toggle {
            let mut term = term_arc.lock();
            if self.copy_visual == Some(kind) {
                term.selection = None;
                self.copy_visual = None;
            } else {
                let pt = term.vi_mode_cursor.point;
                let mut sel = Selection::new(kind, pt, Side::Left);
                sel.include_all();
                term.selection = Some(sel);
                self.copy_visual = Some(kind);
            }
        }

        if open_search {
            self.open_find(true, w, cx);
        }
        if exit_mode {
            let mut term = term_arc.lock();
            if term.mode().contains(TermMode::VI) {
                term.toggle_vi_mode();
            }
            term.selection = None;
            self.copy_visual = None;
        }
        if let Some(text) = copied {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.flash_copy(cx);
        }
        cx.notify();
        true
    }

    pub(super) fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        let event = &super::shortcuts::windows_key(event);
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        let m = ks.modifiers;
        if self.mcp_open {
            if key == "escape" {
                self.mcp_open = false;
                cx.notify();
            }
            // Never forward typing underneath the access controls.
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        // Validate the original clipboard before TextInput strips control characters.
        if self
            .operations
            .as_ref()
            .is_some_and(|panel| !panel.input.read(cx).composing())
            && editing_shortcut(ks)
            && key == "v"
            && self.reject_command_paste(cx)
        {
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        let shortcut = self.prefs.shortcuts.action(ks, self.show_files);
        if m.platform
            && (!self.marked.is_empty()
                || self
                    .search
                    .as_ref()
                    .is_some_and(|s| s.input.read(cx).composing())
                || (editing_shortcut(ks)
                    && w.context_stack()
                        .iter()
                        .any(|c| c.contains("OreoTextInput"))))
        {
            return;
        }
        if let Some(action) = shortcut.as_ref().filter(|a| a.application_key()) {
            if !event.is_held {
                self.action(action.clone(), w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        // An open tab menu takes precedence over the previously focused panel.
        if self.rename.is_some() || self.tab_menu.is_some() {
            if self.tab_key(&event.keystroke, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if !matches!(shortcut, Some(Action::ResourceInfo)) && self.resource_key(event, w, cx) {
            return;
        }
        if self
            .activity
            .as_ref()
            .is_some_and(|panel| panel.focus_handle(cx).contains_focused(w, cx))
            && !self.file_overlay(cx)
        {
            // Navigation can leave the panel open. Other keystrokes belong
            // to its selected task and must never leak through to the shell.
            if let Some(
                action @ (Action::Transfer(_)
                | Action::Progress
                | Action::Files
                | Action::Sidebar
                | Action::Tab
                | Action::Select(_)
                | Action::CycleTab(_)),
            ) = shortcut
            {
                if !event.is_held {
                    self.action(action, w, cx);
                }
                w.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.sidebar_key(event, w, cx) {
            return;
        }
        if let Some(panel) = &self.operations {
            if panel.input.read(cx).composing() {
                return;
            }
            if let Some(Action::Operation(cmd)) = shortcut {
                if !event.is_held {
                    self.operation_command(cmd, w, cx);
                }
                w.prevent_default();
                cx.stop_propagation();
            } else if key == "escape" || matches!(shortcut, Some(Action::Close)) {
                self.dismiss_operations(w, cx);
                w.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.debug_search_focused(w, cx) {
            if key == "escape" {
                if let Some(debug) = self.debug.clone() {
                    let cleared = debug.update(cx, |d, cx| d.clear_search(cx));
                    if !cleared {
                        debug.update(cx, |d, cx| d.collapse(cx));
                        self.focus_page(w, cx);
                    }
                }
                cx.stop_propagation();
                w.prevent_default();
            } else if let Some(action @ Action::Debug(_)) = shortcut {
                if !event.is_held {
                    self.action(action, w, cx);
                }
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if (self.search.is_some() || self.tool.is_some())
            && let Some(action) = self.prefs.shortcuts.panel_action(ks, self.tool)
        {
            if !event.is_held || action.repeatable() {
                self.action(action, w, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if event.is_held && shortcut.as_ref().is_some_and(|a| !a.repeatable()) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        self.reset_blink(cx);
        if self.tool.is_some() {
            if self.marked.is_empty() && self.tool_key(ks, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if self.file_overlay(cx) && !matches!(shortcut, Some(Action::File(_) | Action::Bookmarks)) {
            return;
        }
        // Match before the editor's special handling of ⌘← / ⌘→, but never
        // inject input into the PTY underneath a search, editor or IME.
        if m.platform
            && !self.show_files
            && shortcut.is_none()
            && !self.prefs.shortcuts.mappings.is_empty()
            && self.search.is_none()
            && self.marked.is_empty()
            && self.focus.is_focused(w)
            && let Some(mapping) = self.prefs.shortcuts.mapping(ks)
        {
            cx.stop_propagation();
            w.prevent_default();
            let Some(pane) = self.current() else { return };
            if event.is_held
                || pane.exited
                || pane.session.term.lock().mode().contains(TermMode::VI)
            {
                return;
            }
            match mapping.kind {
                MappingKind::Text => pane.session.input(mapping.value.clone()),
                MappingKind::Sequence => {
                    if let Ok(bytes) = mapping.bytes()
                        && let Some(pane) = self.current_mut()
                    {
                        if matches!(bytes.last(), Some(b'\r' | b'\n')) {
                            pane.begin_submission();
                        }
                        pane.session.send_bytes(&bytes);
                    }
                }
            }
            cx.notify();
            return;
        }
        let plain_cmd = m.platform && !m.alt && !m.control && !m.shift && !m.function;
        // Find owns its input method, clipboard and editing shortcuts. Unbound
        // keys, including menu-generated Command events, must never reach a PTY.
        if let Some(search) = &mut self.search {
            if search.input.read(cx).composing() || editing_shortcut(ks) {
                return;
            }
            match key {
                "escape" => {
                    self.search = None;
                    self.marked.clear();
                    w.focus(&self.focus, cx);
                }
                "enter" if !m.platform => self.find(m.shift, true),
                _ => match shortcut {
                    Some(Action::Find) => search
                        .input
                        .update(cx, |field, cx| field.focus_and_select(None, w, cx)),
                    Some(action) => self.action(action, w, cx),
                    None => return,
                },
            }
            cx.notify();
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if !self.show_files && self.marked.is_empty() && self.handle_copy_mode_key(ks, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if !self.show_files
            && self.marked.is_empty()
            && !m.control
            && !(m.platform && m.alt)
            && matches!(key, "left" | "right")
            && shortcut.is_none()
            && let Some(pane) = self.current()
            && pane.active_remote().is_none()
            && !pane.exited
            && pane
                .session
                .arrow(key == "right", m.platform, m.alt, m.shift)
        {
            cx.notify();
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if m.platform {
            let action = if let Some(action) = shortcut {
                action
            } else {
                match key {
                    "c" | "v" | "a" if plain_cmd && !self.show_files => {
                        let Some(pane) = self.current_mut() else {
                            return;
                        };
                        match key {
                            "v" => {
                                if let Some(item) = cx.read_from_clipboard()
                                    && let Some(text) = item.text()
                                {
                                    if text.contains(['\r', '\n']) {
                                        self.start_paste_edit(text);
                                    } else {
                                        pane.record_paste(&text);
                                        pane.session.paste(&text);
                                    }
                                }
                            }
                            "c" => {
                                let selected = pane.session.term.lock().selection_to_string();
                                if let Some(text) = selected {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    self.flash_copy(cx);
                                }
                            }
                            "a" => {
                                use alacritty_terminal::grid::Dimensions;
                                let mut term = pane.session.term.lock();
                                let mut sel = Selection::new(
                                    SelectionType::Simple,
                                    Point::new(term.topmost_line(), Column(0)),
                                    Side::Left,
                                );
                                sel.update(
                                    Point::new(term.bottommost_line(), term.last_column()),
                                    Side::Right,
                                );
                                term.selection = Some(sel);
                            }
                            _ => unreachable!(),
                        }
                        cx.notify();
                        cx.stop_propagation();
                        w.prevent_default();
                        return;
                    }
                    _ => return,
                }
            };
            self.action(action, w, cx);
        } else {
            if self.show_files || !self.marked.is_empty() {
                return;
            }
            let Some(pane) = self.current_mut() else {
                return;
            };
            let mode = *pane.session.term.lock().mode();
            if m.shift && matches!(key, "pageup" | "pagedown") {
                pane.session.term.lock().scroll_display(if key == "pageup" {
                    Scroll::PageUp
                } else {
                    Scroll::PageDown
                });
            } else if let Some(text) = special_key(
                key,
                m.control,
                m.shift,
                m.alt,
                mode.contains(TermMode::APP_CURSOR),
            ) {
                if text == "\r" {
                    pane.begin_submission();
                }
                pane.session.input(text);
            } else {
                // Printable input is committed by the platform IME.
                return;
            }
            cx.notify();
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    pub(super) fn select(
        &mut self,
        i: usize,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search = None;
        self.error = None;
        let tab = &mut self.tabs[self.active];
        if tab.active != i {
            self.marked.clear();
        }
        tab.active = i;
        self.blink = Default::default();
        w.focus(&self.focus, cx);
        if e.button == MouseButton::Left
            && (e.modifiers.platform || cfg!(windows) && e.modifiers.control)
        {
            let p = &tab.panes[i];
            let (pt, _) = p.position(e.position);
            let is_remote = p.active_remote().is_some();
            let cwd = p.active_remote_cwd().cloned();
            let target = {
                let term = p.session.term.lock();
                links::detect_link_at(&term, pt, cwd.as_deref(), is_remote).map(|l| l.target)
            };
            if let Some(target) = target {
                self.open_link(target, w, cx);
                return;
            }
        }
        let p = &mut tab.panes[i];
        p.mouse_down = None;
        if p.report_mouse(e.position, e.modifiers, mouse_code(Some(e.button)), false) {
            p.mouse_down = Some(e.button);
            cx.notify();
            self.checkpoint(w);
            return;
        }
        if e.button != MouseButton::Left {
            return;
        }
        let (point, side) = p.position(e.position);
        let kind = match e.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        {
            let mut term = p.session.term.lock();
            if !p.session.editor.select(
                &mut term,
                point,
                e.click_count == 2 && p.active_remote().is_none() && !p.exited,
            ) {
                term.selection = Some(Selection::new(kind, point, side));
            }
        }
        self.checkpoint(w);
        cx.notify();
    }
    pub(super) fn release(&mut self, i: usize, e: &gpui::MouseUpEvent) {
        let p = &mut self.tabs[self.active].panes[i];
        if p.mouse_down == Some(e.button) {
            p.mouse_down = None;
            p.report_mouse(e.position, e.modifiers, mouse_code(Some(e.button)), true);
        }
    }

    pub(super) fn drag(&mut self, i: usize, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.sliding || self.divider.is_some() || self.navigating() {
            return;
        }
        if (e.modifiers.platform || cfg!(windows) && e.modifiers.control)
            && e.pressed_button.is_none()
        {
            let p = &self.tabs[self.active].panes[i];
            let (pt, _) = p.position(e.position);
            let is_remote = p.active_remote().is_some();
            let cwd = p.active_remote_cwd().cloned();
            let next = {
                let term = p.session.term.lock();
                links::detect_link_at(&term, pt, cwd.as_deref(), is_remote)
            }
            .map(|l| (p.id, l));
            if self.hovered_link != next {
                self.hovered_link = next;
                cx.notify();
            }
            return;
        } else if self.hovered_link.take().is_some() {
            cx.notify();
        }
        if i != self.tabs[self.active].active {
            return;
        }
        let p = self.current().unwrap();
        let mode = *p.session.term.lock().mode();
        if p.mouse_down.is_some() || e.pressed_button.is_none() {
            if mode.contains(TermMode::MOUSE_MOTION)
                || p.mouse_down.is_some() && mode.contains(TermMode::MOUSE_DRAG)
            {
                p.report_mouse(
                    e.position,
                    e.modifiers,
                    32 + mouse_code(e.pressed_button),
                    false,
                );
            }
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (point, side) = p.position(e.position);
        if let Some(sel) = p.session.term.lock().selection.as_mut() {
            sel.update(point, side);
        }
        cx.notify();
    }
    pub(super) fn scroll(&mut self, i: usize, e: &ScrollEvent, cx: &mut Context<Self>) {
        let p = &mut self.tabs[self.active].panes[i];
        let height = px(p.session.size.cell_height as f32);
        p.wheel += e.delta.pixel_delta(height).y / height;
        let lines = p.wheel.trunc() as i32;
        p.wheel -= lines as f32;
        if lines != 0 {
            let code = if lines > 0 { 64 } else { 65 };
            if p.report_mouse(e.position, e.modifiers, code, false) {
                for _ in 1..lines.unsigned_abs().min(40) {
                    p.report_mouse(e.position, e.modifiers, code, false);
                }
            } else if p.session.term.lock().mode().contains(TermMode::ALT_SCREEN)
                && !e.modifiers.shift
            {
                let arrow = if lines > 0 { "\x1bOA" } else { "\x1bOB" };
                p.session
                    .send(arrow.repeat(lines.unsigned_abs().min(40) as usize));
            } else {
                p.session.term.lock().scroll_display(Scroll::Delta(lines));
            }
            cx.notify();
        }
    }
}

impl Workspace {
    fn composition(&self, window: &Window) -> &str {
        if window.window_handle() == self.main_window {
            &self.marked
        } else {
            &self.settings_marked
        }
    }

    fn composition_mut(&mut self, window: &Window) -> &mut String {
        if window.window_handle() == self.main_window {
            &mut self.marked
        } else {
            &mut self.settings_marked
        }
    }
}

impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.composition(window).encode_utf16().collect();
        let part = units.get(range.clone())?;
        *actual = Some(range);
        String::from_utf16(part).ok()
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.composition(window).encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(
        &self,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        (!self.composition(window).is_empty())
            .then(|| 0..self.composition(window).encode_utf16().count())
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composition_mut(window).clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.window_handle() != self.main_window {
            self.settings_marked.clear();
            self.settings_input(text);
            cx.notify();
            return;
        }
        self.reset_blink(cx);
        self.marked.clear();
        if self.operations.is_some() || self.tab_menu.is_some() {
            return;
        }
        if self.rename.is_some() {
            self.rename_input(text);
        } else if self.tool.is_some() {
            self.tool_input(text, cx);
        } else if self.search.is_none()
            && !self.show_files
            && let Some(p) = self.current()
        {
            if !p.session.term.lock().mode().contains(TermMode::VI) {
                p.session.input(text.to_owned());
            }
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.window_handle() != self.main_window
            && self.settings.as_ref().is_some_and(|s| !s.editing_text())
        {
            return;
        }
        *self.composition_mut(window) = text.replace(['\r', '\n'], "");
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if window.window_handle() != self.main_window {
            return self.settings.as_ref()?.input_bounds;
        }
        self.rename
            .as_ref()
            .map(|edit| edit.bounds)
            .or_else(|| self.current().map(|p| p.cursor))
    }
    fn character_index_for_point(
        &mut self,
        _: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mouse_reports_preserve_sgr_coordinates_and_legacy_bytes() {
        assert_eq!(
            mouse_bytes(TermMode::SGR_MOUSE, 2, 300, 64, true),
            b"\x1b[<2;300;64m"
        );
        assert_eq!(
            mouse_bytes(TermMode::SGR_MOUSE, 32, 21, 7, false),
            b"\x1b[<32;21;7M"
        );
        assert_eq!(
            mouse_bytes(TermMode::empty(), 0, 200, 1, true),
            b"\x1b[M#\xe8!"
        );
        assert!(mouse_bytes(TermMode::empty(), 0, 224, 1, false).is_empty());
    }

    #[test]
    fn search_pattern_and_vi_copy_mode() {
        assert_eq!(build_search_pattern("Foo.*", false, false), r"(?i)Foo\.\*");
        assert_eq!(build_search_pattern("Foo.*", true, true), "(?-i)Foo.*");

        use alacritty_terminal::{
            Term,
            event::VoidListener,
            term::{Config, search::RegexSearch, test::TermSize},
            vte::ansi::Processor,
        };
        let mut term = Term::new(Config::default(), &TermSize::new(40, 10), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"Hello World foo 123\r\n");

        let mut re_ci = RegexSearch::new(&build_search_pattern("hello", false, false)).unwrap();
        assert!(
            term.search_next(
                &mut re_ci,
                Point::new(Line(0), Column(0)),
                alacritty_terminal::index::Direction::Right,
                Side::Left,
                None
            )
            .is_some()
        );
        let mut re_cs = RegexSearch::new(&build_search_pattern("hello", false, true)).unwrap();
        assert!(
            term.search_next(
                &mut re_cs,
                Point::new(Line(0), Column(0)),
                alacritty_terminal::index::Direction::Right,
                Side::Left,
                None
            )
            .is_none()
        );

        let mut re_rx = RegexSearch::new(&build_search_pattern(r"foo \d+", true, true)).unwrap();
        assert!(
            term.search_next(
                &mut re_rx,
                Point::new(Line(0), Column(0)),
                alacritty_terminal::index::Direction::Right,
                Side::Left,
                None
            )
            .is_some()
        );

        term.toggle_vi_mode();
        assert!(term.mode().contains(TermMode::VI));
        term.vi_goto_point(Point::new(Line(0), Column(0)));
        let mut sel = Selection::new(SelectionType::Simple, term.vi_mode_cursor.point, Side::Left);
        sel.include_all();
        term.selection = Some(sel);
        for _ in 0..4 {
            term.vi_motion(ViMotion::Right);
        }
        assert_eq!(term.selection_to_string().as_deref(), Some("Hello"));
    }
}
