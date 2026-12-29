use super::*;

#[derive(Clone, Copy)]
pub(in crate::terminal) enum OptionCommand {
    Page(Page),
    Status(StatusCommand),
    Mcp(McpCommand),
    Interface(theme::UiAppearance),
    Language,
    ProfileRules,
    ImageSettings,
    Colors(ColorGroup),
    Contrast,
    NewMapping,
    ChangedKeys,
    Mappings,
    Find,
    Search,
    Close,
    Profile(bool),
    Scheme(bool),
    ConfirmDelete,
    Default(bool),
    Font(bool),
}

impl Workspace {
    pub(super) fn set_interface(&mut self, choice: theme::UiAppearance, cx: &mut Context<Self>) {
        if self.prefs.ui_appearance != choice {
            self.commit_settings_field(cx);
            self.prefs.ui_appearance = choice;
            self.prefs.install_ui_appearance(cx);
            self.save(cx, None);
            cx.refresh_windows();
            cx.notify();
        }
    }

    pub(super) fn set_language(
        &mut self,
        lang: crate::i18n::Language,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.language != lang {
            self.commit_settings_field(cx);
            self.prefs.language = lang;
            lang.activate();
            self.save(cx, None);
            if w.window_handle() != self.main_window {
                w.set_window_title(tr("OreoTerm 设置"));
            }
            super::super::menu::update_menu(&self.prefs, cx);
            cx.refresh_windows();
            cx.notify();
        }
    }

    pub(in crate::terminal) fn option_command(
        &mut self,
        command: OptionCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_settings = w.window_handle() != self.main_window;
        let page = match command {
            OptionCommand::Page(page) => Some(page),
            OptionCommand::Mappings | OptionCommand::ChangedKeys | OptionCommand::NewMapping => {
                Some(Page::Shortcuts)
            }
            OptionCommand::Mcp(_) => Some(Page::Mcp),
            OptionCommand::Colors(_) => Some(Page::Colors),
            OptionCommand::ProfileRules
            | OptionCommand::ImageSettings
            | OptionCommand::ConfirmDelete => Some(Page::Appearance),
            OptionCommand::Font(_) => Some(Page::Text),
            _ => None,
        };
        if let Some(page) = page {
            if in_settings {
                self.select_settings_page(page, cx);
            } else {
                self.open_settings_page(page, cx);
            }
        }
        match command {
            OptionCommand::Page(_) | OptionCommand::Mappings => {
                if let Some(st) = &mut self.settings
                    && st.page == Page::Shortcuts
                {
                    st.keys.mapping_page = matches!(command, OptionCommand::Mappings);
                    st.keys.cancel();
                }
            }
            OptionCommand::Status(cmd) => self.status_command(cmd, cx),
            OptionCommand::Mcp(cmd) => self.mcp_command(cmd, cx),
            OptionCommand::Interface(choice) => self.set_interface(choice, cx),
            OptionCommand::Language => {
                use crate::i18n::Language::*;
                self.set_language(
                    if self.prefs.language == Chinese {
                        English
                    } else {
                        Chinese
                    },
                    w,
                    cx,
                );
            }
            OptionCommand::ProfileRules | OptionCommand::ImageSettings => {
                if let Some(st) = &mut self.settings {
                    st.details = Some(if matches!(command, OptionCommand::ProfileRules) {
                        Details::Profile
                    } else {
                        Details::Image
                    });
                    st.scroll.scroll_to_bottom();
                }
            }
            OptionCommand::Colors(group) => self.select_color_group(group, cx),
            OptionCommand::Contrast => self.toggle_contrast(cx),
            OptionCommand::NewMapping | OptionCommand::ChangedKeys => {
                if let Some(st) = &mut self.settings {
                    st.keys.cancel();
                    st.keys.mapping_page = matches!(command, OptionCommand::NewMapping);
                    if st.keys.mapping_page {
                        self.edit_mapping(None, w, cx);
                    } else {
                        st.keys.changed_only = !st.keys.changed_only;
                    }
                }
            }
            OptionCommand::Close => self.action(Action::Settings, w, cx),
            OptionCommand::Find | OptionCommand::Search => {
                let Some(st) = self.settings.as_mut() else {
                    return;
                };
                if let Some(finder) = &st.finder {
                    finder
                        .input
                        .update(cx, |input, cx| input.focus_and_select(None, w, cx));
                } else if matches!(command, OptionCommand::Find)
                    && st.page == Page::Shortcuts
                    && !st.keys.mapping_page
                {
                    st.keys.searching = true;
                } else {
                    self.open_finder(w, cx);
                }
            }
            OptionCommand::Profile(next) | OptionCommand::Scheme(next) => {
                let step = |i: usize, n: usize| if next { (i + 1) % n } else { (i + n - 1) % n };
                let action = if matches!(command, OptionCommand::Profile(_)) {
                    Action::Profile(step(self.prefs.selected, self.prefs.profiles.len()))
                } else {
                    Action::Scheme(step(self.prefs.scheme, theme::SCHEMES.len()))
                };
                self.action(action, w, cx);
            }
            OptionCommand::ConfirmDelete => {
                if self.prefs.profiles.len() > 1 {
                    self.confirm_profile_delete(self.prefs.selected, cx);
                }
            }
            OptionCommand::Default(remote) => {
                self.commit_settings_field(cx);
                self.prefs.set_default_profile(remote, self.prefs.selected);
                self.save(cx, None);
            }
            OptionCommand::Font(alt) => self.action(Action::Font(alt), w, cx),
        }
        cx.notify();
    }
}
