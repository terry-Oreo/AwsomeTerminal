//! File commands are shared by the window toolbar, the menu bar and this tab.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileCommand {
    Bookmarks,
    Upload,
    Download,
    More,
    NewFolder,
    Refresh,
    OpenTerminal,
    Disconnect,
    Reconnect,
    Find,
    Up,
    EditConnection,
    Quota,
    EditFolder,
    Limits,
}

impl MySftpApp {
    pub(crate) fn ssh_identity(&self) -> Option<crate::terminal::restore::Remote> {
        let profile = self.bridge.active_profile()?;
        (profile.protocol == ProtocolKind::Sftp)
            .then(|| crate::terminal::restore::Remote::from_profile(&profile))
    }

    pub(crate) fn connection_info(&self) -> Option<(String, String, String)> {
        let host = self.connected_label.clone()?;
        let protocol = match self.bridge.active_profile() {
            Some(p) => p.protocol.scheme().to_ascii_uppercase(),
            None if host.starts_with("rclone://") => "rclone".into(),
            None => tf!("挂载卷", "Volume"),
        };
        Some((host, protocol, self.browser.current_dir.to_string()))
    }

    pub(crate) fn can_command(&self, command: FileCommand) -> bool {
        use FileCommand::*;
        if self.modal.is_some() || self.connecting {
            return false;
        }
        if command == Bookmarks {
            return true;
        }
        if self.bookmarks_open || self.connected_label.is_none() {
            return false;
        }
        let caps = self.bridge.current_capabilities();
        match command {
            Upload | NewFolder => caps.contains(Capabilities::WRITE) && self.loading.is_none(),
            Download => {
                caps.contains(Capabilities::READ)
                    && self.loading.is_none()
                    && !self.browser.selected.is_empty()
            }
            OpenTerminal => caps.contains(Capabilities::REMOTE_EXEC),
            Up => !self.browser.current_dir.is_root(),
            EditFolder => self.default_folder_editor().is_some(),
            Quota => caps.contains(Capabilities::QUOTA),
            _ => true,
        }
    }

    pub(crate) fn command(&mut self, command: FileCommand, w: &mut Window, cx: &mut Context<Self>) {
        use FileCommand::*;
        if !self.can_command(command) {
            return;
        }
        self.context_menu = None;
        let open = self.more_selection.take().is_some();
        w.focus(&self.focus_handle, cx);
        cx.notify();
        match command {
            Bookmarks => {
                self.toggle_bookmarks(cx);
                w.focus(&self.focus_handle(cx), cx);
            }
            More if !open => {
                self.more_selection = self
                    .more_actions()
                    .iter()
                    .position(|(cmd, _)| self.can_command(*cmd));
            }
            More => {}
            Find => self
                .filter_input
                .update(cx, |input, cx| input.focus_and_select(None, w, cx)),
            Upload => self.pick_and_upload_local_file(cx),
            Download => self.download_entries(self.browser.selected_entries(), None, cx),
            Refresh => self.refresh_current(cx),
            Up => self.go_up_dir(cx),
            NewFolder => {
                let input = cx.new(|cx| TextInput::new("新文件夹名称", cx));
                w.focus(&input.focus_handle(cx), cx);
                self.modal = Some(ModalState::NewFolder { input });
            }
            OpenTerminal => {
                let dir = self.browser.current_dir.clone();
                match self.bridge.terminal_args(&dir) {
                    Ok(args) => {
                        if let Some(profile) = self.bridge.active_profile() {
                            cx.emit(OpenSshTerminal(args, profile, dir));
                        }
                    }
                    Err(e) => self.set_status(
                        tf!("打开终端失败: {e}", "Could not open terminal: {e}"),
                        true,
                        cx,
                    ),
                }
            }
            EditFolder => {
                if let Some(editor) = self.default_folder_editor() {
                    self.open_folder_in_editor(self.browser.current_dir.clone(), editor, cx);
                }
            }
            Quota => self.show_quota(cx),
            Limits => limits::Limits::open(self, cx),
            EditConnection => {
                self.quick_connect_input.update(cx, |input, cx| {
                    input.focus_and_select(Some(&self.address), w, cx);
                });
            }
            Reconnect => self.connect_from_uri("", w, cx),
            Disconnect => {
                self.reset_navigation(cx);
                self.bridge = self.bridge.new_connection("", None);
                self.connected_label = None;
                self.address.clear();
                self.quick_connect_input
                    .update(cx, |input, cx| input.connected(None, cx));
                self.browser.set_directory(RemotePath::root(), Vec::new());
                w.focus(&self.quick_connect_input.focus_handle(cx), cx);
                self.set_status(tr("已断开连接"), false, cx);
            }
        }
    }

    fn more_actions(&self) -> Vec<(FileCommand, String)> {
        use FileCommand::*;
        let mut rows = vec![
            (NewFolder, tf!("新建文件夹…", "New Folder…")),
            (Upload, tf!("上传…", "Upload…")),
            (Download, tf!("下载所选项", "Download Selection")),
            (Find, tf!("筛选文件", "Filter Files")),
        ];
        if self.can_command(OpenTerminal) {
            rows.push((OpenTerminal, tf!("在终端中打开", "Open in Terminal")));
        }
        if let Some(editor) = self.default_folder_editor() {
            rows.push((
                EditFolder,
                tf!(
                    "在 {} 中按需编辑文件夹",
                    "Edit Folder in {}",
                    tr(&editor.name)
                ),
            ));
        }
        if self.can_command(Quota) {
            rows.push((Quota, tf!("远端配额…", "Remote Quota…")));
        }
        rows.extend([
            (Limits, tf!("传输设置…", "Transfer Settings…")),
            (EditConnection, tf!("更换连接…", "Change Connection…")),
            (Reconnect, tr("重新连接").into()),
            (Disconnect, tf!("断开连接", "Disconnect")),
        ]);
        rows
    }

    pub(super) fn more_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(selected) = self.more_selection else {
            return false;
        };
        let rows = self.more_actions();
        match key {
            "escape" => self.more_selection = None,
            "enter" | "space" => {
                if let Some((action, _)) = rows.get(selected) {
                    self.command(*action, w, cx);
                }
            }
            "up" | "down" => {
                let count = rows.len();
                let step = if key == "up" { count - 1 } else { 1 };
                self.more_selection = (1..=count)
                    .map(|i| (selected + i * step) % count)
                    .find(|&i| self.can_command(rows[i].0));
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn more_menu(
        &self,
        selected: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let panel =
            div()
                .id("file-more-menu")
                .role(gpui::Role::Menu)
                .aria_label(tf!("更多文件操作", "More File Actions"))
                .absolute()
                .right(px(12.))
                .top(px(4.))
                .w(px(260.))
                .max_h(gpui::relative(0.94))
                .overflow_y_scroll()
                .p(px(5.))
                .rounded(px(10.))
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(self.more_actions().into_iter().enumerate().map(
                    |(i, (action, text))| {
                        let enabled = self.can_command(action);
                        div()
                            .when(
                                matches!(action, FileCommand::Limits | FileCommand::EditConnection),
                                |d| d.child(menu_divider()),
                            )
                            .child(
                                div()
                                    .id(("file-more-action", i))
                                    .role(gpui::Role::MenuItem)
                                    .aria_label(text.clone())
                                    .h(px(28.))
                                    .px(px(9.))
                                    .rounded(px(5.))
                                    .text_size(px(13.))
                                    .flex()
                                    .items_center()
                                    .when(!enabled, |d| d.opacity(0.5))
                                    .when(enabled, |d| {
                                        d.cursor_pointer()
                                            .when(selected == i, |d| {
                                                d.bg(theme::bg_selected()).aria_active_descendant()
                                            })
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                s.command(action, w, cx)
                                            }))
                                    })
                                    .child(div().truncate().child(text)),
                            )
                    },
                ));
        div()
            .id("file-more-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.more_selection = None;
                    cx.notify();
                }),
            )
            .child(panel)
    }
}
