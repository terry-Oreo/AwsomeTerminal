//! macOS validates menu items using the action handlers in the focused window.
//! Keep one action type per item so a disabled command cannot operate on a hidden tab.
use super::{settings::*, *};
use crate::app::FileCommand;
use crate::text_input::{Cut, Redo, Undo};
use gpui::{App, KeyBinding, Menu, MenuItem};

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
    cx.bind_keys([
        KeyBinding::new("cmd-,", ShowSettings, None),
        KeyBinding::new("cmd-alt-i", ToggleDebugMode, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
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
            MenuItem::action(tr("设置…"), ShowSettings),
            MenuItem::action(tr("调试模式"), ToggleDebugMode),
            MenuItem::separator(),
            MenuItem::os_submenu(tf!("服务", "Services"), gpui::SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(tr("退出 OreoTerm"), Quit),
        ]),
        Menu::new(tf!("文件", "File")).items([
            MenuItem::action(label("tab"), NewTab),
            MenuItem::action(tr("重命名标签"), RenameTab),
            MenuItem::action(tr("移到独立窗口"), MoveTab),
            MenuItem::separator(),
            MenuItem::action(label("edit_location"), EditLocation),
            MenuItem::action(tf!("上级目录", "Enclosing Folder"), ParentDirectory),
            MenuItem::action(tf!("新建文件夹…", "New Folder…"), NewFolder),
            MenuItem::action(tr("刷新"), Refresh),
            MenuItem::separator(),
            MenuItem::action(label("close"), ClosePane),
            MenuItem::action(tf!("关闭整个标签…", "Close Entire Tab…"), CloseGroup),
        ]),
        Menu::new(tf!("编辑", "Edit")).items([
            MenuItem::action(tf!("撤销    ⌘Z", "Undo    ⌘Z"), Undo),
            MenuItem::action(tf!("重做    ⇧⌘Z", "Redo    ⇧⌘Z"), Redo),
            MenuItem::separator(),
            MenuItem::action(tf!("剪切    ⌘X", "Cut    ⌘X"), Cut),
            MenuItem::action(tf!("复制    ⌘C", "Copy    ⌘C"), Copy),
            MenuItem::action(tf!("粘贴    ⌘V", "Paste    ⌘V"), Paste),
            MenuItem::action(label("edit_paste"), EditPaste),
            MenuItem::action(tf!("全选    ⌘A", "Select All    ⌘A"), SelectAll),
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
            MenuItem::action(tf!("资源详情", "Resource Details"), ResourceInfo),
            MenuItem::action(tf!("终端消息…", "Terminal Message…"), MessageInfo),
            MenuItem::action(tr("自定义状态栏…"), ShowStatusBar),
            MenuItem::separator(),
            MenuItem::action(label("zoom_in"), ZoomIn),
            MenuItem::action(label("zoom_out"), ZoomOut),
            MenuItem::action(label("reset_zoom"), ResetZoom),
            MenuItem::separator(),
            MenuItem::action(tf!("切换全屏", "Toggle Full Screen"), Fullscreen),
        ]),
        Menu::new(tr("会话")).items([
            MenuItem::action(label("remote_files"), OpenRemote),
            MenuItem::action(tf!("在终端中打开", "Open in Terminal"), OpenTerminal),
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
            MenuItem::action(tr("上传"), Upload),
            MenuItem::action(tr("下载"), Download),
            MenuItem::action(tf!("更多操作", "More Actions"), More),
            MenuItem::separator(),
            MenuItem::action(tf!("重新连接", "Reconnect"), Reconnect),
            MenuItem::action(tf!("断开连接", "Disconnect"), Disconnect),
        ]),
        Menu::new(tf!("窗口", "Window")).items([
            MenuItem::action(tf!("最小化", "Minimize"), Minimize),
            MenuItem::action(tf!("缩放", "Zoom"), ZoomWindow),
            MenuItem::separator(),
            MenuItem::action(label("prev_tab"), PreviousTab),
            MenuItem::action(label("next_tab"), NextTab),
            MenuItem::action(tf!("显示全部标签", "Show All Tabs"), ShowTabs),
            MenuItem::separator(),
            MenuItem::action(label("prev_pane"), PreviousPane),
            MenuItem::action(label("next_pane"), NextPane),
            MenuItem::action(label("maximize"), MaximizePane),
        ]),
        Menu::new(tf!("帮助", "Help")).items([MenuItem::action(
            tf!("键盘快捷键…", "Keyboard Shortcuts…"),
            ShortcutHelp,
        )]),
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
                    let focus = w.focused(cx);
                    w.defer(cx, move |w, cx| {
                        // Closing Find between menu selection and dispatch must
                        // not redirect Paste to the newly focused terminal.
                        if focus.is_none() || w.focused(cx) != focus {
                            return;
                        }
                        w.dispatch_event(
                            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                                keystroke: gpui::Keystroke::parse($key).unwrap(),
                                is_held: false,
                                prefer_character_input: false,
                            }),
                            cx,
                        );
                    });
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
