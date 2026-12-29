//! macOS validates menu items using the action handlers in the focused window.
//! Keep one action type per item so a disabled command cannot operate on a hidden tab.
use super::{settings::*, *};
use crate::app::FileCommand;
use crate::text_input::{Cut, Redo, Undo};
use gpui::{App, Menu, MenuItem};

gpui::actions!(
    oreoterm,
    [
        NewTab,
        ClosePane,
        CloseGroup,
        RenameTab,
        MoveTab,
        PreviousTab,
        NextTab,
        ShowTabs,
        Copy,
        Paste,
        SelectAll,
        Find,
        FileFind,
        GlobalFind,
        EditPaste,
        CopyMode,
        ClearScreen,
        ToggleWorkspace,
        ToggleSidebar,
        ResourceInfo,
        MessageInfo,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        Fullscreen,
        PreviousPane,
        NextPane,
        MaximizePane,
        OpenRemote,
        Integration,
        History,
        Directories,
        Bookmarks,
        Progress,
        EditLocation,
        OpenTerminal,
        ParentDirectory,
        NewFolder,
        Refresh,
        Upload,
        Download,
        Disconnect,
        Reconnect,
        More,
        Minimize,
        ZoomWindow,
        ShortcutHelp
    ]
);

pub fn install_menu(prefs: &Preferences, cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.defer(Workspace::request_quit));
    update_menu(prefs, cx);
}

pub(super) fn update_menu(prefs: &Preferences, cx: &mut App) {
    // Dynamic shortcuts are handled in Workspace::key. Registering their defaults
    // with GPUI too would keep intercepting keys released by the shortcut editor.
    let label = |id| {
        let command = shortcuts::COMMANDS
            .iter()
            .find(|c| c.id == id)
            .expect("known command");
        prefs.shortcuts.hint(id, tr(command.name))
    };
    cx.set_menus([
        Menu::new("OreoTerm").items([
            MenuItem::action(label("settings"), ShowSettings),
            MenuItem::action(label("debug_mode"), ToggleDebugMode),
            MenuItem::separator(),
            MenuItem::os_submenu(tf!("服务", "Services"), gpui::SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(label("quit"), Quit),
        ]),
        Menu::new(tf!("文件", "File")).items([
            MenuItem::action(label("tab"), NewTab),
            MenuItem::action(label("rename_tab"), RenameTab),
            MenuItem::action(label("move_tab"), MoveTab),
            MenuItem::separator(),
            MenuItem::action(label("edit_location"), EditLocation),
            MenuItem::action(label("up"), ParentDirectory),
            MenuItem::action(label("new_folder"), NewFolder),
            MenuItem::action(label("refresh"), Refresh),
            MenuItem::separator(),
            MenuItem::action(label("close"), ClosePane),
            MenuItem::action(label("close_group"), CloseGroup),
        ]),
        Menu::new(tf!("编辑", "Edit")).items([
            MenuItem::action(
                prefs
                    .shortcuts
                    .hint("undo", &tf!("撤销    ⌘Z", "Undo    ⌘Z")),
                Undo,
            ),
            MenuItem::action(
                prefs
                    .shortcuts
                    .hint("redo", &tf!("重做    ⇧⌘Z", "Redo    ⇧⌘Z")),
                Redo,
            ),
            MenuItem::separator(),
            MenuItem::action(
                prefs.shortcuts.hint("cut", &tf!("剪切    ⌘X", "Cut    ⌘X")),
                Cut,
            ),
            MenuItem::action(
                prefs
                    .shortcuts
                    .hint("copy", &tf!("复制    ⌘C", "Copy    ⌘C")),
                Copy,
            ),
            MenuItem::action(
                prefs
                    .shortcuts
                    .hint("paste", &tf!("粘贴    ⌘V", "Paste    ⌘V")),
                Paste,
            ),
            MenuItem::action(label("edit_paste"), EditPaste),
            MenuItem::action(
                prefs
                    .shortcuts
                    .hint("select_all", &tf!("全选    ⌘A", "Select All    ⌘A")),
                SelectAll,
            ),
            MenuItem::separator(),
            MenuItem::action(label("find"), Find),
            MenuItem::action(label("search"), GlobalFind),
            MenuItem::action(
                prefs
                    .shortcuts
                    .hint("find", &tf!("在目录中查找", "Find in Folder")),
                FileFind,
            ),
            MenuItem::separator(),
            MenuItem::action(label("copy_mode"), CopyMode),
            MenuItem::action(label("clear"), ClearScreen),
        ]),
        Menu::new(tf!("显示", "View")).items([
            MenuItem::action(
                prefs.shortcuts.hint(
                    "files",
                    &tf!("切换终端与文件传输", "Switch Terminal / Files"),
                ),
                ToggleWorkspace,
            ),
            MenuItem::action(label("sidebar"), ToggleSidebar),
            MenuItem::action(label("resource_info"), ResourceInfo),
            MenuItem::action(label("message_info"), MessageInfo),
            MenuItem::action(label("settings_status"), ShowStatusBar),
            MenuItem::separator(),
            MenuItem::action(label("zoom_in"), ZoomIn),
            MenuItem::action(label("zoom_out"), ZoomOut),
            MenuItem::action(label("reset_zoom"), ResetZoom),
            MenuItem::separator(),
            MenuItem::action(label("fullscreen"), Fullscreen),
        ]),
        Menu::new(tr("会话")).items([
            MenuItem::action(label("remote_files"), OpenRemote),
            MenuItem::action(label("open_terminal"), OpenTerminal),
            MenuItem::action(label("integrate"), Integration),
            MenuItem::separator(),
            MenuItem::action(label("workspaces"), NamedLayouts),
            MenuItem::action(label("broadcast"), Broadcast),
            MenuItem::action(label("tmux"), Tmux),
            MenuItem::separator(),
            MenuItem::action(label("history"), History),
            MenuItem::action(label("directories"), Directories),
        ]),
        Menu::new(tf!("传输", "Transfer")).items([
            MenuItem::action(label("bookmarks"), Bookmarks),
            MenuItem::action(label("progress"), Progress),
            MenuItem::separator(),
            MenuItem::action(label("upload"), Upload),
            MenuItem::action(label("download"), Download),
            MenuItem::action(label("more"), More),
            MenuItem::separator(),
            MenuItem::action(label("reconnect"), Reconnect),
            MenuItem::action(label("disconnect"), Disconnect),
        ]),
        Menu::new(tf!("窗口", "Window")).items([
            MenuItem::action(label("minimize"), Minimize),
            MenuItem::action(label("zoom_window"), ZoomWindow),
            MenuItem::separator(),
            MenuItem::action(label("prev_tab"), PreviousTab),
            MenuItem::action(label("next_tab"), NextTab),
            MenuItem::action(label("show_tabs"), ShowTabs),
            MenuItem::separator(),
            MenuItem::action(label("prev_pane"), PreviousPane),
            MenuItem::action(label("next_pane"), NextPane),
            MenuItem::action(label("maximize"), MaximizePane),
        ]),
        Menu::new(tf!("帮助", "Help"))
            .items([MenuItem::action(label("settings_shortcuts"), ShortcutHelp)]),
    ]);
}

impl Workspace {
    pub(super) fn menu_handlers(
        &self,
        mut root: gpui::Stateful<gpui::Div>,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (selected, count) = self.visible_tab_selection();
        let files = self.show_files;
        let file = self
            .files
            .get(self.file_index)
            .filter(|_| files)
            .map(|tab| tab.file.read(cx));
        let ready = self.operations.is_none()
            && self.tool.is_none()
            && self.rename.is_none()
            && !self.debug_search_focused(w, cx)
            && !file.is_some_and(MySftpApp::has_overlay);
        let terminal = ready && !files && self.current().is_some();
        let split = terminal && self.tabs[self.active].panes.len() > 1;
        let remote = terminal
            && self
                .current()
                .is_some_and(|p| !p.exited && p.active_remote().is_some());
        macro_rules! command {
            ($enabled:expr, $ty:ty, $action:expr) => {
                if $enabled {
                    root = root
                        .on_action(cx.listener(move |s, _: &$ty, w, cx| s.action($action, w, cx)));
                }
            };
        }
        macro_rules! file_commands {
            ($($ty:ident => $cmd:ident),* $(,)?) => {$(
                if ready && file.is_some_and(|f| f.can_command(FileCommand::$cmd)) {
                    root = root.on_action(cx.listener(|s,_:&$ty,w,cx|s.file_command(FileCommand::$cmd,w,cx)));
                }
            )*};
        }
        file_commands!(Upload=>Upload, Download=>Download, NewFolder=>NewFolder, Refresh=>Refresh,
            ParentDirectory=>Up, OpenTerminal=>OpenTerminal, Reconnect=>Reconnect,
            Disconnect=>Disconnect, More=>More, FileFind=>Find);
        command!(ready, NewTab, Action::Tab);
        command!(ready, ClosePane, Action::Close);
        command!(ready && count > 1, PreviousTab, Action::CycleTab(false));
        command!(ready && count > 1, NextTab, Action::CycleTab(true));
        command!(split, PreviousPane, Action::CyclePane(false));
        command!(split, NextPane, Action::CyclePane(true));
        command!(split, MaximizePane, Action::Maximize);
        command!(terminal, ZoomIn, Action::Zoom(1));
        command!(terminal, ZoomOut, Action::Zoom(-1));
        command!(terminal, ResetZoom, Action::ResetZoom);
        command!(terminal, ClearScreen, Action::ClearScreen);
        command!(terminal, EditPaste, Action::EditPaste);
        command!(terminal, CopyMode, Action::CopyMode);
        command!(terminal, Find, Action::Find);
        command!(terminal, GlobalFind, Action::Tool(tools::Tool::Global));
        command!(terminal, Integration, Action::Tool(tools::Tool::Integrate));
        command!(terminal, History, Action::Tool(tools::Tool::History));
        command!(terminal, Directories, Action::Tool(tools::Tool::Dirs));
        command!(terminal, Broadcast, Action::Broadcast);
        command!(terminal, Tmux, Action::Tmux);
        command!(remote, OpenRemote, Action::RemoteFiles);
        command!(ready, NamedLayouts, Action::NamedLayouts);
        command!(ready, ToggleWorkspace, Action::Files);
        command!(ready, ToggleSidebar, Action::Sidebar);
        command!(ready, Bookmarks, Action::Bookmarks);
        command!(ready, Progress, Action::Progress);
        command!(ready && files, EditLocation, Action::EditLocation);
        // Deliver clipboard commands to the current editor, including file and
        // connection fields. Defer until the current entity borrow has ended.
        macro_rules! edit {
            ($ty:ty,$key:literal) => {
                root = root.on_action(cx.listener(|_, _: &$ty, w, cx| {
                    shortcuts::edit_key($key, w, cx);
                }));
            };
        }
        edit!(Copy, "cmd-c");
        edit!(Paste, "cmd-v");
        edit!(SelectAll, "cmd-a");
        root.when(ready && count > 0, |d| {
            d.on_action(cx.listener(move |s, _: &RenameTab, w, cx| s.begin_rename(selected, w, cx)))
                .on_action(cx.listener(move |s, _: &MoveTab, w, cx| s.move_tab(selected, w, cx)))
        })
        .when(ready && count > 0, |d| {
            d.on_action(cx.listener(|s, _: &ShowTabs, w, cx| {
                s.open_tab_picker(w.viewport_size().width / 2., w, cx)
            }))
        })
        .when(split, |d| {
            d.on_action(cx.listener(move |s, _: &CloseGroup, w, cx| s.close_tab(selected, w, cx)))
        })
        .when(
            terminal
                && self.prefs.status.probe().is_some()
                && self.current().is_some_and(|p| !p.exited),
            |d| {
                d.on_action(cx.listener(|s, _: &ResourceInfo, _, cx| s.toggle_resource_details(cx)))
            },
        )
        .when(ready && !files && self.status_message().is_some(), |d| {
            d.on_action(cx.listener(|s, _: &MessageInfo, w, cx| s.show_status_message(w, cx)))
        })
        .on_action(cx.listener(|s, _: &ShortcutHelp, _, cx| s.open_shortcut_settings(cx)))
        .on_action(cx.listener(|_, _: &Fullscreen, w, _| w.toggle_fullscreen()))
        .on_action(cx.listener(|_, _: &Minimize, w, _| w.minimize_window()))
        .on_action(cx.listener(|_, _: &ZoomWindow, w, _| w.zoom_window()))
    }
}
