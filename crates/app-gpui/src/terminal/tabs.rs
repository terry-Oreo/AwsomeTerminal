use super::*;
use unicode_width::UnicodeWidthStr;
mod picker;
pub(super) use picker::Picker;

/// Room for a centred icon and label plus symmetric margins for the hover button.
/// The strip can shrink these widths, then scroll once the captions get too narrow.
fn tab_width(title: &str) -> f32 {
    (title.width() as f32 * 6.8 + 68.).clamp(180., 280.)
}
const RENAME_WIDTH: f32 = 196.;

pub(super) struct FileTab {
    pub file: Entity<MySftpApp>,
    pub name: Option<String>,
    pub _subscriptions: [gpui::Subscription; 3],
}

pub(super) enum MovedTab {
    Terminal(Tab),
    File(FileTab),
}

#[derive(Clone, Copy, PartialEq)]
enum TabId {
    Terminal(uuid::Uuid),
    File(gpui::EntityId),
}

#[derive(Clone, Copy)]
pub(super) struct TabMenu {
    /// None presents the switcher. Actions always target a stable tab identity.
    target: Option<TabId>,
    x: Pixels,
    highlighted: usize,
}

impl TabMenu {
    pub(super) fn is_picker(self) -> bool {
        self.target.is_none()
    }

    fn new(target: Option<TabId>, x: Pixels, viewport: Pixels, highlighted: usize) -> Self {
        let mut menu = Self {
            target,
            x,
            highlighted,
        };
        menu.x = x.min(viewport - menu.width() - px(8.)).max(px(8.));
        menu
    }

    fn width(&self) -> Pixels {
        px(if self.is_picker() { 410. } else { 196. })
    }

    fn step(&mut self, next: bool, count: usize) {
        self.highlighted = adjacent_tab(next, self.highlighted, count).unwrap_or(0);
    }
}

struct Drag {
    owner: gpui::WindowId,
    tab: TabId,
    title: String,
}

struct Label(gpui::SharedString);

impl Render for Label {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(px(6.))
            .shadow_md()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg_elevated())
            .text_size(px(12.))
            .text_color(theme::text_primary())
            .child(self.0.clone())
    }
}

pub(crate) fn hint(
    text: impl Into<gpui::SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Label(text.clone())).into()
}

#[derive(Default)]
pub(super) struct Rename {
    value: String,
    caret: usize,
    selected: bool,
    pub bounds: Bounds<Pixels>,
    layout: Option<(gpui::ShapedLine, Pixels)>,
}

impl Rename {
    fn insert(&mut self, text: &str) {
        if self.selected {
            self.value.clear();
            self.caret = 0;
            self.selected = false;
        }
        let remaining = 80usize.saturating_sub(self.value.chars().count());
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(remaining)
            .collect();
        self.value.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    fn key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Workspace>) -> bool {
        let prev = self.value[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.value[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8());
        match (key.modifiers.platform, key.key.as_str()) {
            (true, "a") => {
                self.selected = true;
                return true;
            }
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&text);
                }
            }
            (true, "c" | "x") if self.selected => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.value.clone()));
                if key.key == "c" {
                    return true;
                }
                self.insert("");
            }
            (_, "backspace" | "delete") if self.selected => self.insert(""),
            (_, "backspace") => {
                self.value.drain(prev..self.caret);
                self.caret = prev;
            }
            (_, "delete") => {
                self.value.drain(self.caret..next);
            }
            (true, "left") | (_, "home") => self.caret = 0,
            (true, "right") | (_, "end") => self.caret = self.value.len(),
            (_, "left") => self.caret = if self.selected { 0 } else { prev },
            (_, "right") => {
                self.caret = if self.selected {
                    self.value.len()
                } else {
                    next
                }
            }
            _ => return false,
        }
        self.selected = false;
        true
    }
}

fn reorder<T>(list: &mut [T], selected: &mut usize, from: usize, to: usize) {
    if from >= list.len() || to >= list.len() || from == to {
        return;
    }
    if from < to {
        list[from..=to].rotate_left(1);
    } else {
        list[to..=from].rotate_right(1);
    }
    if *selected == from {
        *selected = to;
    } else if (from.min(to)..=from.max(to)).contains(selected) {
        if from < to {
            *selected -= 1;
        } else {
            *selected += 1;
        }
    }
}

fn take<T>(list: &mut Vec<T>, selected: &mut usize, index: usize) -> Option<T> {
    if index >= list.len() {
        return None;
    }
    let item = list.remove(index);
    if *selected > index || *selected == list.len() {
        *selected = selected.saturating_sub(1);
    }
    Some(item)
}

fn adjacent_tab(next: bool, selected: usize, count: usize) -> Option<usize> {
    if selected >= count {
        return None;
    }
    Some((selected + if next { 1 } else { count - 1 }) % count)
}

// Keep short titles when they are unambiguous. Never write the disambiguating
// suffix back into a user-assigned title.
fn identify_titles(
    entries: Vec<(String, Option<String>, Option<Remote>)>,
    shells: bool,
) -> Vec<String> {
    let mut hosts = std::collections::HashMap::new();
    let mut titles = std::collections::HashMap::new();
    for (label, _, remote) in &entries {
        *titles.entry(label.as_str()).or_insert(0) += 1;
        if let Some(remote) = remote {
            *hosts.entry(remote.host.as_str()).or_insert(0) += 1;
        }
    }
    let tabs = entries
        .iter()
        .map(|(name, path, remote)| {
            let label = match remote {
                Some(r)
                    if hosts[r.host.as_str()] > 1
                        || titles[name.as_str()] > 1
                        || r.port.is_some_and(|p| p != 22) =>
                {
                    let identity = r.endpoint();
                    if name == &r.host || *name == identity {
                        identity
                    } else {
                        format!("{name} · {identity}")
                    }
                }
                _ => name.clone(),
            };
            (label, path.clone())
        })
        .collect();
    directory_titles(tabs, shells)
}

/// Use the shortest directory suffix that identifies each connection. Tie-break
/// identical paths in tab order. User-assigned titles bypass this step entirely.
fn directory_titles(tabs: Vec<(String, Option<String>)>, include_single: bool) -> Vec<String> {
    let mut groups = std::collections::HashMap::<&str, Vec<usize>>::new();
    for (index, (label, path)) in tabs.iter().enumerate() {
        if path.is_some() {
            groups.entry(label).or_default().push(index);
        }
    }
    let mut titles = tabs.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>();
    for (host, ids) in groups
        .into_iter()
        .filter(|(host, ids)| (include_single && host.is_empty()) || ids.len() > 1)
    {
        let paths: Vec<_> = ids
            .iter()
            .map(|&i| tabs[i].1.as_deref().unwrap().trim_end_matches('/'))
            .collect();
        for (i, &index) in ids.iter().enumerate() {
            let path = paths[i];
            let mut suffix = if path.is_empty() { "/" } else { path };
            for (at, _) in path.rmatch_indices('/') {
                let candidate = &path[at + 1..];
                if paths
                    .iter()
                    .all(|&other| other == path || !other.ends_with(&path[at..]))
                {
                    suffix = candidate;
                    break;
                }
            }
            titles[index] = if host.is_empty() && path.len() == 2 && path.ends_with(':') {
                format!("{path}/")
            } else if host.is_empty() {
                suffix.to_owned()
            } else if host == suffix {
                host.to_owned()
            } else {
                format!("{host} · {suffix}")
            };
            if paths.iter().filter(|&&other| other == path).count() > 1 {
                let ordinal = paths[..=i].iter().filter(|&&other| other == path).count();
                titles[index].push_str(&format!(" ({ordinal})"));
            }
        }
    }
    titles
}

// Shell integration can return native Windows paths. Remote shells always
// return POSIX paths, where a backslash may be part of a file name.
fn display_path(path: &std::path::Path, local: bool) -> String {
    let path = path.to_string_lossy();
    if local && cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

fn pane_caption(pane: &Pane) -> String {
    if pane.exited {
        return tr("已退出").into();
    }
    if let Some(remote) = pane.active_remote() {
        return remote.host.clone();
    }
    if let Some(dir) = pane.active_remote_cwd() {
        let path = display_path(dir, true);
        return path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&path)
            .to_owned();
    }
    pane.title.clone()
}

fn split_caption(labels: impl Iterator<Item = String>) -> String {
    let mut names = Vec::new();
    for name in labels {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut label = names[..names.len().min(2)].join(" / ");
    if names.len() > 2 {
        label.push_str(&format!(" +{}", names.len() - 2));
    }
    label
}

fn pane_detail(pane: &Pane) -> String {
    let mut label = pane
        .active_remote()
        .map(Remote::endpoint)
        .unwrap_or_else(|| pane.title.clone());
    if let Some(dir) = pane.active_remote_cwd() {
        let path = dir.to_string_lossy();
        if !label.contains(path.as_ref()) {
            label.push_str(" · ");
            label.push_str(&path);
        }
    }
    label
}

impl Workspace {
    pub(super) fn visible_tab_selection(&self) -> (usize, usize) {
        if self.show_files {
            (self.file_index, self.files.len())
        } else {
            (self.active, self.tabs.len())
        }
    }

    pub(super) fn cycle_tab(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (selected, count) = self.visible_tab_selection();
        if let Some(next) = adjacent_tab(forward, selected, count)
            && next != selected
        {
            self.action(Action::Select(next), w, cx);
        }
    }

    fn tab_id(&self, i: usize) -> Option<TabId> {
        if self.show_files {
            Some(TabId::File(self.files.get(i)?.file.entity_id()))
        } else {
            Some(TabId::Terminal(self.tabs.get(i)?.panes.first()?.session.id))
        }
    }

    /// Use the shortest unique directory for shells, and add the path to
    /// file connections only when several tabs point at the same host.
    pub(super) fn navigation_titles(&self, cx: &gpui::App) -> Vec<String> {
        if !self.show_files {
            return self.terminal_titles();
        }
        let files = self
            .files
            .iter()
            .map(|tab| {
                let file = tab.file.read(cx);
                if let Some(custom) = &tab.name {
                    return (custom.clone(), None, None);
                }
                (
                    file.tab_title(),
                    file.connection_info().map(|(_, _, path)| path),
                    file.ssh_identity(),
                )
            })
            .collect();
        identify_titles(files, false)
    }

    // The permissions list must identify each terminal exactly like its tab,
    // even while the Files page is active.
    pub(super) fn terminal_titles(&self) -> Vec<String> {
        let tabs = self
            .tabs
            .iter()
            .map(|tab| {
                if let Some(custom) = &tab.name {
                    return (custom.clone(), None, None);
                }
                if tab.panes.len() > 1 {
                    return (
                        split_caption(tab.panes.iter().map(pane_caption)),
                        None,
                        None,
                    );
                }
                let pane = &tab.panes[tab.active];
                if pane.exited {
                    return (tr("已退出").into(), None, None);
                }
                let remote = pane.active_remote().cloned();
                let path = pane
                    .active_remote_cwd()
                    .map(|dir| display_path(dir, remote.is_none()));
                let title = remote.as_ref().map(|r| r.host.clone()).unwrap_or_else(|| {
                    if path.is_some() {
                        String::new()
                    } else {
                        pane.title.clone()
                    }
                });
                (title, path, remote)
            })
            .collect();
        identify_titles(tabs, true)
    }

    pub(super) fn tab_help(&self, i: usize, title: &str, cx: &gpui::App) -> String {
        let mut help = self
            .prefs
            .shortcuts
            .hint(&format!("select_tab_{}", i + 1), title);
        let mut append = |line: String| {
            if !line.is_empty() && line != title {
                help.push('\n');
                help.push_str(&line);
            }
        };
        if self.show_files {
            if let Some(tab) = self.files.get(i) {
                let file = tab.file.read(cx);
                if let Some((host, protocol, path)) = file.connection_info() {
                    let endpoint = file.ssh_identity().map(|r| r.endpoint()).unwrap_or(host);
                    append(format!("{protocol} · {endpoint} · {path}"));
                }
            }
        } else if let Some(tab) = self.tabs.get(i) {
            for pane in &tab.panes {
                append(pane_detail(pane));
            }
        }
        help.push('\n');
        help.push_str(tr("双击改名，右键查看更多操作"));
        help
    }

    pub(super) fn tab_icon(&self, i: usize, cx: &gpui::App) -> Option<Icon> {
        if self.show_files {
            let file = self.files.get(i)?.file.read(cx);
            return Some(
                if file.connection_info().is_some_and(|(_, p, _)| p == "S3") {
                    Icon::Cloud
                } else {
                    Icon::Folder
                },
            );
        }
        let tab = self.tabs.get(i)?;
        let pane = &tab.panes[tab.active];
        if tab.panes.len() > 1 {
            Some(Icon::Split)
        } else if pane.exited {
            None
        } else if pane.active_remote().is_some() {
            Some(Icon::Server)
        } else {
            Some(Icon::Terminal)
        }
    }

    pub(super) fn reorder_tab(
        &mut self,
        from: usize,
        to: usize,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_files {
            reorder(&mut self.files, &mut self.file_index, from, to);
        } else {
            reorder(&mut self.tabs, &mut self.active, from, to);
        }
        self.tab_scroll
            .scroll_to_item(self.visible_tab_selection().0);
        self.global_search = None;
        self.tool = None;
        self.hits.clear();
        self.checkpoint(w);
        cx.notify();
    }

    pub(super) fn open_tab_menu(
        &mut self,
        i: usize,
        x: Pixels,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tab_id(i) {
            self.tab_menu = Some(TabMenu::new(Some(id), x, w.viewport_size().width, 0));
            cx.notify();
        }
    }

    fn choose_tab_menu(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_menu.take() else {
            return;
        };
        let count = self.visible_tab_selection().1;
        cx.notify();
        if let Some(id) = menu.target {
            let Some(i) = (0..count).find(|&i| self.tab_id(i) == Some(id)) else {
                return;
            };
            match row {
                0 => self.begin_rename(i, w, cx),
                1 => self.move_tab(i, w, cx),
                2 => self.close_tab(i, w, cx),
                _ => {}
            }
        } else {
            let entry = self
                .picker
                .as_ref()
                .and_then(|p| p.visible.get(row).map(|&id| &p.choices[id]))
                .map(|c| (c.owner, c.id));
            self.dismiss_picker(w, cx);
            if let Some((owner, id)) = entry {
                if owner == self.main_window {
                    self.go_to_choice(id, w, cx);
                } else if let Some(handle) = owner.downcast::<Self>() {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |s, w, cx| s.go_to_choice(id, w, cx));
                    });
                }
            }
        }
    }

    pub(super) fn begin_rename(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab_id(i).is_none() {
            return;
        }
        self.action(Action::Select(i), w, cx);
        let value = if self.show_files {
            let tab = &self.files[i];
            tab.name
                .clone()
                .unwrap_or_else(|| tab.file.read(cx).tab_title())
        } else {
            self.tabs[i]
                .name
                .clone()
                .unwrap_or_else(|| self.navigation_titles(cx).swap_remove(i))
        };
        self.rename = Some(Rename {
            caret: value.len(),
            value,
            selected: true,
            ..Default::default()
        });
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.rename.take() else {
            return;
        };
        self.marked.clear();
        if save {
            let value = edit.value.trim();
            let name = (!value.is_empty()).then(|| value.to_owned());
            if self.show_files {
                self.files[self.file_index].name = name;
            } else {
                self.tabs[self.active].name = name;
                self.checkpoint(w);
            }
        }
        self.focus_page(w, cx);
    }

    pub(super) fn tab_key(
        &mut self,
        ks: &gpui::Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(mut menu) = self.tab_menu {
            let count = if menu.is_picker() {
                if let Some(p) = &self.picker
                    && p.input.read(cx).composing()
                {
                    return false;
                }
                self.picker.as_ref().map_or(0, |p| p.visible.len())
            } else {
                3
            };
            match ks.key.as_str() {
                "up" | "down" => {
                    menu.step(ks.key == "down", count);
                    if menu.is_picker() {
                        self.tab_picker_scroll.scroll_to_item(menu.highlighted);
                    }
                    self.tab_menu = Some(menu);
                }
                "escape" => self.dismiss_picker(w, cx),
                "enter" if count > 0 => self.choose_tab_menu(menu.highlighted, w, cx),
                _ if menu.is_picker() => return false,
                "space" => self.choose_tab_menu(menu.highlighted, w, cx),
                _ => self.tab_menu = None,
            }
            cx.notify();
            return true;
        }
        let Some(edit) = &mut self.rename else {
            return false;
        };
        if !self.marked.is_empty() {
            return false;
        }
        match ks.key.as_str() {
            "escape" => self.finish_rename(false, w, cx),
            "enter" => self.finish_rename(true, w, cx),
            _ if edit.key(ks, cx) => cx.notify(),
            _ => return false,
        }
        true
    }

    pub(super) fn rename_input(&mut self, text: &str) {
        if let Some(edit) = &mut self.rename {
            edit.insert(text);
        }
    }

    fn remove_tab(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
        moving: bool,
    ) -> Option<MovedTab> {
        let tab = if self.show_files {
            MovedTab::File(take(&mut self.files, &mut self.file_index, i)?)
        } else {
            MovedTab::Terminal(take(&mut self.tabs, &mut self.active, i)?)
        };
        self.tab_menu = None;
        self.maximized = false;
        self.hovered_link = None;
        self.show_files = !self.files.is_empty() && (self.show_files || self.tabs.is_empty());
        if self.tabs.is_empty() {
            self.prefs.selected = self.prefs.local_default_index();
        }
        if self.tabs.is_empty() && self.files.is_empty() {
            self.checkpoint(w);
            if moving || matches!(tab, MovedTab::File(_)) {
                self.action(Action::Tab, w, cx);
            } else {
                w.remove_window();
            }
        } else {
            let selected = if self.show_files {
                self.file_index
            } else {
                self.active
            };
            self.action(Action::Select(selected), w, cx);
        }
        Some(tab)
    }

    pub(super) fn close_tab(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        if !self.show_files
            && let Some(tab) = self.tabs.get(i)
            && (tab.panes.len() > 1
                || tab
                    .panes
                    .iter()
                    .any(|p| p.close_reason(&self.prefs).is_some()))
        {
            let sessions: Vec<_> = tab
                .panes
                .iter()
                .map(|p| (p.session.id, p.close_reason(&self.prefs)))
                .collect();
            let count = tab.panes.iter().filter(|p| !p.exited).count();
            let name = self.navigation_titles(cx).swap_remove(i);
            let title = tf!("关闭标签“{name}”？", "Close “{name}”?");
            let panes = sessions.len();
            let mut message = tf!(
                "将关闭 {panes} 个分屏，影响 {count} 个活动会话。",
                "Closing {panes} panes will affect {count} active sessions."
            );
            let reasons = sessions
                .iter()
                .filter_map(|(_, reason)| reason.clone())
                .collect::<Vec<_>>();
            if !reasons.is_empty() {
                message.push('\n');
                message.push_str(&closing::summary(&reasons));
            }
            let reply = w.prompt(
                gpui::PromptLevel::Warning,
                &title,
                Some(&message),
                &[
                    gpui::PromptButton::cancel(tr("取消")),
                    gpui::PromptButton::new(tr("关闭标签")),
                ],
                cx,
            );
            let main = self.main_window.downcast::<Self>().unwrap();
            cx.spawn(async move |_, cx| {
                if matches!(reply.await, Ok(1)) {
                    let _ = main.update(cx, |s, w, cx| {
                        if !s.show_files
                            && let Some(index) = s.tabs.iter().position(|t| {
                                t.panes.len() == sessions.len()
                                    && t.panes.iter().zip(&sessions).all(|(p, (id, reason))| {
                                        p.session.id == *id
                                            && p.close_reason(&s.prefs)
                                                .is_none_or(|r| Some(&r) == reason.as_ref())
                                    })
                            })
                        {
                            s.close_confirmed(index, w, cx);
                        }
                    });
                }
            })
            .detach();
            cx.notify();
            return;
        }
        self.close_confirmed(i, w, cx);
    }

    fn close_confirmed(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(MovedTab::Terminal(tab)) = self.remove_tab(i, w, cx, false) {
            for pane in tab.panes {
                pane.session.close();
            }
        }
    }

    pub(super) fn accept_tab(&mut self, moved: MovedTab, w: &mut Window, cx: &mut Context<Self>) {
        match moved {
            MovedTab::Terminal(mut tab) => {
                for pane in &mut tab.panes {
                    *pane.event_owner.borrow_mut() = Some(cx.weak_entity());
                    self.next_id = self.next_id.max(pane.id + 1);
                    pane.mouse_down = None;
                }
                self.prefs.selected = tab.profile;
                self.tabs.push(tab);
            }
            MovedTab::File(tab) => {
                self.prefs.selected = self.prefs.local_default_index();
                tab.file
                    .update(cx, |file, _| file.window = w.window_handle());
                self.attach_file(tab.file, tab.name, w, cx);
                self.show_files = true;
            }
        }
    }

    pub(super) fn move_tab(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.tab_menu = None;
        let Some(id) = self.tab_id(i) else { return };
        let source = self.main_window.downcast::<Self>().unwrap();
        let mut bounds = w.window_bounds().get_bounds();
        bounds.origin += gpui::point(px(24.), px(24.));
        let options = crate::workspace_options(&self.prefs, bounds);
        let bridge = self.bridge.clone();
        let prefs = self.prefs.clone();
        // Only take ownership once macOS has created the destination.
        let task = cx.open_window(options, move |window, cx| {
            let moved = source
                .update(cx, |s, w, cx| {
                    if s.tab_id(i) != Some(id) {
                        return None;
                    }
                    s.remove_tab(i, w, cx, true)
                })
                .ok()
                .flatten();
            cx.new(|cx| Self::with_tab(bridge, prefs, Startup::Move(moved), window, cx))
        });
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.terminal_error =
                        Some(tf!("无法打开独立窗口 · {e}", "Could not open window · {e}"));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn rename_view(&self, edit: &Rename, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.entity();
        let composing = !self.marked.is_empty();
        let mut text = edit.value.clone();
        let mut caret = edit.caret;
        if composing {
            if edit.selected {
                text.clear();
                caret = 0;
            }
            text.insert_str(caret, &self.marked);
            caret += self.marked.len();
        }
        let line = crate::text_input::InputLine {
            text,
            caret,
            selected: if edit.selected && !composing {
                0..edit.value.len()
            } else {
                0..0
            },
            focused: true,
            placeholder: false,
            font_size: px(13.),
        };
        div()
            .id("rename-tab")
            .role(gpui::Role::TextInput)
            .aria_label(tr("重命名标签"))
            .aria_value(edit.value.clone())
            .flex_initial()
            .flex()
            .items_center()
            .relative()
            .min_w(px(132.))
            .w(px(RENAME_WIDTH))
            .h(px(27.))
            .rounded(px(6.))
            .px(px(7.))
            .bg(theme::bg_base())
            .border_1()
            .border_color(theme::accent_cyan())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, ev: &gpui::MouseDownEvent, _, cx| {
                            if let Some(edit) = &mut s.rename
                                && let Some((line, origin)) = &edit.layout
                                && s.marked.is_empty()
                            {
                                edit.caret = edit.value.floor_char_boundary(
                                    line.closest_index_for_x(ev.position.x - *origin),
                                );
                                edit.selected = ev.click_count > 1;
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, w, cx| {
                                let layout = line.paint(bounds, w, cx);
                                owner.update(cx, |s, cx| {
                                    if let Some(edit) = &mut s.rename {
                                        edit.bounds = bounds;
                                        edit.layout = Some(layout);
                                        w.handle_input(
                                            &s.focus,
                                            ElementInputHandler::new(bounds, cx.entity()),
                                            cx,
                                        );
                                    }
                                });
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(
                Icon::Check
                    .view(15.)
                    .text_color(theme::accent_cyan())
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| s.finish_rename(true, w, cx)),
                    ),
            )
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.finish_rename(true, w, cx)))
    }

    pub(super) fn tab_strip(
        &self,
        titles: Vec<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (selected, count) = self.visible_tab_selection();
        let mut strip_width = 0.;
        let mut strip = div()
            .id("sessions")
            .role(gpui::Role::TabList)
            .aria_label(tf!("标签页", "Tabs"))
            .track_scroll(&self.tab_scroll)
            .flex()
            .flex_initial()
            .h_full()
            .items_center()
            .min_w_0()
            .overflow_x_scroll();
        for (i, title) in titles.into_iter().enumerate() {
            let active = i == selected;
            if active && let Some(edit) = &self.rename {
                strip_width += RENAME_WIDTH;
                strip = strip.child(self.rename_view(edit, cx));
                continue;
            }
            let width = tab_width(&title);
            strip_width += width;
            let drag = Drag {
                owner: self.main_window.window_id(),
                tab: self.tab_id(i).unwrap(),
                title: title.clone(),
            };
            let color = if active {
                theme::accent_green()
            } else {
                theme::text_secondary()
            };
            let icon = self.tab_icon(i, cx);
            let help = self.tab_help(i, &title, cx);
            let close_label = format!("{} · {}", tr("关闭标签"), title);
            let tab = div()
                .id(("tab", i))
                .role(gpui::Role::Tab)
                .aria_label(title.clone())
                .aria_selected(active)
                .group("workspace-tab")
                .relative()
                .flex_initial()
                .w(px(width))
                .min_w(px(if active { 132. } else { 116. }))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .px(px(24.))
                .mt(px(5.))
                .h(px(chrome::BAR_HEIGHT - 5.))
                .rounded_t(px(6.))
                .cursor_pointer()
                .when(active, |d| d.bg(theme::bg_base()))
                .when(!active, |d| d.hover(|d| d.bg(theme::bg_hover())))
                .when(!active && i + 1 < count && i + 1 != selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right_0()
                            .top(px(7.))
                            .h(px(17.))
                            .w(px(1.))
                            .bg(theme::border_strong()),
                    )
                })
                .tooltip(hint(help))
                .when_some(icon, |d, icon| d.child(icon.view(15.).text_color(color)))
                .when(icon.is_none(), |d| d.child(theme::dot(false)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(active, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(if active {
                            theme::text_primary()
                        } else {
                            theme::text_secondary()
                        })
                        .child(title),
                )
                .child(
                    div()
                        .id(("close-tab", i))
                        .role(gpui::Role::Button)
                        .aria_label(close_label)
                        .absolute()
                        .right(px(3.))
                        .top(px(6.))
                        .size(px(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .opacity(0.)
                        .group_hover("workspace-tab", |d| d.opacity(1.))
                        .hover(|d| d.bg(theme::tint(theme::text_primary(), 0.1)))
                        .tooltip(hint(tr("关闭标签")))
                        .child(Icon::Close.view(13.).text_color(theme::text_primary()))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.close_tab(i, w, cx);
                        })),
                )
                .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                    if e.click_count() == 2 {
                        s.begin_rename(i, w, cx);
                    } else {
                        s.action(Action::Select(i), w, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &gpui::MouseDownEvent, w, cx| {
                        s.open_tab_menu(i, e.position.x, w, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |s, _, w, cx| s.close_tab(i, w, cx)),
                )
                .on_drag(drag, |data, _, _, cx| {
                    cx.new(|_| Label(data.title.clone().into()))
                })
                .drag_over::<Drag>(|d, _, _, _| d.bg(theme::bg_selected()))
                .on_drop(cx.listener(move |s, drag: &Drag, w, cx| {
                    if drag.owner != s.main_window.window_id() {
                        return;
                    }
                    let Some(from) = (0..count).find(|&j| s.tab_id(j) == Some(drag.tab)) else {
                        return;
                    };
                    s.reorder_tab(from, i, w, cx);
                }));
            strip = strip.child(tab);
        }
        strip.w(px(strip_width))
    }

    pub(super) fn tab_menu_view(
        &self,
        state: TabMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut menu = div()
            .id("tab-menu")
            .role(gpui::Role::Menu)
            .absolute()
            .left(state.x)
            .top(px(chrome::BAR_HEIGHT - 4.))
            .w(state.width())
            .occlude()
            .rounded(px(12.))
            .shadow_lg()
            .p(px(5.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg_elevated())
            .on_mouse_down_out(cx.listener(|s, _, w, cx| {
                s.dismiss_picker(w, cx);
            }));
        let mut container = div()
            .id("tab-picker-results")
            .flex()
            .flex_col()
            .max_h(px(358.));
        let picker = state.is_picker();
        let items = [
            (Icon::Edit, tr("重命名标签")),
            (Icon::PopOut, tr("移到独立窗口")),
            (Icon::Close, tr("关闭标签")),
        ];
        let entries = self.picker.as_ref().filter(|_| picker);
        if let Some(p) = entries {
            menu = menu.child(div().mb(px(6.)).child(p.input.clone()));
            container = container
                .overflow_y_scroll()
                .track_scroll(&self.tab_picker_scroll);
            if p.visible.is_empty() {
                menu = menu.child(div().p(px(10.)).child(tr("没有匹配项")));
            }
        }
        for row in 0..entries.map_or(items.len(), |p| p.visible.len()) {
            let entry = entries.map(|p| &p.choices[p.visible[row]]);
            let (icon, label) = if let Some(c) = entry {
                (c.current.then_some(Icon::Check), c.label.clone())
            } else {
                (Some(items[row].0), items[row].1.to_owned())
            };
            container = container.child(
                div()
                    .id(("tab-menu-item", row))
                    .role(gpui::Role::MenuItem)
                    .aria_label(label.clone())
                    .when_some(entry, |d, c| {
                        d.aria_description(c.detail.clone())
                            .aria_selected(state.highlighted == row)
                            .tooltip(hint(format!("{}\n{}", c.label, c.detail)))
                    })
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap(px(8.))
                    .h(px(if picker { 48. } else { 30. }))
                    .px(px(9.))
                    .text_size(px(13.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(row == state.highlighted, |d| d.bg(theme::bg_selected()))
                    .on_mouse_move(cx.listener(move |s, _, _, cx| {
                        if let Some(menu) = &mut s.tab_menu
                            && menu.highlighted != row
                        {
                            menu.highlighted = row;
                            cx.notify();
                        }
                    }))
                    .child(div().w(px(16.)).flex_none().when_some(icon, |d, i| {
                        d.child(
                            i.view(15.)
                                .when(picker, |i| i.text_color(theme::accent_cyan())),
                        )
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(label))
                            .when_some(entry, |d, c| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(theme::text_secondary())
                                        .child(c.detail.clone()),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.choose_tab_menu(row, w, cx);
                    })),
            );
        }
        menu.child(container)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_host_distinguishes_users_and_ports_without_a_working_directory() {
        let remote = |user: &str, port: u16| {
            let mut p = core_model::SftpProfile::new("atlas");
            p.username = Some(user.into());
            p.port = Some(port);
            Some(Remote::from_profile(&p))
        };
        let tabs = vec![
            ("build".to_owned(), None, remote("qa", 22)),
            ("build".to_owned(), None, remote("ops", 2222)),
        ];
        assert_eq!(
            identify_titles(tabs, true),
            ["build · qa@atlas:22", "build · ops@atlas:2222"]
        );
        assert_eq!(
            identify_titles(vec![("atlas".into(), None, remote("qa", 22))], true),
            ["atlas"]
        );
        assert_eq!(
            identify_titles(vec![("atlas".into(), None, remote("qa", 2222))], true),
            ["qa@atlas:2222"]
        );
    }

    #[test]
    fn split_captions_keep_pane_order_and_avoid_repeating_names() {
        let caption = |names: &[&str]| split_caption(names.iter().map(|s| s.to_string()));
        assert_eq!(caption(&["web", "worker"]), "web / worker");
        assert_eq!(caption(&["web", "web"]), "web");
        assert_eq!(
            caption(&["web", "worker", "web", "shell"]),
            "web / worker +1"
        );
    }

    #[test]
    fn tab_width_reserves_room_for_splits_and_wide_characters_without_growing_unbounded() {
        let ordinary = tab_width("atlas-api");
        let split = tab_width("atlas-web / atlas-worker");
        assert_eq!(ordinary, tab_width("atlas-docs"));
        assert!(split > ordinary);
        assert_eq!(
            tab_width("音乐图书目录选集测试"),
            tab_width(&"a".repeat(20))
        );
        assert_eq!(tab_width(&"x".repeat(1000)), 280.);
    }

    #[cfg(windows)]
    #[test]
    fn native_paths_use_the_shortest_unique_trailing_components() {
        let local = |p: &str| {
            (
                String::new(),
                Some(display_path(std::path::Path::new(p), true)),
            )
        };
        assert_eq!(
            directory_titles(
                vec![
                    local(r"C:\Users\me\workspace\atlas"),
                    local(r"D:\project\发布\"),
                    local(r"D:\project\atlas"),
                    local(r"C:\"),
                ],
                true
            ),
            ["workspace/atlas", "发布", "project/atlas", "C:/"]
        );
        assert_eq!(
            display_path(std::path::Path::new(r"/srv/a\b"), false),
            r"/srv/a\b"
        );
    }

    #[test]
    fn tab_picker_stays_in_window_and_wraps_at_both_ends() {
        let mut menu = TabMenu::new(None, px(950.), px(960.), 4);
        assert_eq!(menu.x + menu.width(), px(952.));
        menu.step(true, 5);
        assert_eq!(menu.highlighted, 0);
        menu.step(false, 5);
        assert_eq!(menu.highlighted, 4);
        assert_eq!(TabMenu::new(None, px(-100.), px(960.), 0).x, px(8.));
    }

    #[test]
    fn local_shells_use_distinct_directories_without_overwriting_custom_names() {
        let local = |path: &str| (String::new(), Some(path.into()));
        assert_eq!(
            directory_titles(
                vec![
                    local("/code/atlas"),
                    local("/tmp/atlas"),
                    local("/tmp/atlas"),
                    local("/"),
                    ("prod".into(), Some("/opt/site".into())),
                    ("custom".into(), None),
                ],
                true
            ),
            [
                "code/atlas",
                "tmp/atlas (1)",
                "tmp/atlas (2)",
                "/",
                "prod",
                "custom"
            ]
        );
    }

    #[test]
    fn repeated_hosts_use_the_shortest_unique_directory_suffix() {
        let tab = |path: &str| ("dev-01".into(), Some(path.into()));
        assert_eq!(
            directory_titles(
                vec![
                    tab("/srv/atlas"),
                    tab("/log/atlas/"),
                    tab("/log/atlas"),
                    tab("/"),
                    ("logs".into(), None)
                ],
                false
            ),
            [
                "dev-01 · srv/atlas",
                "dev-01 · log/atlas (1)",
                "dev-01 · log/atlas (2)",
                "dev-01 · /",
                "logs"
            ]
        );
        assert_eq!(
            directory_titles(vec![tab("/tmp"), ("custom".into(), None)], false),
            ["dev-01", "custom"]
        );
    }

    #[test]
    fn bracket_shortcuts_cycle_tabs_without_stealing_pane_keys() {
        let target = |key: &'static str, index, count| {
            let Action::CycleTab(next) =
                Shortcuts::default().action(&gpui::Keystroke::parse(key).unwrap(), true)?
            else {
                return None;
            };
            adjacent_tab(next, index, count)
        };
        for key in ["cmd-shift-[", "cmd-{"] {
            assert_eq!(target(key, 2, 4), Some(1));
            assert_eq!(target(key, 0, 12), Some(11));
        }
        for key in ["cmd-shift-]", "cmd-}"] {
            assert_eq!(target(key, 2, 4), Some(3));
            assert_eq!(target(key, 11, 12), Some(0));
            assert_eq!(target(key, 0, 1), Some(0));
            assert_eq!(target(key, 0, 0), None);
        }
        for key in ["cmd-[", "cmd-]", "shift-[", "}", "cmd-alt-{", "cmd-ctrl-}"] {
            assert_eq!(target(key, 1, 3), None);
        }
    }

    #[test]
    fn drag_preserves_identity_of_active_tab_in_both_directions() {
        for from in 0..5 {
            for to in 0..5 {
                for active in 0..5 {
                    let mut tabs = [0, 1, 2, 3, 4];
                    let mut selected = active;
                    reorder(&mut tabs, &mut selected, from, to);
                    assert_eq!(tabs[selected], active);
                    assert_eq!(tabs[to], from);
                    assert!(tabs.into_iter().filter(|&i| i != from).is_sorted());
                }
            }
        }
    }

    #[test]
    fn closing_a_background_tab_keeps_focus_and_closing_the_last_selects_its_neighbor() {
        let mut tabs = vec!["one", "two", "three", "four"];
        let mut selected = 2;
        assert_eq!(take(&mut tabs, &mut selected, 0), Some("one"));
        assert_eq!(tabs[selected], "three");
        assert_eq!(take(&mut tabs, &mut selected, 1), Some("three"));
        assert_eq!(tabs[selected], "four");
        assert_eq!(take(&mut tabs, &mut selected, 1), Some("four"));
        assert_eq!(tabs[selected], "two");
        assert_eq!(take(&mut tabs, &mut selected, 0), Some("two"));
        assert_eq!(take(&mut tabs, &mut selected, 0), None);
        assert_eq!(selected, 0);
    }

    #[test]
    fn rename_accepts_unicode_and_keeps_paste_on_one_line() {
        let mut edit = Rename {
            value: "zsh".into(),
            selected: true,
            ..Default::default()
        };
        edit.insert("黄河\n🚀\r\t");
        edit.caret = "黄河".len();
        edit.insert(" · 监测");
        assert_eq!(edit.value, "黄河 · 监测🚀");
        edit.insert(&"雨".repeat(100));
        assert_eq!(edit.value.chars().count(), 80);
        assert!(edit.value.is_char_boundary(edit.caret));
    }
}
