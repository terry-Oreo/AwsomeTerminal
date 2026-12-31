//! The recorder, key dispatch and button hints all use this table. IDs, unlike
//! labels and display order, are stable across languages and releases.
use super::{
    Action, hotkey, menu,
    operations::OperationCommand,
    settings::{self, ColorGroup, McpCommand, OptionCommand, Page, StatusCommand},
    sidebar::HostCommand,
    tools::Tool,
};
use crate::{activity::TransferCommand, app::FileCommand, debug::DebugCommand};
use alacritty_terminal::grid::Scroll;
mod dispatch;
use crate::i18n::tr;
pub(super) use dispatch::{Panel, edit_key};
use gpui::Keystroke;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod mappings;
pub(super) use mappings::{Mapping, MappingKind};

pub(super) struct Command {
    pub id: &'static str,
    pub group: &'static str,
    pub name: &'static str,
    default: &'static str,
    action: Action,
}

const fn command(
    id: &'static str,
    group: &'static str,
    name: &'static str,
    default: &'static str,
    action: Action,
) -> Command {
    Command {
        id,
        group,
        name,
        default,
        action,
    }
}

#[rustfmt::skip]
pub(super) const COMMANDS: &[Command] = &[
    command("tab", "标签与窗口", "新建标签", "cmd-t", Action::Tab),
    command("close", "标签与窗口", "关闭分屏或标签", "cmd-w", Action::Close),
    command("prev_tab", "标签与窗口", "上一个标签", "cmd-shift-[", Action::CycleTab(false)),
    command("next_tab", "标签与窗口", "下一个标签", "cmd-shift-]", Action::CycleTab(true)),
    command("tab_actions", "标签与窗口", "显示标签操作菜单", "", Action::TabMenu),
    command("move_left", "标签与窗口", "将标签左移", "", Action::ReorderTab(false)),
    command("move_right", "标签与窗口", "将标签右移", "", Action::ReorderTab(true)),
    command("workspaces", "标签与窗口", "命名工作区…", "", Action::NamedLayouts),
    command("split_right", "分屏与外观", "左右分屏", "cmd-d", Action::Split(false)),
    command("split_down", "分屏与外观", "上下分屏", "cmd-shift-d", Action::Split(true)),
    command("prev_pane", "分屏与外观", "上一个分屏", "cmd-[", Action::CyclePane(false)),
    command("next_pane", "分屏与外观", "下一个分屏", "cmd-]", Action::CyclePane(true)),
    command("maximize", "分屏与外观", "放大或还原分屏", "cmd-enter", Action::Maximize),
    command("transparent", "分屏与外观", "切换透明背景", "cmd-u", Action::Toggle),
    command("zoom_in", "分屏与外观", "增大字号", "cmd-=", Action::Zoom(1)),
    command("zoom_out", "分屏与外观", "减小字号", "cmd--", Action::Zoom(-1)),
    command("reset_zoom", "分屏与外观", "重置字号", "cmd-0", Action::ResetZoom),
    command("find", "查找与编辑", "终端内查找", "cmd-f", Action::Find),
    command("search", "查找与编辑", "全局搜索", "cmd-shift-g", Action::Tool(Tool::Global)),
    command("history", "查找与编辑", "命令历史", "cmd-r", Action::Tool(Tool::History)),
    command("directories", "查找与编辑", "目录历史", "cmd-shift-p", Action::Tool(Tool::Dirs)),
    command("complete", "查找与编辑", "单词补全", "cmd-;", Action::Tool(Tool::Complete)),
    command("paste_history", "查找与编辑", "粘贴历史", "cmd-shift-h", Action::Tool(Tool::PasteHistory)),
    command("edit_paste", "查找与编辑", "粘贴前编辑", "cmd-shift-v", Action::EditPaste),
    command("copy_mode", "查找与编辑", "复制模式", "cmd-shift-c", Action::CopyMode),
    command("prev_prompt", "查找与编辑", "上一个提示符", "cmd-shift-up", Action::PromptPrev),
    command("next_prompt", "查找与编辑", "下一个提示符", "cmd-shift-down", Action::PromptNext),
    command("select_output", "查找与编辑", "选择命令输出", "cmd-shift-l", Action::SelectOutput),
    command("clear", "查找与编辑", "清屏", "cmd-k", Action::ClearScreen),
    command("files", "连接与传输", "切换文件传输", "cmd-shift-f", Action::Files),
    command("edit_location", "连接与传输", "编辑地址栏", "cmd-l", Action::EditLocation),
    command("progress", "连接与传输", "显示或隐藏传输进度", "cmd-j", Action::Progress),
    command("bookmarks", "连接与传输", "连接书签", "", Action::Bookmarks),
    command("sidebar", "连接与传输", "SSH 侧栏", "cmd-alt-s", Action::Sidebar),
    command("remote_files", "连接与传输", "打开远端目录", "cmd-shift-o", Action::RemoteFiles),
    command("integrate", "连接与传输", "Shell 集成", "cmd-shift-i", Action::Tool(Tool::Integrate)),
    command("broadcast", "连接与传输", "批量命令广播…", "", Action::Broadcast),
    command("tmux", "连接与传输", "SSH 与 tmux…", "", Action::Tmux),
    command("select_tab_1", "标签定位", "切换到第 1 个标签", "cmd-1", Action::Select(0)),
    command("select_tab_2", "标签定位", "切换到第 2 个标签", "cmd-2", Action::Select(1)),
    command("select_tab_3", "标签定位", "切换到第 3 个标签", "cmd-3", Action::Select(2)),
    command("select_tab_4", "标签定位", "切换到第 4 个标签", "cmd-4", Action::Select(3)),
    command("select_tab_5", "标签定位", "切换到第 5 个标签", "cmd-5", Action::Select(4)),
    command("select_tab_6", "标签定位", "切换到第 6 个标签", "cmd-6", Action::Select(5)),
    command("select_tab_7", "标签定位", "切换到第 7 个标签", "cmd-7", Action::Select(6)),
    command("select_tab_8", "标签定位", "切换到第 8 个标签", "cmd-8", Action::Select(7)),
    command("select_tab_9", "标签定位", "切换到第 9 个标签", "cmd-9", Action::Select(8)),
    command("settings", "应用与窗口", "设置…", "cmd-,", Action::Settings),
    command("debug_mode", "应用与窗口", "调试模式", "cmd-alt-i", Action::DebugMode),
    command("minimize", "应用与窗口", "最小化", "cmd-m", Action::System(|| Box::new(menu::Minimize))),
    command("zoom_window", "应用与窗口", "缩放窗口", "", Action::System(|| Box::new(menu::ZoomWindow))),
    command("fullscreen", "应用与窗口", "切换全屏", "", Action::System(|| Box::new(menu::Fullscreen))),
    command("quit", "应用与窗口", "退出 OreoTerm", "cmd-q", Action::System(|| Box::new(settings::Quit))),
    command("rename_tab", "应用与窗口", "重命名标签", "", Action::Menu(|| Box::new(menu::RenameTab))),
    command("move_tab", "应用与窗口", "移到独立窗口", "", Action::Menu(|| Box::new(menu::MoveTab))),
    command("show_tabs", "应用与窗口", "显示全部标签", "", Action::Menu(|| Box::new(menu::ShowTabs))),
    command("close_group", "应用与窗口", "关闭整个标签…", "", Action::Menu(|| Box::new(menu::CloseGroup))),
    command("undo", "文本编辑 · 额外快捷键", "撤销", "", Action::Edit("cmd-z")),
    command("redo", "文本编辑 · 额外快捷键", "重做", "", Action::Edit("cmd-shift-z")),
    command("cut", "文本编辑 · 额外快捷键", "剪切", "", Action::Edit("cmd-x")),
    command("copy", "文本编辑 · 额外快捷键", "复制", "", Action::Edit("cmd-c")),
    command("paste", "文本编辑 · 额外快捷键", "粘贴", "", Action::Edit("cmd-v")),
    command("select_all", "文本编辑 · 额外快捷键", "全选", "", Action::Edit("cmd-a")),
    command("scroll_top", "终端历史与状态", "滚动到顶部", "", Action::Scroll(Scroll::Top)),
    command("scroll_bottom", "终端历史与状态", "回到底部", "", Action::Scroll(Scroll::Bottom)),
    command("page_up", "终端历史与状态", "向上翻页", "", Action::Scroll(Scroll::PageUp)),
    command("page_down", "终端历史与状态", "向下翻页", "", Action::Scroll(Scroll::PageDown)),
    command("resource_info", "终端历史与状态", "资源详情", "", Action::ResourceInfo),
    command("resource_values", "终端历史与状态", "切换状态栏读数", "", Action::ResourceValues),
    command("message_info", "终端历史与状态", "终端消息…", "", Action::Menu(|| Box::new(menu::MessageInfo))),
    command("regex", "查找与历史面板", "正则表达式", "cmd-e", Action::Panel(Panel::Regex)),
    command("case", "查找与历史面板", "区分大小写", "cmd-i", Action::Panel(Panel::Case)),
    command("find_previous", "查找与历史面板", "上一个匹配项", "", Action::Panel(Panel::Previous)),
    command("find_next", "查找与历史面板", "下一个匹配项", "", Action::Panel(Panel::Next)),
    command("find_close", "查找与历史面板", "关闭查找或历史面板", "", Action::Panel(Panel::Close)),
    command("load_more", "查找与历史面板", "加载更多搜索结果", "", Action::Panel(Panel::More)),
    command("choose_hit", "查找与历史面板", "使用所选结果", "", Action::Panel(Panel::Choose)),
    command("paste_history_edit", "查找与历史面板", "编辑所选粘贴记录", "cmd-e", Action::Panel(Panel::EditHistory)),
    command("paste_confirm", "查找与历史面板", "粘贴编辑后的内容", "cmd-enter", Action::Panel(Panel::Paste)),
    command("settings_appearance", "设置导航", "配置与外观", "", Action::Options(OptionCommand::Page(Page::Appearance))),
    command("settings_colors", "设置导航", "配色", "", Action::Options(OptionCommand::Page(Page::Colors))),
    command("settings_text", "设置导航", "字体与光标", "", Action::Options(OptionCommand::Page(Page::Text))),
    command("settings_sessions", "设置导航", "分屏与会话", "", Action::Options(OptionCommand::Page(Page::Sessions))),
    command("settings_status", "设置导航", "自定义状态栏…", "", Action::Options(OptionCommand::Page(Page::Status))),
    command("settings_shortcuts", "设置导航", "键盘快捷键…", "", Action::Options(OptionCommand::Page(Page::Shortcuts))),
    command("settings_mcp", "设置导航", "MCP 设置", "", Action::Options(OptionCommand::Page(Page::Mcp))),
    command("settings_mappings", "设置导航", "终端按键映射", "", Action::Options(OptionCommand::Mappings)),
    command("settings_find", "设置导航", "查找当前设置或快捷键", "cmd-f", Action::Options(OptionCommand::Find)),
    command("settings_search", "设置导航", "搜索所有设置", "cmd-shift-f", Action::Options(OptionCommand::Search)),
    command("settings_close", "设置导航", "关闭设置", "cmd-w", Action::Options(OptionCommand::Close)),
    command("profile_prev", "配置与外观调整", "上一个配置", "", Action::Options(OptionCommand::Profile(false))),
    command("profile_next", "配置与外观调整", "下一个配置", "", Action::Options(OptionCommand::Profile(true))),
    command("scheme_prev", "配置与外观调整", "上一套配色", "", Action::Options(OptionCommand::Scheme(false))),
    command("scheme_next", "配置与外观调整", "下一套配色", "", Action::Options(OptionCommand::Scheme(true))),
    command("delete_profile", "配置与外观调整", "删除当前配置…", "", Action::Options(OptionCommand::ConfirmDelete)),
    command("default_local", "配置与外观调整", "设为新标签默认配置", "", Action::Options(OptionCommand::Default(false))),
    command("default_remote", "配置与外观调整", "设为 SSH 默认配置", "", Action::Options(OptionCommand::Default(true))),
    command("font", "配置与外观调整", "选择主字体…", "", Action::Options(OptionCommand::Font(false))),
    command("font_alt", "配置与外观调整", "选择备用字体…", "", Action::Options(OptionCommand::Font(true))),
    command("new_profile", "配置与外观调整", "新建配置", "", Action::NewProfile),
    command("undo_profile", "配置与外观调整", "撤销删除配置", "", Action::UndoDeleteProfile),
    command("pin_profile", "配置与外观调整", "固定或取消固定配置", "", Action::PinProfile),
    command("scrollback_more", "配置与外观调整", "增加回滚行数", "", Action::Scrollback(1)),
    command("scrollback_less", "配置与外观调整", "减少回滚行数", "", Action::Scrollback(-1)),
    command("cursor", "配置与外观调整", "切换光标样式", "", Action::Cursor),
    command("blink", "配置与外观调整", "切换光标闪烁", "", Action::Blink),
    command("solid_ansi", "配置与外观调整", "切换 ANSI 背景不透明", "", Action::SolidAnsi),
    command("blur", "配置与外观调整", "切换磨砂背景", "", Action::Blur),
    command("blur_more", "配置与外观调整", "增强磨砂", "", Action::Strength(10)),
    command("blur_less", "配置与外观调整", "减弱磨砂", "", Action::Strength(-10)),
    command("image", "配置与外观调整", "选择背景图片…", "", Action::Image),
    command("remove_image", "配置与外观调整", "移除背景图片", "", Action::RemoveImage),
    command("fit", "配置与外观调整", "切换背景图片适应方式", "", Action::Fit),
    command("mix_more", "配置与外观调整", "提高图片不透明度", "", Action::Mix(5)),
    command("mix_less", "配置与外观调整", "降低图片不透明度", "", Action::Mix(-5)),
    command("restore", "配置与外观调整", "切换会话恢复", "", Action::Restore),
    command("protect", "配置与外观调整", "切换未知任务关闭确认", "", Action::ProtectUnknown),
    command("sidebar_left", "配置与外观调整", "将 SSH 侧栏移到左侧", "", Action::SidebarRight(false)),
    command("sidebar_right", "配置与外观调整", "将 SSH 侧栏移到右侧", "", Action::SidebarRight(true)),
    command("language", "配置与外观调整", "切换中英文", "", Action::Options(OptionCommand::Language)),
    command("ui_system", "配置与外观调整", "界面跟随系统", "", Action::Options(OptionCommand::Interface(crate::theme::UiAppearance::System))),
    command("ui_light", "配置与外观调整", "使用浅色界面", "", Action::Options(OptionCommand::Interface(crate::theme::UiAppearance::Light))),
    command("ui_dark", "配置与外观调整", "使用深色界面", "", Action::Options(OptionCommand::Interface(crate::theme::UiAppearance::Dark))),
    command("ui_preset", "配置与外观调整", "界面沿用终端配色", "", Action::Options(OptionCommand::Interface(crate::theme::UiAppearance::Terminal))),
    command("rules", "配置与外观调整", "配置名称与自动匹配", "", Action::Options(OptionCommand::ProfileRules)),
    command("image_settings", "配置与外观调整", "背景图片设置", "", Action::Options(OptionCommand::ImageSettings)),
    command("color_ui", "配置与外观调整", "编辑界面颜色", "", Action::Options(OptionCommand::Colors(ColorGroup::Interface))),
    command("color_terminal", "配置与外观调整", "编辑终端颜色", "", Action::Options(OptionCommand::Colors(ColorGroup::Terminal))),
    command("color_ansi", "配置与外观调整", "编辑 ANSI 颜色", "", Action::Options(OptionCommand::Colors(ColorGroup::Ansi))),
    command("contrast", "配置与外观调整", "切换增强前景对比度", "", Action::Options(OptionCommand::Contrast)),
    command("mapping_new", "配置与外观调整", "新建终端按键映射", "", Action::Options(OptionCommand::NewMapping)),
    command("modified_keys", "配置与外观调整", "切换仅显示已修改快捷键", "", Action::Options(OptionCommand::ChangedKeys)),
    command("transparency_more", "配置与外观调整", "增加背景透明度", "", Action::Transparency(5)),
    command("transparency_less", "配置与外观调整", "降低背景透明度", "", Action::Transparency(-5)),
    command("connect", "连接管理", "连接当前地址", "", Action::File(FileCommand::Connect)),
    command("edit_connection", "连接管理", "更换连接…", "", Action::File(FileCommand::EditConnection)),
    command("reconnect", "连接管理", "重新连接", "", Action::File(FileCommand::Reconnect)),
    command("disconnect", "连接管理", "断开连接", "", Action::File(FileCommand::Disconnect)),
    command("retry_connection", "连接管理", "重试失败的连接或目录", "", Action::File(FileCommand::RetryConnection)),
    command("edit_failed", "连接管理", "编辑失败的连接或目录", "", Action::File(FileCommand::EditFailed)),
    command("cancel_recovery", "连接管理", "取消待恢复的传输", "", Action::File(FileCommand::CancelRecovery)),
    command("mount_volume", "连接管理", "打开挂载卷…", "", Action::File(FileCommand::MountVolume)),
    command("open_vault", "连接管理", "打开 Cryptomator 保险库…", "", Action::File(FileCommand::Vault)),
    command("forget_recent", "连接管理", "移除所选最近连接", "", Action::File(FileCommand::ForgetRecent)),
    command("clear_recents", "连接管理", "清空最近连接…", "", Action::File(FileCommand::ClearRecents)),
    command("up", "目录浏览", "上级目录", "", Action::File(FileCommand::Up)),
    command("root_folder", "目录浏览", "根目录", "", Action::File(FileCommand::Root)),
    command("refresh", "目录浏览", "刷新", "", Action::File(FileCommand::Refresh)),
    command("open_terminal", "目录浏览", "在终端中打开", "", Action::File(FileCommand::OpenTerminal)),
    command("open_entry", "目录浏览", "打开所选文件或目录", "", Action::File(FileCommand::Open)),
    command("open_parent", "目录浏览", "打开所在目录", "", Action::File(FileCommand::OpenParent)),
    command("search_tree", "目录浏览", "按筛选条件搜索子目录", "", Action::File(FileCommand::SearchTree)),
    command("clear_filter", "目录浏览", "清除筛选并返回目录", "", Action::File(FileCommand::ClearFilter)),
    command("sort_name", "目录浏览", "按名称排序", "", Action::File(FileCommand::SortName)),
    command("sort_size", "目录浏览", "按大小排序", "", Action::File(FileCommand::SortSize)),
    command("sort_permissions", "目录浏览", "按权限排序", "", Action::File(FileCommand::SortPermissions)),
    command("sort_modified", "目录浏览", "按修改时间排序", "", Action::File(FileCommand::SortModified)),
    command("file_select_all", "目录浏览", "选择所有文件", "", Action::File(FileCommand::SelectAll)),
    command("file_deselect", "目录浏览", "取消文件选择", "", Action::File(FileCommand::Deselect)),
    command("more", "目录浏览", "更多文件操作", "", Action::File(FileCommand::More)),
    command("file_menu", "目录浏览", "显示文件快捷菜单", "", Action::File(FileCommand::ContextMenu)),
    command("new_folder", "文件操作", "新建文件夹…", "", Action::File(FileCommand::NewFolder)),
    command("new_file", "文件操作", "新建空文件…", "", Action::File(FileCommand::NewFile)),
    command("file_rename", "文件操作", "重命名或移动所选项…", "", Action::File(FileCommand::Rename)),
    command("file_delete", "文件操作", "删除所选项…", "", Action::File(FileCommand::Delete)),
    command("chmod", "文件操作", "修改权限…", "", Action::File(FileCommand::Chmod)),
    command("edit_folder", "文件操作", "在编辑器打开当前目录", "", Action::File(FileCommand::EditFolder)),
    command("edit_selection", "文件操作", "在编辑器打开所选项…", "", Action::File(FileCommand::EditSelection)),
    command("quick_look", "文件操作", "快速查看", "", Action::File(FileCommand::QuickLook)),
    command("file_preview", "文件操作", "预览文件开头", "", Action::File(FileCommand::Preview)),
    command("copy_path", "文件操作", "复制远程路径", "", Action::File(FileCommand::CopyPath)),
    command("checksum", "文件操作", "计算 SHA-256 校验和", "", Action::File(FileCommand::Checksum)),
    command("compress", "文件操作", "远端压缩为 .tar.gz", "", Action::File(FileCommand::Compress)),
    command("extract", "文件操作", "远端解压到当前目录", "", Action::File(FileCommand::Extract)),
    command("server_copy", "文件操作", "服务端复制…", "", Action::File(FileCommand::ServerCopy)),
    command("copy_across", "文件操作", "复制到其他标签", "", Action::File(FileCommand::CopyAcross)),
    command("paste_across", "文件操作", "粘贴到当前目录", "", Action::File(FileCommand::PasteAcross)),
    command("s3_object", "文件操作", "S3 对象属性与版本…", "", Action::File(FileCommand::Object)),
    command("s3_share", "文件操作", "复制 S3 限时下载链接…", "", Action::File(FileCommand::Share)),
    command("quota", "文件操作", "远端配额…", "", Action::File(FileCommand::Quota)),
    command("upload", "文件传输", "上传…", "", Action::File(FileCommand::Upload)),
    command("download", "文件传输", "下载所选项", "", Action::File(FileCommand::Download)),
    command("download_to", "文件传输", "另存为或下载到…", "", Action::File(FileCommand::DownloadTo)),
    command("download_folder", "文件传输", "设置默认下载目录…", "", Action::File(FileCommand::DownloadFolder)),
    command("sync_folder", "文件传输", "同步目录…", "", Action::File(FileCommand::Synchronize)),
    command("limits", "文件传输", "传输设置…", "", Action::File(FileCommand::Limits)),
    command("bookmark_new", "连接书签", "新建书签…", "", Action::File(FileCommand::NewBookmark)),
    command("bookmark_new_sftp", "连接书签", "新建 SFTP 书签…", "", Action::File(FileCommand::NewSftp)),
    command("bookmark_new_ftp", "连接书签", "新建 FTP / FTPS 书签…", "", Action::File(FileCommand::NewFtp)),
    command("bookmark_new_s3", "连接书签", "新建 S3 书签…", "", Action::File(FileCommand::NewS3)),
    command("bookmark_find", "连接书签", "搜索书签", "", Action::File(FileCommand::BookmarkFind)),
    command("bookmark_clear", "连接书签", "清除书签搜索", "", Action::File(FileCommand::BookmarkClear)),
    command("bookmark_all", "连接书签", "显示全部书签", "", Action::File(FileCommand::BookmarkAll)),
    command("bookmark_sftp", "连接书签", "显示 SFTP 书签", "", Action::File(FileCommand::BookmarkSftp)),
    command("bookmark_ftp", "连接书签", "显示 FTP / FTPS 书签", "", Action::File(FileCommand::BookmarkFtp)),
    command("bookmark_s3", "连接书签", "显示 S3 书签", "", Action::File(FileCommand::BookmarkS3)),
    command("bookmark_ssh", "连接书签", "显示 SSH Config", "", Action::File(FileCommand::BookmarkSsh)),
    command("bookmark_connect", "连接书签", "连接所选书签或主机", "", Action::File(FileCommand::BookmarkConnect)),
    command("bookmark_edit", "连接书签", "编辑所选书签…", "", Action::File(FileCommand::BookmarkEdit)),
    command("bookmark_delete", "连接书签", "删除所选书签…", "", Action::File(FileCommand::BookmarkDelete)),
    command("bookmark_alias", "连接书签", "收藏所选 SSH 别名…", "", Action::File(FileCommand::BookmarkAlias)),
    command("bookmark_import", "连接书签", "导入书签…", "", Action::File(FileCommand::BookmarkImport)),
    command("bookmark_export", "连接书签", "导出书签…", "", Action::File(FileCommand::BookmarkExport)),
    command("group_new", "连接书签", "新建书签分组…", "", Action::File(FileCommand::GroupNew)),
    command("group_rename", "连接书签", "重命名书签分组…", "", Action::File(FileCommand::GroupRename)),
    command("group_remove", "连接书签", "删除书签分组…", "", Action::File(FileCommand::GroupRemove)),
    command("group_prev", "连接书签", "上一个书签分组", "", Action::File(FileCommand::GroupPrev)),
    command("group_next", "连接书签", "下一个书签分组", "", Action::File(FileCommand::GroupNext)),
    command("mount_open", "连接书签", "打开已挂载的目录…", "", Action::File(FileCommand::MountOpen)),
    command("mount_flush", "连接书签", "回传已挂载的目录…", "", Action::File(FileCommand::MountFlush)),
    command("mount_remove", "连接书签", "卸载目录…", "", Action::File(FileCommand::MountRemove)),
    command("watch_stop", "连接书签", "停止文件监听…", "", Action::File(FileCommand::StopWatch)),
    command("transfer_tasks", "传输进度", "显示传输任务", "", Action::Transfer(TransferCommand::Tasks)),
    command("transfer_mounts", "传输进度", "显示挂载活动", "", Action::Transfer(TransferCommand::Mounts)),
    command("transfer_collapse", "传输进度", "收起或展开传输进度", "", Action::Transfer(TransferCommand::Collapse)),
    command("transfer_previous", "传输进度", "上一个传输任务", "", Action::Transfer(TransferCommand::Previous)),
    command("transfer_next", "传输进度", "下一个传输任务", "", Action::Transfer(TransferCommand::Next)),
    command("transfer_pause", "传输进度", "暂停或继续传输", "", Action::Transfer(TransferCommand::Pause)),
    command("transfer_cancel", "传输进度", "取消传输…", "", Action::Transfer(TransferCommand::Cancel)),
    command("transfer_retry", "传输进度", "重试传输…", "", Action::Transfer(TransferCommand::Retry)),
    command("transfer_reveal", "传输进度", "在 Finder 中显示下载项", "", Action::Transfer(TransferCommand::Reveal)),
    command("transfer_dismiss", "传输进度", "移除失败记录", "", Action::Transfer(TransferCommand::Dismiss)),
    command("status_compact", "状态栏", "切换紧凑布局", "", Action::Options(OptionCommand::Status(StatusCommand::Compact))),
    command("status_host", "状态栏", "显示或隐藏主机", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Host)))),
    command("status_path", "状态栏", "显示或隐藏工作目录", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Path)))),
    command("status_command", "状态栏", "显示或隐藏命令状态", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Command)))),
    command("status_font", "状态栏", "显示或隐藏字号与编码", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Font)))),
    command("status_cpu", "状态栏", "显示或隐藏 CPU", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Cpu)))),
    command("status_memory", "状态栏", "显示或隐藏内存", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Memory)))),
    command("status_disk", "状态栏", "显示或隐藏系统盘", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Disk)))),
    command("status_swap", "状态栏", "显示或隐藏交换空间", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Swap)))),
    command("status_download", "状态栏", "显示或隐藏网络接收", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Download)))),
    command("status_upload", "状态栏", "显示或隐藏网络发送", "", Action::Options(OptionCommand::Status(StatusCommand::Toggle(crate::terminal::status::Item::Upload)))),
    command("status_trend", "状态栏", "资源样式设为趋势图", "", Action::Options(OptionCommand::Status(StatusCommand::Style(crate::terminal::status::Style::Trend)))),
    command("status_meter", "状态栏", "资源样式设为用量条", "", Action::Options(OptionCommand::Status(StatusCommand::Style(crate::terminal::status::Style::Meter)))),
    command("status_plain", "状态栏", "资源样式设为纯数值", "", Action::Options(OptionCommand::Status(StatusCommand::Style(crate::terminal::status::Style::Plain)))),
    command("status_disk_percent", "状态栏", "系统盘显示占用百分比", "", Action::Options(OptionCommand::Status(StatusCommand::Capacity(crate::terminal::status::Capacity::Percent)))),
    command("status_disk_free", "状态栏", "系统盘显示可用容量", "", Action::Options(OptionCommand::Status(StatusCommand::Capacity(crate::terminal::status::Capacity::Free)))),
    command("status_disk_both", "状态栏", "系统盘显示已用和可用容量", "", Action::Options(OptionCommand::Status(StatusCommand::Capacity(crate::terminal::status::Capacity::Both)))),
    command("status_reset", "状态栏", "恢复状态栏默认设置", "", Action::Options(OptionCommand::Status(StatusCommand::Reset))),
    command("mcp_guide", "MCP 配置", "打开 MCP 配置向导", "", Action::Options(OptionCommand::Mcp(McpCommand::Start))),
    command("mcp_previous", "MCP 配置", "向导上一步", "", Action::Options(OptionCommand::Mcp(McpCommand::Previous))),
    command("mcp_next", "MCP 配置", "向导下一步或完成", "", Action::Options(OptionCommand::Mcp(McpCommand::Next))),
    command("mcp_exit", "MCP 配置", "退出 MCP 配置向导", "", Action::Options(OptionCommand::Mcp(McpCommand::Exit))),
    command("mcp_codex", "MCP 配置", "预览 Codex 配置变更", "", Action::Options(OptionCommand::Mcp(McpCommand::PreviewCodex))),
    command("mcp_antigravity", "MCP 配置", "预览 Antigravity 配置变更", "", Action::Options(OptionCommand::Mcp(McpCommand::PreviewAntigravity))),
    command("mcp_json", "MCP 配置", "查看通用 JSON 配置", "", Action::Options(OptionCommand::Mcp(McpCommand::Select(crate::terminal::mcp::Config::Json)))),
    command("mcp_vscode", "MCP 配置", "查看 VS Code 配置", "", Action::Options(OptionCommand::Mcp(McpCommand::Select(crate::terminal::mcp::Config::VsCode)))),
    command("mcp_toml", "MCP 配置", "查看 Codex TOML 配置", "", Action::Options(OptionCommand::Mcp(McpCommand::Select(crate::terminal::mcp::Config::Toml)))),
    command("mcp_path", "MCP 配置", "查看手动配置路径", "", Action::Options(OptionCommand::Mcp(McpCommand::Select(crate::terminal::mcp::Config::Path)))),
    command("mcp_url", "MCP 配置", "查看 HTTP 配置", "", Action::Options(OptionCommand::Mcp(McpCommand::Select(crate::terminal::mcp::Config::Url)))),
    command("mcp_manual", "MCP 配置", "返回手动配置", "", Action::Options(OptionCommand::Mcp(McpCommand::Manual))),
    command("mcp_copy", "MCP 配置", "复制所选配置、路径或 URL", "", Action::Options(OptionCommand::Mcp(McpCommand::Copy))),
    command("mcp_copy_test", "MCP 配置", "复制验证提示", "", Action::Options(OptionCommand::Mcp(McpCommand::CopyTest))),
    command("mcp_stop_http", "MCP 配置", "关闭 MCP 服务", "", Action::Options(OptionCommand::Mcp(McpCommand::Stop))),
    command("host_search", "SSH 主机", "搜索主机", "", Action::Host(HostCommand::Search)),
    command("host_clear", "SSH 主机", "清除主机筛选", "", Action::Host(HostCommand::Clear)),
    command("host_refresh", "SSH 主机", "刷新主机列表", "", Action::Host(HostCommand::Refresh)),
    command("host_manage", "SSH 主机", "管理主机书签", "", Action::Host(HostCommand::Manage)),
    command("host_add", "SSH 主机", "新建主机书签", "", Action::Host(HostCommand::Add)),
    command("host_previous", "SSH 主机", "选择上一台主机", "", Action::Host(HostCommand::Previous)),
    command("host_next", "SSH 主机", "选择下一台主机", "", Action::Host(HostCommand::Next)),
    command("host_ssh", "SSH 主机", "通过 SSH 打开所选主机", "", Action::Host(HostCommand::Ssh)),
    command("host_sftp", "SSH 主机", "通过 SFTP 打开所选主机", "", Action::Host(HostCommand::Sftp)),
    command("host_tmux", "SSH 主机", "在所选主机打开 tmux", "", Action::Host(HostCommand::Tmux)),
    command("operation_previous", "会话操作面板", "上一工作区或广播目标", "", Action::Operation(OperationCommand::Previous)),
    command("operation_next", "会话操作面板", "下一工作区或广播目标", "", Action::Operation(OperationCommand::Next)),
    command("operation_toggle_target", "会话操作面板", "勾选或取消勾选广播目标", "", Action::Operation(OperationCommand::ToggleTarget)),
    command("operation_save", "会话操作面板", "保存当前布局", "", Action::Operation(OperationCommand::Save)),
    command("operation_open", "会话操作面板", "打开指定工作区", "", Action::Operation(OperationCommand::Open)),
    command("operation_delete", "会话操作面板", "删除指定工作区…", "", Action::Operation(OperationCommand::Delete)),
    command("operation_submit", "会话操作面板", "提交当前会话操作", "", Action::Operation(OperationCommand::Submit)),
    command("operation_cancel", "会话操作面板", "关闭会话操作面板", "", Action::Operation(OperationCommand::Cancel)),
    command("debug_toggle", "调试与日志", "展开或收起调试监控", "", Action::Debug(DebugCommand::Toggle)),
    command("debug_vsync", "调试与日志", "切换连续测帧", "", Action::Debug(DebugCommand::Vsync)),
    command("debug_all", "调试与日志", "显示全部日志", "", Action::Debug(DebugCommand::All)),
    command("debug_info", "调试与日志", "显示 INFO 及以上日志", "", Action::Debug(DebugCommand::Info)),
    command("debug_warn", "调试与日志", "显示 WARN 及以上日志", "", Action::Debug(DebugCommand::Warn)),
    command("debug_error", "调试与日志", "仅显示错误日志", "", Action::Debug(DebugCommand::Error)),
    command("debug_trace", "调试与日志", "切换 TRACE 日志", "", Action::Debug(DebugCommand::Trace)),
    command("debug_search", "调试与日志", "搜索日志", "", Action::Debug(DebugCommand::Search)),
    command("debug_clear_search", "调试与日志", "清除日志搜索", "", Action::Debug(DebugCommand::ClearSearch)),
    command("debug_reverse", "调试与日志", "反转日志顺序", "", Action::Debug(DebugCommand::Reverse)),
    command("debug_pause", "调试与日志", "暂停或继续日志更新", "", Action::Debug(DebugCommand::Pause)),
    command("debug_previous", "调试与日志", "选择上一条日志", "", Action::Debug(DebugCommand::Previous)),
    command("debug_next", "调试与日志", "选择下一条日志", "", Action::Debug(DebugCommand::Next)),
    command("debug_copy", "调试与日志", "复制当前筛选的日志", "", Action::Debug(DebugCommand::Copy)),
    command("debug_clear", "调试与日志", "清空日志", "", Action::Debug(DebugCommand::Clear)),
    command("debug_copy_selection", "调试与日志", "复制所选日志", "", Action::Debug(DebugCommand::CopySelection)),
    command("debug_close_detail", "调试与日志", "关闭日志详情", "", Action::Debug(DebugCommand::CloseDetail)),
];

impl Command {
    pub fn default_key(&self) -> Option<Chord> {
        (!self.default.is_empty()).then(|| {
            Chord::capture(&Keystroke::parse(self.default).expect("default shortcut")).unwrap()
        })
    }

    fn available_on(&self, files: bool) -> bool {
        if self.local() {
            return false;
        }
        match self.action {
            Action::EditLocation | Action::File(_) => files,
            Action::Menu(_)
            | Action::System(_)
            | Action::Edit(_)
            | Action::DebugMode
            | Action::Settings
            | Action::Options(_)
            | Action::Transfer(_)
            | Action::Operation(_)
            | Action::Host(_)
            | Action::Debug(_)
            | Action::SidebarRight(_) => true,
            Action::Tab
            | Action::Close
            | Action::CycleTab(_)
            | Action::TabMenu
            | Action::ReorderTab(_)
            | Action::Select(_)
            | Action::Files
            | Action::Find
            | Action::Bookmarks
            | Action::Progress
            | Action::Sidebar
            | Action::NamedLayouts => true,
            _ => !files,
        }
    }
}

// Translate at the UI boundary so preferences and the command table stay portable.
// Leave Ctrl+C, Ctrl+D and other ordinary terminal control sequences untouched.
#[cfg(windows)]
pub(super) fn windows_key(event: &gpui::KeyDownEvent) -> gpui::KeyDownEvent {
    let mut event = event.clone();
    let key = &mut event.keystroke;
    let m = &mut key.modifiers;
    if m.control && !m.platform && !m.function && !event.prefer_character_input {
        if m.shift {
            m.platform = true;
            m.control = false;
            m.shift = m.alt;
            m.alt = false;
            // GPUI can report punctuation as the shifted character.
            if let Some(i) = r#"~!@#$%^&*()_+{}|:"<>?"#.find(&key.key)
                && key.key.len() == 1
            {
                key.key = r#"`1234567890-=[]\;',./"#[i..i + 1].to_owned();
            }
        } else if (!m.alt && matches!(key.key.as_str(), "," | "v"))
            || (m.alt && key.key_char.is_none())
        {
            m.platform = true;
            m.control = false;
        }
    }
    event
}

// Command is always required to keep ordinary typing and Ctrl/Option shell input intact.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct Chord {
    key: String,
    #[serde(default)]
    ctrl: bool,
    #[serde(default)]
    alt: bool,
    #[serde(default)]
    shift: bool,
}

impl Chord {
    pub fn capture(ks: &Keystroke) -> Option<Self> {
        let m = ks.modifiers;
        if !m.platform || m.function {
            return None;
        }
        let mut key = ks.key.to_ascii_lowercase();
        let mut shift = m.shift;
        // GPUI on macOS folds Shift into punctuation, e.g. Shift+[ becomes {.
        const SHIFTED: &str = r#"~!@#$%^&*()_+{}|:"<>?"#;
        const BASE: &str = r#"`1234567890-=[]\;',./"#;
        if key.len() == 1
            && let Some(i) = SHIFTED.find(&key)
        {
            key = BASE[i..i + 1].to_owned();
            shift = true;
        }
        // ⌘+ and ⌘= have always shared the same zoom command.
        if key == "=" && !m.control && !m.alt {
            shift = false;
        }
        let chord = Self {
            key,
            ctrl: m.control,
            alt: m.alt,
            shift,
        };
        chord.supported().then_some(chord)
    }

    fn supported(&self) -> bool {
        let key = self.key.as_str();
        (key.len() == 1
            && (key.as_bytes()[0].is_ascii_lowercase()
                || key.as_bytes()[0].is_ascii_digit()
                || r#"`-=[]\;',./"#.contains(key)))
            || matches!(key, "enter" | "space" | "up" | "down" | "left" | "right")
            || key
                .strip_prefix('f')
                .is_some_and(|n| !n.starts_with('0') && matches!(n.parse::<u8>(), Ok(1..=20)))
    }

    pub fn matches_query(&self, query: &str) -> bool {
        let normalized = query
            .replace("command", "⌘")
            .replace("cmd", "⌘")
            .replace("ctrl", "⌃")
            .replace("control", "⌃")
            .replace("option", "⌥")
            .replace("alt", "⌥")
            .replace("shift", "⇧");
        let normalized = normalized.replace(['+', ' '], "");
        !normalized.is_empty()
            && (self.mac_label().to_lowercase().contains(&normalized)
                || self
                    .label()
                    .to_lowercase()
                    .replace('+', "")
                    .contains(&query.replace(['+', ' '], "")))
    }

    fn native_edit(&self) -> bool {
        !self.ctrl && !self.alt && (self.key == "z" || (!self.shift && self.key == "x"))
    }

    fn reserved(&self) -> bool {
        let key = self.key.as_str();
        (!self.ctrl
            && !self.alt
            && !self.shift
            && matches!(key, "a" | "c" | "v" | "h" | "space" | "`"))
            || (!self.ctrl && self.alt && !self.shift && matches!(key, "h" | "m" | "space"))
            || (!self.ctrl && !self.alt && self.shift && matches!(key, "q" | "`" | "3" | "4" | "5"))
            || (self.ctrl && !self.alt && !self.shift && matches!(key, "q" | "space"))
    }

    pub fn from_global(choice: u32) -> Option<Self> {
        let (key, ctrl, alt, shift) = hotkey::decode(choice)?;
        Some(Self {
            key: key.to_owned(),
            ctrl,
            alt,
            shift,
        })
    }

    pub fn global(&self) -> Option<u32> {
        hotkey::encode(&self.key, self.ctrl, self.alt, self.shift)
    }

    pub fn label(&self) -> String {
        let label = self.mac_label();
        if cfg!(windows) {
            let key = label.split_once('⌘').unwrap().1;
            let modifiers = match (self.ctrl, self.alt, self.shift) {
                (false, false, false) => "Ctrl+Shift",
                (false, false, true) => "Ctrl+Alt+Shift",
                (false, true, false) => "Ctrl+Alt",
                _ => {
                    return label
                        .replace('⌃', "Ctrl+")
                        .replace('⌥', "Alt+")
                        .replace('⇧', "Shift+")
                        .replace('⌘', "Win+");
                }
            };
            return format!("{modifiers}+{key}");
        }
        label
    }

    fn mac_label(&self) -> String {
        let mut label = String::new();
        if self.ctrl {
            label.push('⌃');
        }
        if self.alt {
            label.push('⌥');
        }
        if self.shift {
            label.push('⇧');
        }
        label.push('⌘');
        match self.key.as_str() {
            "space" => label.push_str("Space"),
            "enter" => label.push('↩'),
            "left" => label.push('←'),
            "right" => label.push('→'),
            "up" => label.push('↑'),
            "down" => label.push('↓'),
            _ => label.push_str(&self.key.to_ascii_uppercase()),
        }
        label
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub(super) struct Shortcuts {
    bindings: Vec<Option<Chord>>,
    pub global_hotkey: u32,
    pub mappings: Vec<Mapping>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            bindings: COMMANDS.iter().map(Command::default_key).collect(),
            global_hotkey: 0,
            mappings: Vec::new(),
        }
    }
}

impl Shortcuts {
    pub fn get(&self, index: usize) -> Option<&Chord> {
        self.bindings[index].as_ref()
    }

    pub fn label(&self, id: &str) -> String {
        COMMANDS
            .iter()
            .position(|spec| spec.id == id)
            .and_then(|index| self.get(index))
            .map(Chord::label)
            .unwrap_or_default()
    }

    pub fn hint(&self, id: &str, label: &str) -> String {
        COMMANDS
            .iter()
            .position(|spec| spec.id == id)
            .and_then(|index| self.get(index))
            .map_or_else(
                || label.to_owned(),
                |key| format!("{label}    {}", key.label()),
            )
    }

    pub fn action(&self, ks: &Keystroke, files: bool) -> Option<Action> {
        self.matching(ks, |cmd| cmd.available_on(files))
    }

    fn matching(&self, ks: &Keystroke, accept: impl Fn(&Command) -> bool) -> Option<Action> {
        let key = Chord::capture(ks)?;
        self.bindings
            .iter()
            .zip(COMMANDS)
            .find(|(binding, spec)| binding.as_ref() == Some(&key) && accept(spec))
            .map(|(_, spec)| spec.action.clone())
    }

    pub fn conflict(&self, index: Option<usize>, chord: &Chord, global: u32) -> Option<String> {
        // A missing command index means the global shortcut itself is being edited.
        self.key_conflict(index, None, chord, if index.is_some() { global } else { 0 })
    }

    fn key_conflict(
        &self,
        command: Option<usize>,
        mapping: Option<usize>,
        chord: &Chord,
        global: u32,
    ) -> Option<String> {
        if chord.reserved()
            || chord.native_edit()
            || (command.is_some_and(|i| {
                matches!(COMMANDS[i].action, Action::Panel(_) | Action::Operation(_))
            }) && !chord.ctrl
                && !chord.alt
                && matches!(chord.key.as_str(), "left" | "right"))
        {
            return Some(tf!(
                "{} 是系统或应用保留键",
                "{} is reserved by macOS or OreoTerm",
                chord.label()
            ));
        }
        if self
            .mappings
            .iter()
            .enumerate()
            .any(|(i, m)| Some(i) != mapping && &m.chord == chord)
        {
            return Some(tf!(
                "{} 已用于其他按键映射",
                "{} is already used by an input mapping",
                chord.label()
            ));
        }
        let other = if Chord::from_global(global).as_ref() == Some(chord) {
            tr("全局呼出窗口")
        } else {
            let (i, _) = self.bindings.iter().enumerate().find(|(i, key)| {
                Some(*i) != command
                    && key.as_ref() == Some(chord)
                    && command.is_none_or(|j| COMMANDS[*i].overlaps(&COMMANDS[j]))
            })?;
            tr(COMMANDS[i].name)
        };
        Some(tf!(
            "{} 已用于「{other}」",
            "{} is already assigned to {other}",
            chord.label()
        ))
    }

    pub fn set(&mut self, index: usize, key: Option<Chord>) {
        self.bindings[index] = key;
    }

    pub fn valid(&self) -> bool {
        self.bindings.iter().enumerate().all(|(i, key)| {
            key.as_ref().is_none_or(|k| {
                k.supported()
                    && !k.reserved()
                    && !self.bindings[..i]
                        .iter()
                        .enumerate()
                        .any(|(j, other)| key == other && COMMANDS[i].overlaps(&COMMANDS[j]))
            })
        })
    }
}

// Preserve the historic 8-character field so older installations can still
// open terminal.json. Store additional bindings by ID, never by display order.
const LEGACY: [&str; 8] = [
    "tab",
    "close",
    "split_right",
    "split_down",
    "transparent",
    "find",
    "files",
    "progress",
];
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    shortcuts: Vec<char>,
    global_hotkey: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_hotkey: Option<u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    key_bindings: BTreeMap<String, Option<Chord>>,
    #[serde(
        default,
        deserialize_with = "mappings::read",
        skip_serializing_if = "Vec::is_empty"
    )]
    input_mappings: Vec<Mapping>,
}

impl From<Saved> for Shortcuts {
    fn from(mut saved: Saved) -> Self {
        let mut keys = Self::default();
        let mut new_defaults = Vec::new();
        for (i, spec) in COMMANDS.iter().enumerate() {
            if let Some(key) = saved.key_bindings.remove(spec.id) {
                // A malformed editing alias must never dispatch itself recursively.
                keys.bindings[i] =
                    key.filter(|k| !matches!(spec.action, Action::Edit(_)) || !k.native_edit());
            } else if matches!(
                spec.action,
                Action::EditLocation | Action::Panel(_) | Action::Options(_)
            ) && !spec.default.is_empty()
            {
                new_defaults.push(i);
            } else if saved.shortcuts.len() == LEGACY.len()
                && let Some(n) = LEGACY.iter().position(|id| *id == spec.id)
                && saved.shortcuts[n].is_ascii_alphabetic()
            {
                let c = saved.shortcuts[n];
                keys.bindings[i] = Some(Chord {
                    key: c.to_ascii_lowercase().to_string(),
                    shift: c.is_ascii_uppercase(),
                    ctrl: false,
                    alt: false,
                });
            }
        }
        // New global shortcuts live separately because previous versions
        // decode global_hotkey as u8 and reject the whole file on overflow.
        let global = saved
            .custom_hotkey
            .unwrap_or(u32::from(saved.global_hotkey));
        // Existing bindings and terminal mappings predate some context defaults.
        // Never discard an entire keymap just because a new default was added.
        for i in new_defaults {
            if let Some(key) = keys.get(i)
                && (keys.conflict(Some(i), key, global).is_some()
                    || saved.input_mappings.iter().any(|m| &m.chord == key))
            {
                keys.set(i, None);
            }
        }
        if let Some(chord) = Chord::from_global(global)
            && keys.conflict(None, &chord, 0).is_none()
        {
            keys.global_hotkey = global;
        }
        // A bad row must not discard the user's other preferences or displace
        // an existing global or app shortcut. The first valid mapping wins.
        for mapping in saved.input_mappings {
            if keys.mappings.len() == Self::MAX_MAPPINGS {
                break;
            }
            let _ = keys.put_mapping(None, mapping);
        }
        keys
    }
}

impl From<Shortcuts> for Saved {
    fn from(keys: Shortcuts) -> Self {
        let mut saved = Saved {
            shortcuts: "twdDufFj".chars().collect(),
            input_mappings: keys.mappings,
            ..Default::default()
        };
        if keys.global_hotkey <= 3 {
            saved.global_hotkey = keys.global_hotkey as u8;
        } else {
            saved.custom_hotkey = Some(keys.global_hotkey);
        }
        for (i, spec) in COMMANDS.iter().enumerate() {
            let key = &keys.bindings[i];
            if let Some(n) = LEGACY.iter().position(|id| *id == spec.id)
                && let Some(k) = key
                && !k.ctrl
                && !k.alt
                && k.key.len() == 1
                && k.key.as_bytes()[0].is_ascii_alphabetic()
            {
                let c = k.key.as_bytes()[0] as char;
                saved.shortcuts[n] = if k.shift { c.to_ascii_uppercase() } else { c };
            } else if *key != spec.default_key() {
                saved.key_bindings.insert(spec.id.to_owned(), key.clone());
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Preferences;

    #[cfg(windows)]
    #[test]
    fn windows_shortcuts_leave_interrupt_and_eof_to_the_terminal() {
        let keys = Shortcuts::default();
        let translated = |key| {
            windows_key(&gpui::KeyDownEvent {
                keystroke: press(key),
                is_held: false,
                prefer_character_input: false,
            })
            .keystroke
        };
        assert!(matches!(
            keys.action(&translated("ctrl-shift-t"), false),
            Some(Action::Tab)
        ));
        assert!(matches!(
            keys.action(&translated("ctrl-alt-shift-d"), false),
            Some(Action::Split(true))
        ));
        assert!(matches!(
            keys.action(&translated("ctrl-,"), false),
            Some(Action::Settings)
        ));
        assert_eq!(keys.label("tab"), "Ctrl+Shift+T");
        for key in ["ctrl-c", "ctrl-d", "ctrl-z", "ctrl-a"] {
            assert_eq!(translated(key), press(key));
        }
    }

    fn press(key: &'static str) -> Keystroke {
        Keystroke::parse(key).unwrap()
    }
    fn index(id: &str) -> usize {
        COMMANDS.iter().position(|spec| spec.id == id).unwrap()
    }
    fn chord(key: &'static str) -> Chord {
        Chord::capture(&press(key)).unwrap()
    }

    #[test]
    fn every_default_and_custom_binding_has_one_dispatch_target() {
        let mut keys = Shortcuts::default();
        assert!(keys.valid());
        for (i, spec) in COMMANDS.iter().enumerate() {
            assert_eq!(i, index(spec.id));
            let replacement = chord("ctrl-alt-cmd-n");
            assert!(keys.conflict(Some(i), &replacement, 0).is_none());
            keys.set(i, Some(replacement));
            let restored: Shortcuts =
                serde_json::from_slice(&serde_json::to_vec(&keys).unwrap()).unwrap();
            assert!(restored.valid(), "{}", spec.id);
            assert_eq!(restored.bindings, keys.bindings, "{}", spec.id);
            let assigned = press("ctrl-alt-cmd-n");
            let lookup = |keys: &Shortcuts, key: &Keystroke| match spec.action {
                Action::Panel(panel) => {
                    let tool = match panel {
                        Panel::EditHistory => Some(Tool::PasteHistory),
                        Panel::More | Panel::Choose => Some(Tool::Global),
                        Panel::Paste => Some(Tool::PasteEdit),
                        _ => None,
                    };
                    keys.panel_action(key, tool)
                }
                _ if spec.local() => keys.settings_action(key),
                _ => keys.action(key, spec.available_on(true)),
            };
            assert!(lookup(&restored, &assigned).is_some(), "{}", spec.id);
            if !spec.default.is_empty() {
                assert!(
                    lookup(&restored, &press(spec.default)).is_none(),
                    "{}",
                    spec.id
                );
            }
            for files in [false, true] {
                assert_eq!(
                    restored.action(&assigned, files).is_some(),
                    spec.available_on(files),
                    "{}",
                    spec.id
                );
            }
            keys.set(i, None);
            assert!(lookup(&keys, &assigned).is_none());
            keys.set(i, spec.default_key());
        }
    }

    #[test]
    fn contexts_reuse_only_disjoint_bindings_and_preserve_older_preferences() {
        let mut keys = Shortcuts::default();
        assert!(matches!(
            keys.action(&press("cmd-enter"), false),
            Some(Action::Maximize)
        ));
        assert!(matches!(
            keys.panel_action(&press("cmd-enter"), Some(Tool::PasteEdit)),
            Some(Action::Panel(Panel::Paste))
        ));
        assert!(matches!(
            keys.panel_action(&press("cmd-e"), None),
            Some(Action::Panel(Panel::Regex))
        ));
        assert!(matches!(
            keys.panel_action(&press("cmd-e"), Some(Tool::PasteHistory)),
            Some(Action::Panel(Panel::EditHistory))
        ));
        assert!(matches!(
            keys.settings_action(&press("cmd-f")),
            Some(Action::Options(OptionCommand::Find))
        ));
        for id in [
            "settings",
            "quit",
            "minimize",
            "debug_mode",
            "close",
            "find",
            "files",
        ] {
            let i = index(id);
            let key = press(COMMANDS[i].default);
            keys.set(i, None);
            assert!(keys.action(&key, false).is_none(), "{id}");
            assert!(keys.action(&key, true).is_none(), "{id}");
        }
        assert!(matches!(
            keys.settings_action(&press("cmd-w")),
            Some(Action::Options(OptionCommand::Close))
        ));
        for blocked in ["cmd-x", "cmd-z", "cmd-shift-z", "cmd-v", "cmd-c", "cmd-a"] {
            assert!(
                keys.conflict(Some(index("rename_tab")), &chord(blocked), 0)
                    .is_some()
            );
        }
        let older: Shortcuts =
            serde_json::from_str(r#"{"key_bindings":{"files":{"key":"e"}}}"#).unwrap();
        assert!(older.valid());
        assert!(matches!(
            older.action(&press("cmd-e"), false),
            Some(Action::Files)
        ));
        assert!(older.panel_action(&press("cmd-e"), None).is_none());
    }

    #[test]
    fn numbered_tabs_support_rebinding_and_releasing_their_defaults() {
        let mut keys = Shortcuts::default();
        for (i, digit) in [
            "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
        ]
        .into_iter()
        .enumerate()
        {
            let slot = COMMANDS
                .iter()
                .position(|spec| matches!(spec.action, Action::Select(n) if n==i))
                .unwrap();
            for files in [false, true] {
                assert!(
                    matches!(keys.action(&press(digit), files), Some(Action::Select(n)) if n == i)
                );
            }
            assert!(keys.mapping_conflict(None, &chord(digit)).is_some());
            keys.set(slot, None);
            assert!(keys.mapping_conflict(None, &chord(digit)).is_none());
        }
        keys.set(index("select_tab_3"), Some(chord("cmd-alt-3")));
        keys.put_mapping(
            None,
            Mapping {
                chord: chord("cmd-3"),
                kind: MappingKind::Text,
                value: "logs".into(),
            },
        )
        .unwrap();
        let loaded: Shortcuts =
            serde_json::from_value(serde_json::to_value(keys).unwrap()).unwrap();
        assert!(loaded.valid());
        for files in [false, true] {
            assert!(loaded.action(&press("cmd-1"), files).is_none());
            assert!(loaded.action(&press("cmd-3"), files).is_none());
            assert!(matches!(
                loaded.action(&press("cmd-alt-3"), files),
                Some(Action::Select(2))
            ));
        }
        assert_eq!(loaded.mapping(&press("cmd-3")).unwrap().value, "logs");
    }

    #[test]
    fn find_follows_the_current_workspace_and_its_binding() {
        let mut keys = Shortcuts::default();
        for files in [true, false] {
            assert!(matches!(
                keys.action(&press("cmd-f"), files),
                Some(Action::Find)
            ));
        }
        keys.set(index("find"), Some(chord("cmd-alt-f")));
        for files in [true, false] {
            assert!(keys.action(&press("cmd-f"), files).is_none());
            assert!(matches!(
                keys.action(&press("cmd-alt-f"), files),
                Some(Action::Find)
            ));
        }
    }

    #[test]
    fn location_shortcut_is_exclusive_to_the_file_page_even_after_rebinding() {
        let mut keys = Shortcuts::default();
        let i = index("edit_location");
        assert!(keys.action(&press("cmd-l"), false).is_none());
        assert!(matches!(
            keys.action(&press("cmd-l"), true),
            Some(Action::EditLocation)
        ));
        assert!(matches!(
            keys.action(&press("cmd-shift-l"), false),
            Some(Action::SelectOutput)
        ));
        keys.set(i, Some(chord("cmd-alt-l")));
        let loaded: Shortcuts =
            serde_json::from_value(serde_json::to_value(keys).unwrap()).unwrap();
        assert!(loaded.action(&press("cmd-l"), true).is_none());
        assert!(loaded.action(&press("cmd-alt-l"), false).is_none());
        assert!(matches!(
            loaded.action(&press("cmd-alt-l"), true),
            Some(Action::EditLocation)
        ));
    }

    #[test]
    fn existing_bindings_take_priority_over_the_new_location_default() {
        let global = chord("cmd-ctrl-alt-l").global().unwrap();
        let legacy: Preferences = serde_json::from_value(serde_json::json!({
            "shortcuts": ["l","w","d","D","u","f","F","j"],
            "custom_hotkey": global
        }))
        .unwrap();
        assert!(legacy.shortcuts.valid());
        assert!(legacy.shortcuts.get(index("edit_location")).is_none());
        assert_eq!(legacy.shortcuts.global_hotkey, global);
        for files in [true, false] {
            assert!(matches!(
                legacy.shortcuts.action(&press("cmd-l"), files),
                Some(Action::Tab)
            ));
        }
        let saved = serde_json::to_value(legacy).unwrap();
        assert_eq!(
            saved["key_bindings"]["edit_location"],
            serde_json::Value::Null
        );
        let reloaded: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(reloaded.shortcuts.global_hotkey, global);
        assert!(reloaded.shortcuts.valid());

        let mapped: Preferences =
            serde_json::from_str(r#"{"key_bindings":{"tmux":{"key":"l"}},"global_hotkey":2}"#)
                .unwrap();
        assert!(mapped.shortcuts.valid());
        assert!(mapped.shortcuts.action(&press("cmd-l"), true).is_none());
        assert!(matches!(
            mapped.shortcuts.action(&press("cmd-l"), false),
            Some(Action::Tmux)
        ));
        assert_eq!(mapped.shortcuts.global_hotkey, 2);
    }

    #[test]
    fn settings_round_trip_old_and_new_bindings_by_id() {
        let mut prefs: Preferences = serde_json::from_str(
            r#"{"shortcuts":["b","w","d","D","u","f","F","j"],"global_hotkey":1}"#,
        )
        .unwrap();
        let keys = &mut prefs.shortcuts;
        assert!(matches!(
            keys.action(&press("cmd-b"), true),
            Some(Action::Tab)
        ));
        assert!(matches!(
            keys.action(&press("cmd-shift-d"), false),
            Some(Action::Split(true))
        ));
        assert!(keys.action(&press("cmd-d"), true).is_none());
        keys.set(index("split_down"), None);
        keys.set(index("search"), Some(chord("cmd-ctrl-alt-7")));
        keys.set(index("broadcast"), Some(chord("cmd-shift-d")));
        keys.set(index("progress"), Some(chord("cmd-f8")));
        let data = serde_json::to_value(&prefs).unwrap();
        assert_eq!(data["shortcuts"][0], "b");
        assert_eq!(data["shortcuts"].as_array().unwrap().len(), 8);
        assert!(data["key_bindings"]["split_down"].is_null());
        let loaded: Preferences = serde_json::from_value(data).unwrap();
        assert_eq!(loaded.shortcuts.bindings, prefs.shortcuts.bindings);
        assert_eq!(loaded.shortcuts.global_hotkey, 1);
        assert!(loaded.shortcuts.valid());
        assert!(matches!(
            loaded.shortcuts.action(&press("cmd-shift-d"), false),
            Some(Action::Broadcast)
        ));
        assert!(matches!(
            loaded.shortcuts.action(&press("cmd-f8"), true),
            Some(Action::Progress)
        ));
        assert!(loaded.shortcuts.action(&press("cmd-j"), false).is_none());
        assert_eq!(
            loaded.shortcuts.hint("progress", "test"),
            if cfg!(windows) {
                "test    Ctrl+Shift+F8"
            } else {
                "test    ⌘F8"
            }
        );
    }

    #[test]
    fn custom_global_shortcuts_remain_readable_by_legacy_versions() {
        let mut prefs = Preferences::default();
        let key = chord("cmd-alt-ctrl-9");
        prefs.shortcuts.global_hotkey = key.global().unwrap();
        let json = serde_json::to_value(&prefs).unwrap();
        assert_eq!(json["global_hotkey"], 0);
        assert_eq!(json["custom_hotkey"], prefs.shortcuts.global_hotkey);
        let mut loaded: Preferences = serde_json::from_value(json).unwrap();
        assert_eq!(
            loaded.shortcuts.global_hotkey,
            prefs.shortcuts.global_hotkey
        );
        loaded.shortcuts.set(index("tab"), Some(key));
        let conflict: Preferences =
            serde_json::from_value(serde_json::to_value(loaded).unwrap()).unwrap();
        assert_eq!(conflict.shortcuts.global_hotkey, 0);
        assert!(conflict.shortcuts.valid());
    }

    #[test]
    fn macos_folded_symbols_and_aliases_share_one_shortcut() {
        for (key, folded) in [
            ("cmd-shift-[", "cmd-{"),
            ("cmd-shift-]", "cmd-}"),
            ("cmd-shift-2", "cmd-@"),
            ("cmd-shift-/", "cmd-?"),
            ("cmd-=", "cmd-+"),
            ("cmd-shift--", "cmd-_"),
        ] {
            assert_eq!(chord(key), chord(folded), "{folded}");
        }
        assert_ne!(chord("cmd-alt-="), chord("cmd-alt-+"));
        assert_ne!(chord("cmd-d"), chord("cmd-shift-d"));
        assert!(chord("cmd-shift-d").matches_query("shift+cmd+d"));
        assert!(chord("cmd-ctrl-b").matches_query("ctrl command b"));
        let keys = Shortcuts::default();
        assert!(matches!(
            keys.action(&press("cmd-+"), false),
            Some(Action::Zoom(1))
        ));
        assert!(matches!(
            keys.action(&press("cmd--"), false),
            Some(Action::Zoom(-1))
        ));
        assert!(matches!(
            keys.action(&press("cmd-shift-up"), false),
            Some(Action::PromptPrev)
        ));
    }

    #[test]
    fn conflicts_cover_menu_clipboard_global_and_already_bound_keys() {
        let mut keys = Shortcuts::default();
        for key in [
            "cmd-,",
            "cmd-q",
            "cmd-alt-i",
            "cmd-c",
            "cmd-v",
            "cmd-a",
            "cmd-1",
            "cmd-9",
            "cmd-space",
            "cmd-alt-s",
            "cmd-shift-g",
            "cmd-}",
        ] {
            assert!(
                keys.conflict(Some(index("tab")), &chord(key), 0).is_some(),
                "{key}"
            );
        }
        for key in ["ctrl-c", "v", "alt-u", "esc", "enter", "cmd-tab"] {
            assert!(Chord::capture(&press(key)).is_none(), "{key}");
        }
        for key in ["cmd-alt-ctrl-t", "cmd-ctrl-9", "cmd-alt-shift-left"] {
            let binding = chord(key);
            let choice = binding.global().unwrap();
            assert!(
                keys.conflict(Some(index("tab")), &binding, choice)
                    .is_some()
            );
            assert!(keys.conflict(None, &binding, choice).is_none());
            keys.set(index("tab"), Some(binding.clone()));
            assert!(keys.conflict(None, &binding, 0).is_some());
        }
    }
}
