//! Resolve a command in the focused window before changing any workspace state.
//! A panel command must not run the normal workspace cleanup (which dismisses it).
use super::*;
use crate::terminal::{TermMode, Workspace};
use gpui::{Context, Focusable, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::terminal) enum Panel {
    Regex,
    Case,
    Previous,
    Next,
    Close,
    More,
    Choose,
    EditHistory,
    Paste,
}

impl Panel {
    // None means the inline Find field, not the terminal underneath it.
    fn active(self, tool: Option<Tool>) -> bool {
        match self {
            Self::Regex | Self::Case => matches!(tool, None | Some(Tool::Global)),
            Self::Previous | Self::Next => tool != Some(Tool::PasteEdit),
            Self::Close => true,
            Self::More => tool == Some(Tool::Global),
            Self::Choose => tool.is_some() && tool != Some(Tool::PasteEdit),
            Self::EditHistory => tool == Some(Tool::PasteHistory),
            Self::Paste => tool == Some(Tool::PasteEdit),
        }
    }
}

impl Action {
    pub(in crate::terminal) fn application_key(&self) -> bool {
        matches!(
            self,
            Self::Settings | Self::DebugMode | Self::System(_) | Self::Edit(_)
        )
    }

    pub(in crate::terminal) fn repeatable(&self) -> bool {
        matches!(
            self,
            Self::Zoom(_) | Self::Scroll(_) | Self::Panel(Panel::Previous | Panel::Next)
        )
    }
}

impl Command {
    pub(in crate::terminal) fn settings_only(&self) -> bool {
        matches!(
            self.action,
            Action::Options(OptionCommand::Find | OptionCommand::Search | OptionCommand::Close)
        )
    }

    pub(in crate::terminal) fn mcp_action(&self, workspace: &Workspace) -> Option<Action> {
        let available = match self.action {
            Action::Panel(panel) => {
                (workspace.search.is_some() || workspace.tool.is_some())
                    && panel.active(workspace.tool)
            }
            _ if self.settings_only() => workspace.settings_window.is_some(),
            _ => self.available_on(workspace.show_files),
        };
        available.then(|| self.action.clone())
    }

    pub(super) fn local(&self) -> bool {
        self.settings_only() || matches!(self.action, Action::Panel(_))
    }

    fn in_settings(&self) -> bool {
        self.action.application_key()
            || matches!(
                self.action,
                Action::Options(_)
                    | Action::ResourceValues
                    | Action::NewProfile
                    | Action::UndoDeleteProfile
                    | Action::PinProfile
                    | Action::Scrollback(_)
                    | Action::Cursor
                    | Action::Blink
                    | Action::SolidAnsi
                    | Action::Strength(_)
                    | Action::Transparency(_)
                    | Action::Image
                    | Action::RemoveImage
                    | Action::Fit
                    | Action::Mix(_)
                    | Action::Restore
                    | Action::ProtectUnknown
                    | Action::SidebarRight(_)
                    | Action::Toggle
                    | Action::Blur
                    | Action::Zoom(_)
                    | Action::ResetZoom
            )
    }

    // The same key may have different meanings in mutually exclusive editors.
    // In particular ⌘Enter in Paste Edit and ⌘Enter in the terminal coexist.
    pub(super) fn overlaps(&self, other: &Command) -> bool {
        if self.settings_only() || other.settings_only() {
            return self.in_settings() && other.in_settings();
        }
        match (&self.action, &other.action) {
            (Action::Panel(a), Action::Panel(b)) => [
                None,
                Some(Tool::Global),
                Some(Tool::PasteHistory),
                Some(Tool::PasteEdit),
            ]
            .into_iter()
            .any(|tool| a.active(tool) && b.active(tool)),
            (Action::Panel(panel), action) | (action, Action::Panel(panel)) => {
                action.application_key()
                    || panel.active(None)
                    || (panel.active(Some(Tool::PasteHistory))
                        && matches!(action, Action::Tool(Tool::History | Tool::PasteHistory)))
            }
            _ => true,
        }
    }
}

impl Shortcuts {
    pub(in crate::terminal) fn settings_action(&self, ks: &Keystroke) -> Option<Action> {
        self.matching(ks, Command::in_settings)
    }

    pub(in crate::terminal) fn panel_action(
        &self,
        ks: &Keystroke,
        tool: Option<Tool>,
    ) -> Option<Action> {
        self.matching(
            ks,
            |cmd| matches!(cmd.action, Action::Panel(p) if p.active(tool)),
        )
    }
}

// Menu and configurable editing aliases share the same focus check. Dispatch
// the standard key to the editor so a paste cannot fall through to a new PTY.
pub(in crate::terminal) fn edit_key(key: &'static str, w: &mut Window, cx: &mut gpui::App) {
    let focus = w.focused(cx);
    w.defer(cx, move |w, cx| {
        if focus.is_some() && w.focused(cx) == focus {
            w.dispatch_event(
                gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                    keystroke: Keystroke::parse(key).expect("native editing shortcut"),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        }
    });
}

impl Workspace {
    pub(in crate::terminal) fn run_context_action(
        &mut self,
        action: &Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match *action {
            Action::System(make) | Action::Menu(make) => w.dispatch_action(make(), cx),
            Action::Edit(key) => edit_key(key, w, cx),
            Action::Options(cmd) => self.option_command(cmd, w, cx),
            Action::Panel(cmd) => self.panel_command(cmd, w, cx),
            Action::Host(cmd) => self.host_command(cmd, w, cx),
            Action::Operation(cmd) => self.operation_command(cmd, w, cx),
            Action::Debug(cmd) => {
                if let Some(panel) = self.debug.clone() {
                    let refocus =
                        matches!(cmd, DebugCommand::Toggle) && self.debug_search_focused(w, cx);
                    panel.update(cx, |p, cx| p.run_command(cmd, w, cx));
                    if refocus {
                        self.focus_page(w, cx);
                    }
                }
            }
            Action::File(cmd) => {
                if self.show_files
                    && self
                        .files
                        .get(self.file_index)
                        .is_some_and(|tab| tab.file.read(cx).allows_shortcut(cmd, w, cx))
                {
                    self.file_command(cmd, w, cx);
                }
            }
            Action::Transfer(cmd) => {
                if let Some(panel) = &self.activity
                    && panel.focus_handle(cx).contains_focused(w, cx)
                    && !self.file_overlay(cx)
                {
                    panel.update(cx, |p, cx| p.run_command(cmd, w, cx));
                }
            }
            Action::ResourceInfo => self.toggle_resource_details(cx),
            Action::ResourceValues => self.toggle_resource_values(cx),
            Action::Scroll(scroll) => {
                if !self.show_files
                    && let Some(pane) = self.current()
                {
                    let mut term = pane.session.term.lock();
                    if !term.mode().contains(TermMode::ALT_SCREEN) {
                        term.scroll_display(scroll);
                        cx.notify();
                    }
                }
            }
            _ => return false,
        }
        true
    }
}
