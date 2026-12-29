//! File commands are shared by the window toolbar, the menu bar and this tab.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileCommand {
    Connect,
    EditConnection,
    Reconnect,
    Disconnect,
    RetryConnection,
    EditFailed,
    CancelRecovery,
    MountVolume,
    Vault,
    ForgetRecent,
    ClearRecents,
    Up,
    Root,
    Refresh,
    OpenTerminal,
    Open,
    OpenParent,
    SearchTree,
    ClearFilter,
    SortName,
    SortSize,
    SortPermissions,
    SortModified,
    SelectAll,
    Deselect,
    More,
    ContextMenu,
    NewFolder,
    NewFile,
    Rename,
    Delete,
    Chmod,
    EditFolder,
    EditSelection,
    QuickLook,
    Preview,
    CopyPath,
    Checksum,
    Compress,
    Extract,
    ServerCopy,
    CopyAcross,
    PasteAcross,
    Object,
    Share,
    Quota,
    Upload,
    Download,
    DownloadTo,
    DownloadFolder,
    Synchronize,
    Limits,
    NewBookmark,
    NewSftp,
    NewFtp,
    NewS3,
    BookmarkFind,
    BookmarkClear,
    BookmarkAll,
    BookmarkSftp,
    BookmarkFtp,
    BookmarkS3,
    BookmarkSsh,
    BookmarkConnect,
    BookmarkEdit,
    BookmarkDelete,
    BookmarkAlias,
    BookmarkImport,
    BookmarkExport,
    GroupNew,
    GroupRename,
    GroupRemove,
    GroupPrev,
    GroupNext,
    MountOpen,
    MountFlush,
    MountRemove,
    StopWatch,
    Find,
    Bookmarks,
}

// Selection is indexed by the immutable directory snapshot, not by path.
// A bucket can contain both an object and a prefix with the same path.
fn single(browser: &BrowserState) -> Option<&FileEntry> {
    if browser.selected.len() != 1 {
        return None;
    }
    browser.entries.get(*browser.selected.iter().next()?)
}

fn archive(entry: &FileEntry) -> bool {
    let name = entry.name.to_ascii_lowercase();
    !entry.is_dir_or_link_to_dir()
        && [".tar.gz", ".tgz", ".zip", ".tar"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

impl FileCommand {
    fn selection_enabled(self, browser: &BrowserState, caps: Capabilities, s3: bool) -> bool {
        use FileCommand::*;
        let one = single(browser);
        let read = caps.contains(Capabilities::READ);
        let write = caps.contains(Capabilities::WRITE);
        let selected = !browser.selected.is_empty();
        match self {
            Download | DownloadTo | CopyAcross => read && selected,
            Rename | Delete => write && selected,
            Chmod => caps.contains(Capabilities::POSIX_PERMS) && selected,
            OpenParent => browser.recursive() && one.is_some_and(|e| e.path.parent().is_some()),
            Open | EditSelection => read && one.is_some(),
            CopyPath => one.is_some(),
            QuickLook => read && one.is_some_and(FileEntry::is_file),
            Preview => read && one.is_some_and(|e| !e.is_dir_or_link_to_dir()),
            Checksum => {
                caps.contains(Capabilities::CHECKSUM)
                    && one.is_some_and(|e| !e.is_dir_or_link_to_dir())
            }
            Compress => caps.contains(Capabilities::ARCHIVE) && one.is_some(),
            Extract => caps.contains(Capabilities::ARCHIVE) && one.is_some_and(archive),
            ServerCopy => caps.contains(Capabilities::SERVER_COPY) && one.is_some(),
            Object | Share => s3 && read && one.is_some_and(FileEntry::is_file),
            Synchronize => {
                read && write && (!selected || one.is_some_and(|e| e.kind == FileKind::Directory))
            }
            _ => false,
        }
    }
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

    pub(crate) fn allows_shortcut(&self, command: FileCommand, w: &Window, cx: &App) -> bool {
        use FileCommand::*;
        if self.context_menu.is_some()
            || (self.more_selection.is_some() && command != More)
            || !self.focus_handle.contains_focused(w, cx)
            || !self.can_command(command)
        {
            return false;
        }
        let focused = |input: &Entity<TextInput>| input.focus_handle(cx).is_focused(w);
        if [
            &self.quick_connect_input,
            &self.path_input,
            &self.filter_input,
            &self.bookmark_filter,
        ]
        .into_iter()
        .any(|input| focused(input) && input.read(cx).composing())
        {
            return false;
        }
        if matches!(command, Connect | ForgetRecent | ClearRecents) {
            return focused(&self.quick_connect_input);
        }
        if self.bookmarks_open || self.focus_handle.is_focused(w) {
            return true;
        }
        // Keep commands on selected entries out of address, path and filter fields.
        matches!(
            command,
            NewBookmark
                | NewSftp
                | NewFtp
                | NewS3
                | BookmarkFind
                | BookmarkAll
                | BookmarkSftp
                | BookmarkFtp
                | BookmarkS3
                | BookmarkSsh
                | BookmarkImport
                | MountVolume
                | Vault
                | EditConnection
                | RetryConnection
                | EditFailed
                | CancelRecovery
                | SearchTree
                | ClearFilter
                | Find
                | More
                | Bookmarks
                | Limits
                | DownloadFolder
        )
    }

    pub(crate) fn can_command(&self, command: FileCommand) -> bool {
        use FileCommand::*;
        if self.modal.is_some() || self.connecting {
            return false;
        }
        if command == Bookmarks {
            return true;
        }
        if self.pending_delete.is_some() || self.groups.editing() {
            return false;
        }
        let bookmarks = self.bookmarks_open;
        let groups = bookmarks && self.bookmark_category != BookmarkCategory::SshConfig;
        match command {
            NewBookmark | NewSftp | NewFtp | NewS3 | BookmarkFind | BookmarkImport
            | BookmarkAll | BookmarkSftp | BookmarkFtp | BookmarkS3 | BookmarkSsh => true,
            BookmarkClear => bookmarks,
            BookmarkConnect => bookmarks && self.selected_bookmark.is_some(),
            BookmarkEdit | BookmarkDelete => {
                bookmarks && matches!(self.selected_bookmark, Some(BookmarkTarget::Saved(_)))
            }
            BookmarkAlias => {
                bookmarks && matches!(self.selected_bookmark, Some(BookmarkTarget::Alias(_)))
            }
            BookmarkExport | GroupNew => groups,
            GroupPrev | GroupNext => groups && self.show_group_filters(),
            GroupRename | GroupRemove => groups && self.groups.filter.id().is_some(),
            MountOpen => {
                bookmarks && !self.mounts.is_empty() && self.default_folder_editor().is_some()
            }
            MountFlush | MountRemove => bookmarks && !self.mounts.is_empty(),
            StopWatch => bookmarks && !self.editor_watches.is_empty(),
            _ if bookmarks => false,
            Connect => true,
            RetryConnection | EditFailed => self.retry.is_some(),
            CancelRecovery => self.retry_after_connect.is_some(),
            MountVolume | Vault => self.connected_label.is_none(),
            ForgetRecent => {
                self.connected_label.is_none() && self.suggestions.selected_history().is_some()
            }
            ClearRecents => self.connected_label.is_none() && self.suggestions.visible(),
            _ if self.connected_label.is_none() => false,
            More | Find | EditConnection | Reconnect | Disconnect | Refresh | Limits
            | DownloadFolder => true,
            _ if self.loading.is_some() => false,
            Root | Up => !self.browser.current_dir.is_root(),
            SearchTree => !self.browser.filter.trim().is_empty(),
            ClearFilter => !self.browser.filter.is_empty() || self.browser.recursive(),
            SelectAll | Deselect | ContextMenu | SortName | SortSize | SortPermissions
            | SortModified => true,
            EditFolder => self.default_folder_editor().is_some(),
            OpenTerminal => self
                .bridge
                .current_capabilities()
                .contains(Capabilities::REMOTE_EXEC),
            Quota => self
                .bridge
                .current_capabilities()
                .contains(Capabilities::QUOTA),
            Upload | NewFolder | NewFile | PasteAcross => self
                .bridge
                .current_capabilities()
                .contains(Capabilities::WRITE),
            _ => command.selection_enabled(
                &self.browser,
                self.bridge.current_capabilities(),
                matches!(command, Object | Share)
                    && self.bridge.active_profile().is_some_and(|p| p.is_s3()),
            ),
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
            Connect => {
                let value = self.quick_connect_input.read(cx).value().to_owned();
                self.submit_address(&value, w, cx);
            }
            RetryConnection => self.retry_failed(w, cx),
            EditFailed => self.edit_failed(w, cx),
            CancelRecovery => self.retry_after_connect = None,
            MountVolume => self.pick_volume(false, cx),
            Vault => self.cryptomator(w, cx),
            ForgetRecent => {
                if let Some(id) = self.suggestions.selected_history() {
                    self.forget_recent(Some(id), cx);
                }
                w.focus(&self.quick_connect_input.focus_handle(cx), cx);
            }
            ClearRecents => {
                w.focus(&self.quick_connect_input.focus_handle(cx), cx);
                self.clear_history(w, cx);
            }
            NewBookmark | NewSftp | NewFtp | NewS3 | BookmarkFind | BookmarkImport
            | BookmarkAll | BookmarkSftp | BookmarkFtp | BookmarkS3 | BookmarkSsh => {
                if !self.bookmarks_open {
                    self.toggle_bookmarks(cx);
                }
                match command {
                    BookmarkFind => self
                        .bookmark_filter
                        .update(cx, |i, cx| i.focus_and_select(None, w, cx)),
                    BookmarkImport => self.import_batch(cx),
                    NewBookmark | NewSftp | NewFtp | NewS3 => {
                        let protocol = match command {
                            NewSftp => ProtocolKind::Sftp,
                            NewFtp => ProtocolKind::Ftps,
                            NewS3 => ProtocolKind::S3,
                            _ => self.default_bookmark_protocol(),
                        };
                        self.open_bookmark_modal(w, protocol, None, None, cx);
                    }
                    _ => {
                        let category = match command {
                            BookmarkFtp => BookmarkCategory::Ftp,
                            BookmarkSftp => BookmarkCategory::Sftp,
                            BookmarkS3 => BookmarkCategory::S3,
                            BookmarkSsh => BookmarkCategory::SshConfig,
                            _ => BookmarkCategory::All,
                        };
                        self.set_bookmark_category(category, cx);
                        w.focus(&self.bookmark_filter.focus_handle(cx), cx);
                    }
                }
            }
            BookmarkClear => self.clear_bookmark_search(w, cx),
            BookmarkExport => self.export_batch(w, cx),
            BookmarkConnect => self.connect_selected(cx),
            BookmarkAlias => {
                if let Some(BookmarkTarget::Alias(i)) = self.selected_bookmark
                    && let Some(host) = self.ssh_hosts.get(i).cloned()
                {
                    self.open_bookmark_modal(w, ProtocolKind::Sftp, None, Some(&host), cx);
                }
            }
            BookmarkEdit | BookmarkDelete => {
                if let Some(BookmarkTarget::Saved(id)) = self.selected_bookmark
                    && let Some(profile) = self
                        .bookmarks
                        .sftp
                        .iter()
                        .chain(&self.bookmarks.ftp)
                        .chain(&self.bookmarks.s3)
                        .find(|p| p.id == id)
                        .cloned()
                {
                    if command == BookmarkEdit {
                        self.open_bookmark_modal(w, profile.protocol, Some(&profile), None, cx);
                    } else {
                        self.selected_bookmark = None;
                        self.pending_delete = Some(id);
                    }
                }
            }
            GroupNew => self.edit_group(None, w, cx),
            GroupRename => self.edit_group(self.groups.filter.id(), w, cx),
            GroupRemove => self.request_group_removal(cx),
            GroupPrev | GroupNext => self.change_group(command == GroupNext, cx),
            MountOpen | MountFlush | MountRemove | StopWatch => self.choose_mount(command, w, cx),
            Root => self.navigate_to(RemotePath::root(), cx),
            ClearFilter => self.clear_filter(cx),
            SearchTree => self.search_tree(&self.filter_input.read(cx).value().to_owned(), cx),
            SortName | SortSize | SortPermissions | SortModified => {
                self.browser.toggle_sort(match command {
                    SortSize => SortColumn::Size,
                    SortModified => SortColumn::Modified,
                    SortPermissions => SortColumn::Permissions,
                    _ => SortColumn::Name,
                });
                self.reveal_cursor();
            }
            SelectAll => self.browser.select_all(),
            Deselect => self.browser.clear_selection(),
            ContextMenu => {
                let size = w.viewport_size();
                self.context_menu = Some(ContextMenuState {
                    position: gpui::point(size.width / 2., size.height / 2.),
                    target: self
                        .browser
                        .selected
                        .iter()
                        .next()
                        .and_then(|i| self.browser.entries.get(*i))
                        .cloned()
                        .map_or(ContextTarget::CurrentDir, ContextTarget::Entry),
                });
            }
            DownloadTo => self.choose_download(self.browser.selected_entries(), cx),
            DownloadFolder => self.choose_download(Vec::new(), cx),
            CopyAcross => self.copy_selection(cx),
            PasteAcross => self.paste_selection(w, cx),
            Delete => self.confirm_delete(self.browser.selected_entries(), w, cx),
            Synchronize => {
                let dir = single(&self.browser).map_or(&self.browser.current_dir, |e| &e.path);
                self.sync_folder(dir.clone(), w, cx)
            }
            QuickLook => self.quick_look(cx),
            Rename if self.browser.selected.len() > 1 => {
                let input = cx.new(|cx| TextInput::new("/path", cx));
                w.focus(&input.focus_handle(cx), cx);
                self.modal = Some(ModalState::MoveSelection {
                    entries: self.browser.selected_entries(),
                    input,
                });
            }
            Chmod => {
                let value = single(&self.browser).map_or("", |e| {
                    if e.is_dir_or_link_to_dir() {
                        "755"
                    } else {
                        "644"
                    }
                });
                let input = cx.new(|cx| TextInput::new("755", cx).with_value(value));
                w.focus(&input.focus_handle(cx), cx);
                self.modal = Some(ModalState::Chmod {
                    paths: self
                        .browser
                        .selected_entries()
                        .into_iter()
                        .map(|e| e.path)
                        .collect(),
                    input,
                    recursive: false,
                    dirs_only: false,
                    files_only: false,
                });
            }
            Open | OpenParent | EditSelection | Preview | CopyPath | Rename | ServerCopy
            | Checksum | Compress | Extract | Object | Share => {
                let Some(entry) = single(&self.browser).cloned() else {
                    return;
                };
                match command {
                    Open => self.open_entry(&entry, cx),
                    OpenParent => {
                        if let Some(parent) = entry.path.parent() {
                            self.navigate_to(parent, cx)
                        }
                    }
                    EditSelection => self.choose_editor(entry, w, cx),
                    Preview => self.preview_file(entry, cx),
                    CopyPath => {
                        cx.write_to_clipboard(ClipboardItem::new_string(entry.path.to_string()));
                        self.set_status(tr("已复制路径到剪贴板"), false, cx);
                    }
                    Rename => {
                        let input = cx
                            .new(|cx| TextInput::new("新路径", cx).with_value(entry.path.as_str()));
                        w.focus(&input.focus_handle(cx), cx);
                        self.modal = Some(ModalState::Rename {
                            from: entry.path,
                            input,
                        });
                    }
                    ServerCopy => {
                        let recursive = entry.is_dir_or_link_to_dir();
                        let suffix = if recursive { "_copy" } else { ".copy" };
                        let input = cx.new(|cx| {
                            TextInput::new("目标路径", cx)
                                .with_value(format!("{}{suffix}", entry.path))
                        });
                        w.focus(&input.focus_handle(cx), cx);
                        self.modal = Some(ModalState::ServerCopy {
                            src: entry.path,
                            recursive,
                            input,
                        });
                    }
                    Checksum => self.compute_checksum(entry, cx),
                    Compress => self.compress_entry(entry, cx),
                    Extract => self.uncompress_entry(entry, cx),
                    Object => object::Object::open(self, entry.path, cx),
                    Share => self.share_link(entry.path, w, cx),
                    _ => unreachable!(),
                }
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
            NewFolder | NewFile => {
                let folder = command == NewFolder;
                let input = cx.new(|cx| {
                    TextInput::new(
                        if folder {
                            "新文件夹名称"
                        } else {
                            "新文件名称"
                        },
                        cx,
                    )
                });
                w.focus(&input.focus_handle(cx), cx);
                self.modal = Some(if folder {
                    ModalState::NewFolder { input }
                } else {
                    ModalState::NewFile { input }
                });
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

impl MySftpApp {
    // An editor, mount or watch is a dynamic target. Prompt for the actual
    // target instead of binding a volatile row number or implicitly taking one.
    fn choose_target<T: 'static>(
        &mut self,
        title: &str,
        choices: Vec<(String, T)>,
        w: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if choices.is_empty() {
            return;
        }
        let mut buttons = vec![gpui::PromptButton::cancel(tr("取消"))];
        buttons.extend(
            choices
                .iter()
                .map(|(label, _)| gpui::PromptButton::new(label.clone())),
        );
        let answer = w.prompt(gpui::PromptLevel::Info, title, None, &buttons, cx);
        let bridge = Arc::downgrade(&self.bridge);
        let navigation = self.navigation;
        cx.spawn(async move |this, cx| {
            if let Ok(index) = answer.await
                && let Some(index) = index.checked_sub(1)
                && let Some((_, choice)) = choices.into_iter().nth(index)
            {
                let _ = this.update(cx, |s, cx| {
                    if !s.connecting
                        && s.modal.is_none()
                        && navigation == s.navigation
                        && bridge.ptr_eq(&Arc::downgrade(&s.bridge))
                    {
                        run(s, choice, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn choose_editor(&mut self, entry: FileEntry, w: &mut Window, cx: &mut Context<Self>) {
        let folder = entry.is_dir_or_link_to_dir();
        let choices = self
            .bridge
            .editors
            .iter()
            .filter(|e| !folder || e.supports_folders)
            .take(5)
            .map(|e| (tr(&e.name).to_owned(), e.clone()))
            .collect();
        self.choose_target(
            &tf!("选择编辑器", "Choose Editor"),
            choices,
            w,
            cx,
            move |s, editor, cx| {
                if folder {
                    s.open_folder_in_editor(entry.path, editor, cx)
                } else {
                    s.open_file_in_editor(entry.path, editor, cx)
                }
            },
        );
    }

    fn choose_mount(&mut self, cmd: FileCommand, w: &mut Window, cx: &mut Context<Self>) {
        use FileCommand::*;
        let title = match cmd {
            StopWatch => tf!("停止文件监听", "Stop Watching File"),
            MountOpen => tf!("打开挂载目录", "Open Mounted Folder"),
            MountFlush => tf!("回传挂载目录", "Flush Mounted Folder"),
            MountRemove => tf!("卸载目录", "Unmount Folder"),
            _ => return,
        };
        let choices = if cmd == StopWatch {
            self.editor_watches
                .iter()
                .map(|watch| (watch.remote_path.to_string(), watch.id))
                .collect()
        } else {
            self.mounts
                .iter()
                .map(|m| (format!("{} · NFS:{}", m.label, m.port), m.id))
                .collect()
        };
        self.choose_target(&title, choices, w, cx, move |s, id, cx| {
            if !s.bookmarks_open {
                return;
            }
            if cmd == StopWatch {
                if s.editor_watches.iter().any(|watch| watch.id == id) {
                    s.bridge.stop_editor_watch(id);
                    s.editor_watches = s.bridge.editor_watches_snapshot();
                    cx.notify();
                }
                return;
            }
            if !s.mounts.iter().any(|m| m.id == id) {
                return;
            }
            match cmd {
                MountOpen => {
                    if let Some(editor) = s.default_folder_editor()
                        && let Err(e) = s.bridge.open_mount_in_editor(id, &editor)
                    {
                        s.set_status(tf!("打开失败: {e}", "Could not open: {e}"), true, cx);
                    }
                }
                MountFlush => s.flush_mount(id, cx),
                MountRemove => s.unmount_folder(id, cx),
                _ => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser() -> BrowserState {
        let mut browser = BrowserState::new();
        let item = |name: &str, kind| FileEntry {
            path: RemotePath::root().join(name),
            name: name.to_owned(),
            kind,
            resolved_kind: None,
            metadata: Default::default(),
        };
        browser.set_directory(
            RemotePath::root(),
            vec![
                item("a", FileKind::Directory),
                item("b.ZIP", FileKind::File),
                item("c", FileKind::File),
            ],
        );
        browser
    }

    #[test]
    fn file_shortcuts_validate_selection_protocol_and_capabilities() {
        use FileCommand::*;
        let mut b = browser();
        let read = Capabilities::READ;
        let all = Capabilities::all();
        assert!(!Delete.selection_enabled(&b, all, false));
        assert!(Synchronize.selection_enabled(&b, all, false));
        b.select(0, false, false);
        assert!(Synchronize.selection_enabled(&b, all, false));
        assert!(!QuickLook.selection_enabled(&b, all, false));
        assert!(!Share.selection_enabled(&b, all, true));
        b.select(1, false, false);
        assert!(QuickLook.selection_enabled(&b, read, false));
        assert!(!Chmod.selection_enabled(&b, read, false));
        assert!(!Delete.selection_enabled(&b, read, false));
        assert!(!Extract.selection_enabled(&b, read, false));
        assert!(Extract.selection_enabled(&b, all, false));
        assert!(!Object.selection_enabled(&b, all, false));
        assert!(Object.selection_enabled(&b, read, true));
        b.select(2, false, false);
        assert!(!Extract.selection_enabled(&b, all, false));
        b.select(1, true, false);
        assert!(!ServerCopy.selection_enabled(&b, all, false));
        assert!(!Open.selection_enabled(&b, all, false));
        assert!(Rename.selection_enabled(&b, all, false));
        assert!(Delete.selection_enabled(&b, all, false));
        assert!(Download.selection_enabled(&b, read, false));
        b.set_filter("a".into());
        assert!(!Delete.selection_enabled(&b, all, false));
    }
}
