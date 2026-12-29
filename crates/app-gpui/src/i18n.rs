//! UI language is global to the app. Only translate labels supplied by OreoTerm,
//! never user input, terminal output, file names or remote messages.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "zh-CN", other)]
    Chinese,
}

static ENGLISH: AtomicBool = AtomicBool::new(false);

impl Language {
    pub fn activate(self) {
        ENGLISH.store(self == Self::English, Ordering::Relaxed);
    }
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

// Keep both format literals visible to rustc for argument validation.
macro_rules! tf {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::english() {
            format!($en $(, $arg)*)
        } else {
            format!($zh $(, $arg)*)
        }
    };
}

pub fn tr(label: &str) -> &str {
    if english() {
        english_label(label)
    } else {
        label
    }
}

pub(crate) fn english_label(label: &str) -> &str {
    match label {
        "显示标签操作菜单" => "Show Tab Actions",
        "将标签左移" => "Move Tab Left",
        "将标签右移" => "Move Tab Right",
        "切换中英文" => "Switch Language",
        "界面跟随系统" => "Use System Appearance",
        "使用浅色界面" => "Use Light Appearance",
        "使用深色界面" => "Use Dark Appearance",
        "界面沿用终端配色" => "Match Terminal Appearance",
        "配置名称与自动匹配" => "Profile Name and Matching",
        "背景图片设置" => "Background Image Settings",
        "编辑界面颜色" => "Edit Interface Colors",
        "编辑终端颜色" => "Edit Terminal Colors",
        "编辑 ANSI 颜色" => "Edit ANSI Colors",
        "切换增强前景对比度" => "Toggle Enhanced Text Contrast",
        "新建终端按键映射" => "New Terminal Input Mapping",
        "切换仅显示已修改快捷键" => "Toggle Modified Shortcuts Only",
        "增加背景透明度" => "Increase Background Transparency",
        "降低背景透明度" => "Decrease Background Transparency",
        "切换紧凑布局" => "Toggle Compact Layout",
        "显示或隐藏主机" => "Show or Hide Host",
        "显示或隐藏工作目录" => "Show or Hide Working Directory",
        "显示或隐藏命令状态" => "Show or Hide Command Status",
        "显示或隐藏字号与编码" => "Show or Hide Font Size and Encoding",
        "显示或隐藏 CPU" => "Show or Hide CPU",
        "显示或隐藏内存" => "Show or Hide Memory",
        "显示或隐藏系统盘" => "Show or Hide System Disk",
        "显示或隐藏交换空间" => "Show or Hide Swap",
        "显示或隐藏网络接收" => "Show or Hide Network Download",
        "显示或隐藏网络发送" => "Show or Hide Network Upload",
        "资源样式设为趋势图" => "Show Metrics as Trends",
        "资源样式设为用量条" => "Show Metrics as Meters",
        "资源样式设为纯数值" => "Show Metrics as Values",
        "系统盘显示占用百分比" => "Show Disk Usage Percentage",
        "系统盘显示可用容量" => "Show Free Disk Space",
        "系统盘显示已用和可用容量" => "Show Used and Free Disk Space",
        "恢复状态栏默认设置" => "Reset Status Bar",
        "MCP 配置" => "MCP Configuration",
        "打开 MCP 配置向导" => "Open MCP Setup Guide",
        "向导上一步" => "Previous Guide Step",
        "向导下一步或完成" => "Next Guide Step or Finish",
        "退出 MCP 配置向导" => "Exit MCP Setup Guide",
        "预览 Codex 配置变更" => "Preview Codex Configuration Changes",
        "预览 Antigravity 配置变更" => "Preview Antigravity Configuration Changes",
        "查看通用 JSON 配置" => "Show Generic JSON Configuration",
        "查看 VS Code 配置" => "Show VS Code Configuration",
        "查看 Codex TOML 配置" => "Show Codex TOML Configuration",
        "查看手动配置路径" => "Show Manual Configuration Path",
        "查看 HTTP 配置" => "Show HTTP Configuration",
        "返回手动配置" => "Return to Manual Configuration",
        "复制所选配置、路径或 URL" => "Copy Selected Configuration, Path or URL",
        "停止本机 HTTP 服务" => "Stop Local HTTP Service",
        "应用与窗口" => "Application & Windows",
        "最小化" => "Minimize",
        "缩放窗口" => "Zoom Window",
        "切换全屏" => "Toggle Full Screen",
        "显示全部标签" => "Show All Tabs",
        "关闭整个标签…" => "Close Entire Tab…",
        "文本编辑 · 额外快捷键" => "Text Editing · Additional Shortcuts",
        "撤销" => "Undo",
        "重做" => "Redo",
        "剪切" => "Cut",
        "粘贴" => "Paste",
        "全选" => "Select All",
        "终端历史与状态" => "Terminal History & Status",
        "滚动到顶部" => "Scroll to Top",
        "回到底部" => "Scroll to Bottom",
        "向上翻页" => "Page Up",
        "向下翻页" => "Page Down",
        "资源详情" => "Resource Details",
        "切换状态栏读数" => "Toggle Status Bar Values",
        "终端消息…" => "Terminal Message…",
        "查找与历史面板" => "Search & History Panels",
        "正则表达式" => "Regular Expression",
        "区分大小写" => "Match Case",
        "上一个匹配项" => "Previous Match",
        "下一个匹配项" => "Next Match",
        "关闭查找或历史面板" => "Close Search or History",
        "加载更多搜索结果" => "Load More Search Results",
        "使用所选结果" => "Use Selected Result",
        "编辑所选粘贴记录" => "Edit Selected Paste",
        "粘贴编辑后的内容" => "Paste Edited Text",
        "设置导航" => "Settings Navigation",
        "配色" => "Colors",
        "键盘快捷键…" => "Keyboard Shortcuts…",
        "MCP 设置" => "MCP Settings",
        "终端按键映射" => "Terminal Input Mappings",
        "查找当前设置或快捷键" => "Find Settings or Shortcuts",
        "搜索所有设置" => "Search All Settings",
        "关闭设置" => "Close Settings",
        "配置与外观调整" => "Profiles & Appearance Controls",
        "上一个配置" => "Previous Profile",
        "下一个配置" => "Next Profile",
        "上一套配色" => "Previous Color Scheme",
        "下一套配色" => "Next Color Scheme",
        "删除当前配置…" => "Delete Current Profile…",
        "设为新标签默认配置" => "Set Default for New Tabs",
        "设为 SSH 默认配置" => "Set Default for SSH",
        "选择主字体…" => "Choose Primary Font…",
        "选择备用字体…" => "Choose Alternate Font…",
        "新建配置" => "New Profile",
        "撤销删除配置" => "Undo Delete Profile",
        "固定或取消固定配置" => "Toggle Pinned Profile",
        "增加回滚行数" => "Increase Scrollback",
        "减少回滚行数" => "Decrease Scrollback",
        "切换光标样式" => "Cycle Cursor Style",
        "切换光标闪烁" => "Toggle Cursor Blink",
        "切换 ANSI 背景不透明" => "Toggle Opaque ANSI Backgrounds",
        "切换磨砂背景" => "Toggle Background Blur",
        "增强磨砂" => "Increase Blur",
        "减弱磨砂" => "Decrease Blur",
        "选择背景图片…" => "Choose Background Image…",
        "移除背景图片" => "Remove Background Image",
        "切换背景图片适应方式" => "Cycle Image Fit",
        "提高图片不透明度" => "Increase Image Opacity",
        "降低图片不透明度" => "Decrease Image Opacity",
        "切换会话恢复" => "Toggle Session Restoration",
        "切换未知任务关闭确认" => "Toggle Unknown Job Confirmation",
        "将 SSH 侧栏移到左侧" => "Move SSH Sidebar Left",
        "将 SSH 侧栏移到右侧" => "Move SSH Sidebar Right",
        "连接管理" => "Connections",
        "连接当前地址" => "Connect to Entered Address",
        "更换连接…" => "Change Connection…",
        "断开连接" => "Disconnect",
        "重试失败的连接或目录" => "Retry Failed Connection or Folder",
        "编辑失败的连接或目录" => "Edit Failed Connection or Folder",
        "取消待恢复的传输" => "Cancel Pending Transfer Recovery",
        "打开挂载卷…" => "Open Mounted Folder…",
        "打开 Cryptomator 保险库…" => "Open Cryptomator Vault…",
        "移除所选最近连接" => "Remove Selected Recent Connection",
        "清空最近连接…" => "Clear Recent Connections…",
        "目录浏览" => "Folder Navigation",
        "上级目录" => "Enclosing Folder",
        "根目录" => "Root Folder",
        "在终端中打开" => "Open in Terminal",
        "打开所选文件或目录" => "Open Selected File or Folder",
        "打开所在目录" => "Open Containing Folder",
        "按筛选条件搜索子目录" => "Search Subfolders Using Current Filter",
        "清除筛选并返回目录" => "Clear Filter and Return to Folder",
        "按名称排序" => "Sort by Name",
        "按大小排序" => "Sort by Size",
        "按权限排序" => "Sort by Permissions",
        "按修改时间排序" => "Sort by Modification Time",
        "选择所有文件" => "Select All Files",
        "取消文件选择" => "Deselect Files",
        "更多文件操作" => "More File Actions",
        "显示文件快捷菜单" => "Show File Context Menu",
        "文件操作" => "File Actions",
        "新建文件夹…" => "New Folder…",
        "新建空文件…" => "New Empty File…",
        "重命名或移动所选项…" => "Rename or Move Selection…",
        "删除所选项…" => "Delete Selection…",
        "修改权限…" => "Change Permissions…",
        "在编辑器打开当前目录" => "Edit Current Folder",
        "在编辑器打开所选项…" => "Open Selection in Editor…",
        "快速查看" => "Quick Look",
        "预览文件开头" => "Preview File Contents",
        "服务端复制…" => "Copy on Server…",
        "复制到其他标签" => "Copy to Other Tab",
        "粘贴到当前目录" => "Paste in Current Folder",
        "S3 对象属性与版本…" => "S3 Object Properties and Versions…",
        "复制 S3 限时下载链接…" => "Copy Temporary S3 Download Link…",
        "远端配额…" => "Remote Quota…",
        "上传…" => "Upload…",
        "下载所选项" => "Download Selection",
        "另存为或下载到…" => "Save As or Download To…",
        "设置默认下载目录…" => "Set Download Folder…",
        "同步目录…" => "Synchronize Folder…",
        "传输设置…" => "Transfer Settings…",
        "新建书签…" => "New Bookmark…",
        "新建 SFTP 书签…" => "New SFTP Bookmark…",
        "新建 FTP / FTPS 书签…" => "New FTP / FTPS Bookmark…",
        "新建 S3 书签…" => "New S3 Bookmark…",
        "搜索书签" => "Find Bookmarks",
        "清除书签搜索" => "Clear Bookmark Search",
        "显示全部书签" => "Show All Bookmarks",
        "显示 SFTP 书签" => "Show SFTP Bookmarks",
        "显示 FTP / FTPS 书签" => "Show FTP / FTPS Bookmarks",
        "显示 S3 书签" => "Show S3 Bookmarks",
        "显示 SSH Config" => "Show SSH Config",
        "连接所选书签或主机" => "Connect to Selected Bookmark or Host",
        "编辑所选书签…" => "Edit Selected Bookmark…",
        "删除所选书签…" => "Delete Selected Bookmark…",
        "收藏所选 SSH 别名…" => "Save Selected SSH Alias…",
        "导入书签…" => "Import Bookmarks…",
        "导出书签…" => "Export Bookmarks…",
        "新建书签分组…" => "New Bookmark Group…",
        "重命名书签分组…" => "Rename Bookmark Group…",
        "删除书签分组…" => "Delete Bookmark Group…",
        "上一个书签分组" => "Previous Bookmark Group",
        "下一个书签分组" => "Next Bookmark Group",
        "打开已挂载的目录…" => "Open a Mounted Folder in Editor…",
        "回传已挂载的目录…" => "Flush Mounted Folder…",
        "卸载目录…" => "Unmount Folder…",
        "停止文件监听…" => "Stop Watching File…",
        "显示传输任务" => "Show Transfers",
        "显示挂载活动" => "Show Mount Activity",
        "收起或展开传输进度" => "Collapse or Expand Transfer Progress",
        "上一个传输任务" => "Previous Transfer",
        "下一个传输任务" => "Next Transfer",
        "暂停或继续传输" => "Pause or Resume Transfer",
        "取消传输…" => "Cancel Transfer…",
        "重试传输…" => "Retry Transfer…",
        "在 Finder 中显示下载项" => "Show Download in Finder",
        "移除失败记录" => "Dismiss Failed Transfer",
        "SSH 主机" => "SSH Hosts",
        "搜索主机" => "Search Hosts",
        "清除主机筛选" => "Clear Host Filter",
        "刷新主机列表" => "Refresh Host List",
        "管理主机书签" => "Manage Host Bookmarks",
        "选择上一台主机" => "Select Previous Host",
        "选择下一台主机" => "Select Next Host",
        "通过 SSH 打开所选主机" => "Open Selected Host via SSH",
        "通过 SFTP 打开所选主机" => "Open Selected Host via SFTP",
        "在所选主机打开 tmux" => "Open tmux on Selected Host",
        "会话操作面板" => "Session Panel",
        "上一工作区或广播目标" => "Previous Workspace or Broadcast Target",
        "下一工作区或广播目标" => "Next Workspace or Broadcast Target",
        "勾选或取消勾选广播目标" => "Toggle Broadcast Target",
        "保存当前布局" => "Save Current Layout",
        "打开指定工作区" => "Open Named Workspace",
        "删除指定工作区…" => "Delete Named Workspace…",
        "提交当前会话操作" => "Submit Session Action",
        "关闭会话操作面板" => "Dismiss Session Panel",
        "调试与日志" => "Debugging and Logs",
        "展开或收起调试监控" => "Show or Hide Debug Monitor",
        "切换连续测帧" => "Toggle Continuous Frame Sampling",
        "显示全部日志" => "Show All Logs",
        "显示 INFO 及以上日志" => "Show INFO and Higher",
        "显示 WARN 及以上日志" => "Show WARN and Higher",
        "仅显示错误日志" => "Show Errors Only",
        "切换 TRACE 日志" => "Toggle TRACE Logging",
        "搜索日志" => "Search Logs",
        "清除日志搜索" => "Clear Log Search",
        "反转日志顺序" => "Reverse Log Order",
        "暂停或继续日志更新" => "Pause or Resume Log Updates",
        "选择上一条日志" => "Select Previous Log Entry",
        "选择下一条日志" => "Select Next Log Entry",
        "复制当前筛选的日志" => "Copy Filtered Logs",
        "清空日志" => "Clear Logs",
        "复制所选日志" => "Copy Selected Log Entry",
        "关闭日志详情" => "Close Log Details",
        "全局呼出窗口" => "Show or hide OreoTerm",
        "会话" => "Session",
        "命名工作区…" => "Named Workspaces…",
        "批量命令广播…" => "Broadcast Command…",
        "SSH 与 tmux…" => "SSH and tmux…",
        "记住 SSH 密码（可选）" => "Remember SSH password (optional)",
        "填写后存入系统钥匙串" => "Save in Keychain if provided",
        "留空保留原密码" => "Leave blank to keep password",
        "钥匙串密码" => "Keychain",
        "SSH 认证" => "SSH auth",
        "自动" => "Auto",
        "仅密钥 / 证书" => "Key / certificate only",
        "使用 SSH 配置或 SSH Agent" => "Use SSH config or SSH agent",
        "主机可填 ~/.ssh/config 中的别名" => "Host accepts a ~/.ssh/config alias",
        "保存时将移除已记住的密码" => "Saving removes the saved password",
        "认证方式请填 auto 或 key，key 仅适用于 SSH / SFTP" => {
            "Use auto or key for auth. Only SSH / SFTP supports key."
        }
        "仅密钥 / 证书模式请留空密码" => {
            "Leave password blank for key / certificate only"
        }
        "密钥或证书认证失败，请检查主机别名、用户名和 SSH 配置。需要额外验证时请选择自动。" => {
            "Key or certificate failed. Check the host alias, username and SSH config. Use Auto for additional authentication."
        }
        "已记住 SSH 密码" => "SSH password saved",
        "按当前筛选导出 JSON 或 CSV" => "Export filtered bookmarks as JSON or CSV",
        "保留或更新" => "Keep or update",
        "保存时忘记" => "Forget on save",
        "主机、端口或用户已改变，请重新输入密码或选择忘记。" => {
            "Target changed. Enter a new password or choose Forget."
        }
        "密码不能包含换行或空字符" => "Passwords cannot contain line breaks or NUL",
        "自定义状态栏…" => "Customize Status Bar…",
        "状态栏" => "Status Bar",
        "资源样式" => "Metric style",
        "趋势图" => "Trends",
        "用量条" => "Meters",
        "纯数值" => "Values",
        "状态栏高度" => "Bar height",
        "标准" => "Standard",
        "紧凑" => "Compact",
        "会话信息" => "Session details",
        "工作目录" => "Directory",
        "命令状态" => "Command status",
        "系统资源" => "System resources",
        "系统盘" => "Root disk",
        "交换空间" => "Swap",
        "网络接收" => "Receive",
        "网络发送" => "Send",
        "系统盘显示" => "Root disk display",
        "占用百分比" => "Used percentage",
        "可用容量" => "Available space",
        "已用 / 可用" => "Used / Available",
        "资源跟随当前主机。将鼠标悬停在数值或 +N 上可查看详情。" => {
            "Metrics follow the active host. Hover over a value or +N for details."
        }
        "FTP 不加密，用户名、密码和文件均明文传输。建议使用 FTPS。" => {
            "FTP exposes logins and files in plain text. Prefer FTPS."
        }
        "隐式 FTPS · 从连接开始使用 TLS，校验证书。默认端口 990。" => {
            "Implicit FTPS · Verified TLS on connect · Port 990 by default."
        }
        "显式 FTPS · 登录前要求 TLS，校验证书。默认端口 21。" => {
            "Explicit FTPS · Verified TLS before login · Port 21 by default."
        }
        "FTP 连接失败，请检查地址、端口、账号密码和目录权限。" => {
            "FTP failed. Check the address, port, credentials and directory permissions."
        }
        "FTPS 连接失败，请检查 TLS 模式、证书、端口和账号密码。未尝试明文连接。" => {
            "FTPS failed. Check TLS mode, certificate, port and credentials. No fallback to plain FTP."
        }
        "请单独填写主机名和 FTP 用户名，端口不要写在主机名中。" => {
            "Enter a host and an FTP username. Use the separate port field."
        }
        "新建 FTP 连接" => "New FTP Connection",
        "明文 FTP" => "Plain FTP",
        "显式 FTPS" => "Explicit FTPS",
        "隐式 FTPS" => "Implicit FTPS",
        "编辑 FTP 书签" => "Edit FTP Bookmark",
        "FTP 用户名（必填）" => "FTP user (required)",
        "通过 rclone 连接，密码仅在连接时输入。" => {
            "Uses rclone. Password requested at connection time."
        }
        "请填写 ftp://用户@主机 或 ftps://用户@主机，密码在连接时输入。" => {
            "Use ftp://user@host or ftps://user@host. Enter the password when prompted."
        }
        "+ 新建 FTP 书签" => "+ New FTP Bookmark",
        "暂无 FTP 书签。点击「+ 新建」添加 FTP 或 FTPS 连接。" => {
            "No FTP bookmarks. Use + New to add an FTP or FTPS connection."
        }
        "在上方输入 SFTP、FTP、FTPS 或 S3 地址，也可以从书签选择主机。" => {
            "Enter an SFTP, FTP, FTPS or S3 address above or open a bookmark."
        }
        "设置…" => "Settings…",
        "调试模式" => "Debug Mode",
        "退出 OreoTerm" => "Quit OreoTerm",
        "重命名标签" => "Rename Tab",
        "移到独立窗口" => "Move to New Window",
        "关闭标签" => "Close Tab",
        "分屏已放大" => "Pane maximized",
        "双击改名，右键查看更多操作" => {
            "Double-click to rename, right-click for more actions"
        }
        "新建标签" => "New Tab",
        "关闭分屏或标签" => "Close Pane or Tab",
        "左右分屏" => "Split Left / Right",
        "上下分屏" => "Split Top / Bottom",
        "切换透明背景" => "Toggle Transparency",
        "终端内查找" => "Find in Terminal",
        "切换文件传输" => "Toggle File Transfer",
        "显示或隐藏传输进度" => "Toggle Transfer Progress",
        "OreoTerm 设置" => "OreoTerm Settings",
        "请按组合键…" => "Press shortcut…",
        "系统" => "System",
        "标签与窗口" => "Tabs and windows",
        "分屏与外观" => "Panes and appearance",
        "查找与编辑" => "Search and editing",
        "连接与传输" => "Connections and transfers",
        "标签定位" => "Tab selection",
        "切换到第 1 个标签" => "Switch to tab 1",
        "切换到第 2 个标签" => "Switch to tab 2",
        "切换到第 3 个标签" => "Switch to tab 3",
        "切换到第 4 个标签" => "Switch to tab 4",
        "切换到第 5 个标签" => "Switch to tab 5",
        "切换到第 6 个标签" => "Switch to tab 6",
        "切换到第 7 个标签" => "Switch to tab 7",
        "切换到第 8 个标签" => "Switch to tab 8",
        "切换到第 9 个标签" => "Switch to tab 9",
        "上一个标签" => "Previous tab",
        "下一个标签" => "Next tab",
        "上一个分屏" => "Previous pane",
        "下一个分屏" => "Next pane",
        "放大或还原分屏" => "Zoom or restore pane",
        "增大字号" => "Increase font size",
        "减小字号" => "Decrease font size",
        "重置字号" => "Reset font size",
        "目录历史" => "Directory history",
        "单词补全" => "Complete word",
        "粘贴前编辑" => "Edit before pasting",
        "上一个提示符" => "Previous prompt",
        "下一个提示符" => "Next prompt",
        "选择命令输出" => "Select command output",
        "清屏" => "Clear screen",
        "连接书签" => "Connection bookmarks",
        "编辑地址栏" => "Edit address bar",
        "SSH 侧栏" => "SSH sidebar",
        "打开远端目录" => "Open remote directory",
        "Shell 集成" => "Shell integration",
        "选择背景图" => "Choose a Background Image",
        "请选择 PNG、JPEG、WebP 或 GIF 图片" => "Choose a PNG, JPEG, WebP, or GIF image.",
        "开启" => "On",
        "关闭" => "Close",
        "选择图片…" => "Choose Image…",
        "删除书签" => "Delete bookmark",
        "确认删除" => "Confirm deletion",
        "已删除书签" => "Bookmark deleted",
        "删除" => "Delete",
        "当前标签配置" => "Tab profile",
        "配置名称" => "Profile name",
        "配置名" => "Name",
        "自动匹配主机" => "Match hosts",
        "例: prod*, *.internal" => "e.g. prod*, *.internal",
        "自动匹配路径" => "Match paths",
        "例: ~/work, /srv/app" => "e.g. ~/work, /srv/app",
        "背景透明度" => "Background transparency",
        "原生磨砂 · 混合强度" => "Native blur strength",
        "配色方案" => "Color scheme",
        "保持 ANSI 底色不透明" => "Keep ANSI backgrounds opaque",
        "背景图片" => "Background image",
        "移除" => "Remove",
        "图片布局与不透明度" => "Image fit and opacity",
        "终端字体" => "Terminal font",
        "非 ASCII 字体" => "Non-ASCII font",
        "字号" => "Font size",
        "重置" => "Reset",
        "回滚行数" => "Scrollback",
        "光标样式" => "Cursor style",
        "闪烁" => "Blink",
        "常亮" => "Steady",
        "当前分屏" => "Active pane",
        "还原" => "Restore",
        "放大" => "Zoom",
        "恢复终端会话与窗口布局" => "Restore sessions and window layout",
        "启用后，退出应用会保留后台终端进程和最近输出，最长 24 小时。关闭单个分屏仍会结束它的进程。" => {
            "Keep terminal processes and recent output for up to 24 hours after quitting. Closing a pane ends its process."
        }
        "开启后在窗口右上角显示 CPU、内存、FPS 等性能指标，并可点击下拉展开实时日志（快捷键 ⌥⌘I）。" => {
            "Show CPU, memory, and FPS in the top right. Click for live logs or press ⌥⌘I to toggle debug mode."
        }
        "终端工具" => "Tools",
        "全局搜索" => "Search All",
        "历史" => "History",
        "目录" => "Folders",
        "补全" => "Complete",
        "粘贴历史" => "Paste History",
        "复制模式" => "Copy Mode",
        "输入字体名筛选… (Esc 返回)" => "Filter fonts… (Esc to go back)",
        "仅等宽" => "Monospaced",
        "全部字体" => "All Fonts",
        "配置与外观" => "Appearance",
        "字体与光标" => "Text & Cursor",
        "未开启" => "Off",
        "待请求" => "Ready",
        "活跃" => "Active",
        "空闲" => "Idle",
        "打开 MCP 设置" => "Open MCP settings",
        "未检测到支持的 CLI，请使用下方手动配置。" => {
            "CLI unavailable or unsupported. Use manual setup below."
        }
        "已有其他 oreoterm 配置或配置无法解析，已停止操作。" => {
            "Conflicting oreoterm entry or invalid configuration. No changes made."
        }
        "配置或 CLI 已变化，请重新检测。" => {
            "Configuration or CLI changed. Check again."
        }
        "已移除，请重载客户端。" => "Removed. Reload the client.",
        "已配置。请重载客户端，在向导中验证连接。" => {
            "Configured. Reload the client and verify the connection in the guide."
        }
        "已配置" => "Configured",
        "等待确认" => "Awaiting confirmation",
        "配置文件" => "Config file",
        "启动命令" => "Command",
        "保留配置" => "Keep setup",
        "无需手动合并。下一步只授权测试分屏。" => {
            "No manual merge needed. Share only a test pane in the next step."
        }
        "手动配置" => "Manual setup",
        "一键配置" => "Quick setup",
        "正在处理客户端配置…" => "Checking client configuration…",
        "确认移除" => "Confirm removal",
        "确认写入" => "Confirm installation",
        "当前用户" => "Current user",
        "不会自动共享分屏。" => "Panes stay private by default.",
        "配置向导" => "Setup guide",
        "退出向导" => "Exit guide",
        "配置客户端" => "Configure client",
        "授权分屏" => "Share a pane",
        "验证连接" => "Verify connection",
        "下一步" => "Next",
        "上一步" => "Back",
        "完成配置" => "Finish setup",
        "复制验证提示" => "Copy test prompt",
        "在 Codex 的 config.toml 中合并 oreoterm 配置段。" => {
            "Merge the oreoterm section into your Codex config.toml."
        }
        "将 oreoterm 添加到 VS Code 的 mcp.json 的 servers 对象。" => {
            "Add oreoterm under servers in VS Code’s mcp.json."
        }
        "将 oreoterm 添加到客户端的 mcpServers 对象。" => {
            "Add oreoterm under mcpServers in your client."
        }
        "在客户端中新建 stdio 服务，再填写上方三个字段。" => {
            "Add a stdio server in your client using the three fields above."
        }
        "在本机客户端中添加 URL 和 Bearer 令牌，令牌请单独填写。" => {
            "Enter the URL and Bearer token separately in your local client."
        }
        "建议先选一个不含敏感信息的分屏并设为「只读」。验证连接无需读写权限。" => {
            "Start with a pane free of sensitive data. Read-only access is enough to verify setup."
        }
        "请返回第一步开启 HTTP 服务。" => "Go back to step 1 to start HTTP.",
        "请先授权一个分屏。" => "Share a pane to continue.",
        "请仅调用 OreoTerm 的 list_sessions 列出已共享分屏，不读取屏幕，不发送输入。" => {
            "Only call OreoTerm list_sessions to list shared panes. Do not read screens or send input."
        }
        "在已配置的客户端中发送下方提示，收到新请求后此页自动更新。" => {
            "Send the prompt below in your configured client. This page updates when a new request arrives."
        }
        "若一直等待，请核对本次启动的 URL 和令牌。" => {
            "If still waiting, check that your URL and token are current."
        }
        "若一直等待，请检查命令路径与 --mcp 参数并重新加载服务。" => {
            "If still waiting, check the command path and --mcp argument, then reload the server."
        }
        "终端共享" => "Terminal sharing",
        "停止 HTTP" => "Stop HTTP",
        "客户端配置" => "Client configuration",
        "复制配置" => "Copy config",
        "手动填写" => "Manual",
        "名称填 oreoterm，命令填复制的路径，参数单独填 --mcp。" => {
            "Name it oreoterm. Use the copied path as the command and --mcp as a separate argument."
        }
        "将片段合并到客户端配置，保留已有服务。保存并重新加载客户端。" => {
            "Merge the snippet into your client configuration. Keep existing servers, save and reload."
        }
        "通用 JSON" => "Generic JSON",
        "复制路径" => "Copy path",
        "点击复制客户端配置。手动配置时，命令填可执行文件路径，参数填 --mcp。" => {
            "Click to copy a configuration. For manual setup, use the executable path as the command and --mcp as its argument."
        }
        "复制 URL" => "Copy URL",
        "复制令牌" => "Copy token",
        "停止服务" => "Stop server",
        "开启本机服务" => "Start local server",
        "仅限本机。请求头使用 Authorization: Bearer <令牌>。每次开启都会更换地址和令牌。" => {
            "Local only. Send Authorization: Bearer <token>. Each start issues a fresh URL and token."
        }
        "选择允许 AI 访问的终端分屏" => "Choose which terminal panes AI can access",
        "共享后，本机同一用户的程序可以读取屏幕和回滚记录，包括共享前的内容。" => {
            "Apps running as your local user can read the screen and scrollback, including earlier output."
        }
        "读写允许直接执行命令，包括在 SSH 会话中。请仅共享可信分屏。" => {
            "Write access allows commands to run directly, including over SSH. Share trusted panes only."
        }
        "不共享" => "Off",
        "只读" => "Read only",
        "读写" => "Read & write",
        "没有运行中的终端会话" => "No running terminal sessions",
        "仅本次共享。关闭分屏或退出应用后，需重新授权。" => {
            "Sharing ends when you close the pane or quit OreoTerm."
        }
        "分屏与会话" => "Panes & Sessions",
        "快捷键" => "Shortcuts",
        "组合键" => "Shortcut",
        "输入字体名称搜索，按 Esc 返回。" => {
            "Type a font name to filter. Esc goes back."
        }
        "更改自动保存，立即生效。" => "Changes are saved and applied automatically.",
        "恢复默认" => "Restore Defaults",
        "请先连接或进入 SSH 终端" => "Connect to an SSH session first.",
        "SSH 默认用户" => "SSH default user",
        "SSH 默认端口" => "SSH default port",
        "远端主目录" => "Remote home directory",
        "确认 SSH 拖拽上传目标" => "Confirm SSH upload destination",
        "取消" => "Cancel",
        "上传" => "Upload",
        "下载临时副本" => "Download temporary copy",
        "跨连接复制" => "Copy between connections",
        "没有更早的提示符" => "No earlier prompt",
        "没有更晚的提示符" => "No later prompt",
        "当前尚无可用的命令输出标记" => "No command output markers yet",
        "请先从 SFTP 标签打开或手动运行 SSH" => {
            "Open an SSH session from SFTP or run ssh first."
        }
        "已退出" => "Exited",
        "目录联动" => "Link Folder",
        "当前目录" => "Open Folder",
        "传输进度" => "Transfers",
        "返回终端" => "Terminal",
        "文件传输" => "File Transfer",
        "正则无效" => "Invalid regex",
        "hjkl 移动 · w/b/e 词 · v/V/Ctrl+V 选择 · / 搜索 · y 复制 · Esc 退出" => {
            "hjkl Move · w/b/e Word · v/V/Ctrl+V Select · / Find · y Copy · Esc Exit"
        }
        "新建" => "New",
        "分屏" => "Split",
        "查找" => "Find",
        "透明" => "Opacity",
        "Shell 已退出" => "Shell exited",
        "当前分屏已放大 · ⌘↵ 还原" => "Pane zoomed · ⌘↵ Restore",
        "运行中" => "Running",
        "确认当前是空白 zsh / bash 提示符，按 ↵ 插入脚本，再按 ↵ 执行" => {
            "At an empty zsh or bash prompt, press ↵ to insert the script, then ↵ to run it."
        }
        "全部终端" => "All Terminals",
        "↑↓ 选择 · ↵ 填入" => "↑↓ Select · ↵ Insert",
        "命令历史" => "Command History",
        "历史目录 (↵ 填入 cd 命令)" => "Directory History (↵ inserts cd)",
        "自动补全" => "Autocomplete",
        "粘贴历史 (⌘E 编辑后粘贴)" => "Paste History (⌘E to edit)",
        "编辑后粘贴 (⌘↵ 粘贴 · Esc 取消)" => {
            "Edit Before Pasting (⌘↵ paste · Esc cancel)"
        }
        "启用当前 Shell 的目录与命令标记" => {
            "Enable directory and command markers for this shell"
        }
        "粘贴到终端 (⌘↵)" => "Paste into Terminal (⌘↵)",
        "输入关键词，搜索所有标签和分屏" => "Search across all tabs and panes",
        "正在搜索…" => "Searching…",
        "没有匹配项" => "No matches",
        "编辑" => "Edit",
        "已复制选区到剪贴板" => "Selection copied",
        "会话已在其他窗口打开" => "This session is open in another window",
        "已完成" => "Completed",
        "传输中" => "Transferring",
        "失败" => "Failed",
        "已取消" => "Cancelled",
        "等待中" => "Queued",
        "已暂停" => "Paused",
        "↑ 上传" => "↑ Upload",
        "↓ 下载" => "↓ Download",
        "下载" => "Download",
        "复制" => "Copy",
        "同步" => "Sync",
        "继续" => "Resume",
        "暂停" => "Pause",
        "尚无按需下载/回传记录。挂载目录后，仅在打开具体文件时触发按需下载。" => {
            "No activity yet. Files in mounted folders download when you open them."
        }
        "按需下载" => "On demand",
        "待回传" => "Pending",
        "自动回传" => "Uploaded",
        "回传失败" => "Upload failed",
        "展开" => "Expand",
        "收起" => "Collapse",
        "隐藏" => "Hide",
        "所有标签的上传和下载会显示在这里" => {
            "Uploads and downloads from all tabs appear here"
        }
        "搜索日志…" => "Search logs…",
        "Debug 监控与日志" => "Debug & Logs",
        "连续测帧" => "Continuous",
        "按需渲染" => "On Demand",
        "关闭 Debug" => "Exit Debug",
        "内存" => "Memory",
        "运行态" => "Runtime",
        "TRACE 开" => "TRACE on",
        "TRACE 关" => "TRACE off",
        "新→旧" => "Newest",
        "旧→新" => "Oldest",
        "已复制" => "Copied",
        "清空" => "Clear",
        "暂无匹配的日志记录" => "No matching log entries",
        "复制此条" => "Copy Entry",
        "已打开，保存即自动回传" => "Open · Upload on save",
        "远端有冲突，已跳过自动覆盖" => "Remote file changed. Upload skipped.",
        "当前协议不支持远端 SSH 终端" => "This protocol does not support SSH terminals",
        "输入 sftp://user@host/path、s3://bucket 或 s3+http://host:9000..." => {
            "Enter sftp://user@host/path, s3://bucket or s3+http://host:9000..."
        }
        "⌕  过滤 · 回车递归 · re: 正则" => "⌕ Filter · ↵ recursive · re: regex",
        "选择书签或输入 SFTP、FTP、FTPS 或 S3 地址连接" => {
            "Choose a bookmark or enter an SFTP, FTP, FTPS or S3 address."
        }
        "等待认证" => "Awaiting authentication",
        "连接中…" => "Connecting…",
        "新连接" => "New Connection",
        "输入 SSH 密码..." => "Enter SSH password…",
        "输入私钥口令..." => "Enter private key passphrase…",
        "请输入目标主机或 sftp:// / s3:// URI" => "Enter a host, sftp:// or s3:// URI",
        "URI 缺少主机名" => "Missing host in URI",
        "请先连接服务器后再拖入上传" => "Connect to a server before dropping files.",
        "POSIX path of (choose file with prompt \"选择要上传的文件\")" => {
            "POSIX path of (choose file with prompt \"Choose a file to upload\")"
        }
        "上传完成" => "Upload complete",
        "POSIX path of (choose file with prompt \"选择 Cyberduck .duck 书签文件\")" => {
            "POSIX path of (choose file with prompt \"Choose a Cyberduck .duck bookmark\")"
        }
        "预览已加载" => "Preview loaded",
        "SHA-256 计算完成" => "SHA-256 calculated",
        "解压完成" => "Extraction complete",
        "远端文件系统配额" => "Remote Storage Quota",
        "服务端未返回磁盘配额信息" => "Server did not return quota information.",
        "正在回传并卸载按需挂载目录..." => "Uploading changes and unmounting…",
        "已卸载按需挂载目录" => "Folder unmounted",
        "左侧" => "Left",
        "右侧" => "Right",
        "分组" => "Group",
        "未分组" => "Ungrouped",
        "分组名称" => "Group name",
        "所有分组" => "All groups",
        "+ 分组" => "+ Group",
        "重命名" => "Rename",
        "无法读取分组" => "Could not load groups",
        "删除分组？书签将移入「未分组」。" => {
            "Delete group? Bookmarks will move to Ungrouped."
        }
        "分组操作失败，请使用不重复的 1–32 字符名称" => {
            "Could not update group. Use a unique name of 1–32 characters."
        }
        "关闭 SSH 侧栏 · ⌥⌘S" => "Close SSH sidebar · ⌥⌘S",
        "添加第一台主机" => "Add your first host",
        "一个书签可用于 SSH 和 SFTP。也可以在 ~/.ssh/config 添加别名后刷新。" => {
            "Use one bookmark for SSH and SFTP. Or add an alias in ~/.ssh/config and refresh."
        }
        "新建主机书签" => "Add host bookmark",
        "双击打开 SSH" => "Double-click to open SSH",
        "双击打开 SFTP" => "Double-click to open SFTP",
        "管理连接" => "Manage",
        "书签" => "Bookmarks",
        "连接中..." => "Connecting…",
        "重新连接" => "Reconnect",
        "前往目录" => "Go to Folder",
        "路径" => "Path",
        "连接" => "Connect",
        "断开" => "Disconnect",
        "已断开连接" => "Disconnected",
        "上级" => "Up",
        "刷新" => "Refresh",
        "文件夹" => "Folder",
        "新文件夹名称" => "New folder name",
        "终端" => "Terminal",
        "配额" => "Quota",
        "密码" => "Password",
        "私钥口令" => "Passphrase",
        "留空使用主机名" => "Use hostname if blank",
        "默认" => "Default",
        "可选" => "Optional",
        "留空列出所有桶" => "Blank to list all buckets",
        "留空保留原密钥" => "Blank to keep existing key",
        "保存到系统钥匙串" => "Save to Keychain",
        "请输入主机名或 IP 地址" => "Enter a hostname or IP address.",
        "端口应为 1 到 65535 的整数" => "Enter a port from 1 to 65535.",
        "自定义" => "Custom",
        "新建 S3 连接" => "New S3 Connection",
        "阿里云 OSS" => "Alibaba OSS",
        "天翼云 OOS" => "CT Cloud OOS",
        "华为云 OBS" => "Huawei OBS",
        "自定义 S3 兼容服务。切换预设会重置连接参数并清空密钥。" => {
            "Custom S3 service. Switching presets resets connection fields and clears keys."
        }
        "美国东部（弗吉尼亚北部）· 请按桶所在区域同时修改 Region 和 Endpoint。" => {
            "US East (N. Virginia). Set both Region and Endpoint to match the bucket."
        }
        "杭州 · 使用 OSS 的 S3 兼容域名和该服务的密钥，非原生 OSS 接口。" => {
            "Hangzhou. Use the S3-compatible endpoint and OSS keys. Native OSS APIs are unavailable."
        }
        "仅限经典版 I 型 · 中国大陆统一入口。独立资源池请按控制台填写，其他产品用自定义。" => {
            "Classic Type I only. Mainland China endpoint. Check your console for dedicated pools. Use Custom for other products."
        }
        "北京四 · 仅限支持 S3 的桶。自动尝试 V4 / V2，不支持 OBS 原生签名。" => {
            "Beijing 4. S3-compatible buckets only. Auto tries V4 / V2. Native OBS signing is unavailable."
        }
        "请填写有效的服务域名，桶名和路径请单独填写。" => {
            "Enter the service hostname. Specify the bucket and path separately."
        }
        "请按服务商控制台填写签名区域。" => {
            "Enter the signing region from the provider console."
        }
        "保存 S3 书签" => "Save S3 Bookmark",
        "主机" => "Host",
        "端口" => "Port",
        "用户名" => "Username",
        "签名" => "Signature",
        "寻址方式" => "Addressing",
        "传输安全" => "Security",
        "Tab 切换字段 · ↵ 保存" => "Tab to move · ↵ to save",
        "书签名称" => "Bookmark name",
        "跳板机 · ProxyJump" => "Jump hosts · ProxyJump",
        "不能同时使用 ProxyJump 和 ProxyCommand" => {
            "ProxyJump and ProxyCommand cannot be combined"
        }
        "默认远程目录" => "Default remote folder",
        "+ 新建" => "+ New",
        "收藏" => "Save",
        "还没有书签。新建连接，或导入 JSON、CSV、.duck 文件。" => {
            "Add a connection or import a JSON, CSV or .duck file."
        }
        "导入" => "Import",
        "导出" => "Export",
        "不含密码" => "Without passwords",
        "不支持的协议" => "Unsupported protocol",
        "书签名称、用户名或路径无效" => "Invalid bookmark name, username or path",
        "书签导入失败" => "Bookmark import failed",
        "书签导入失败，未写入任何书签" => "Import failed. No bookmarks were added.",
        "仅 SSH / SFTP 书签可导入密码" => "Only SSH / SFTP bookmarks accept passwords",
        "导入失败，部分新密码无法清理，请检查系统钥匙串" => {
            "Import failed. Check Keychain for new items that could not be removed."
        }
        "仅导入书签" => "Import without passwords",
        "写入失败，请检查文件夹权限" => {
            "Cannot write the file. Check folder permissions."
        }
        "分组名称须为 1–32 个字符" => "Group names must be 1–32 characters long",
        "含本机专用 SSH 配置或 ProxyCommand，无法安全导出" => {
            "Cannot safely export a custom SSH config or ProxyCommand"
        }
        "密码保存失败，请检查钥匙串授权或只导入书签" => {
            "Check Keychain access or import without passwords."
        }
        "导入并记住密码" => "Import and save passwords",
        "导出时包含 SSH 密码？" => "Include SSH passwords in the export?",
        "当前筛选下没有已保存的书签" => "No saved bookmarks match this filter",
        "文件中没有书签" => "No bookmarks in this file",
        "文件已存在，请换一个文件名" => "File exists. Choose another name.",
        "无法生成书签文件" => "Could not create bookmark file",
        "无法读取书签文件" => "Could not read bookmark file",
        "无法读取已保存密码，请检查钥匙串或仅导出书签" => {
            "Check Keychain access or export without passwords."
        }
        "明文导出密码" => "Include plaintext passwords",
        "最多导入 5000 条书签，文件不超过 8 MiB" => {
            "Import up to 5,000 bookmarks in a file of up to 8 MiB"
        }
        "请使用 JSON 书签数组" => "Expected a JSON array of bookmarks",
        "请按分组导出，每批最多 5000 条、8 MiB" => {
            "Export by group, up to 5,000 bookmarks or 8 MiB per file"
        }
        "请检查 FTP 主机与用户名" => "Check the FTP host and username",
        "请检查主机名，端口需单独填写" => {
            "Check the host. Enter the port separately."
        }
        "请选择 .json 或 .csv 文件" => "Choose a .json or .csv file",
        "跳板机格式无效" => "Invalid ProxyJump format",
        "选择 JSON 或 CSV 书签文件" => "Choose a JSON or CSV bookmark file",
        "仅导出已保存的书签和分组，不含 SSH Config 别名、私钥、云密钥或令牌。" => {
            "Exports saved bookmarks and groups only. Excludes SSH Config aliases, private keys, cloud secrets and tokens."
        }
        "+ 新建 SFTP 书签" => "+ New SFTP Bookmark",
        "+ 新建 S3 书签" => "+ New S3 Bookmark",
        "SFTP 书签" => "SFTP Bookmarks",
        "S3 对象存储" => "S3 Storage",
        "暂无 SFTP 书签。点击右上角「+ 新建」添加，或从 SSH Config 收藏。" => {
            "No SFTP bookmarks. Click + New or save an SSH Config host."
        }
        "暂无 S3 书签。点击右上角「+ 新建」配置 AWS S3 或兼容对象存储。" => {
            "No S3 bookmarks. Click + New to add an S3-compatible service."
        }
        "未在 ~/.ssh/config 中发现可用主机别名。" => {
            "No host aliases found in ~/.ssh/config."
        }
        "双击或回车连接" => "Double-click or ↵ to connect",
        "书签与连接" => "Bookmarks & Connections",
        "右键文件夹选择「在本地编辑器打开」" => {
            "Right-click a folder and choose Open in Local Editor."
        }
        "打开" => "Open",
        "回传" => "Upload",
        "卸载" => "Unmount",
        "停止" => "Stop",
        "名称" => "Name",
        "大小" => "Size",
        "权限" => "Permissions",
        "修改时间" => "Modified",
        "连接到服务器" => "Connect to a Server",
        "在上方输入 SFTP 或 S3 地址，也可以从书签选择主机。" => {
            "Enter an SFTP or S3 address above, or choose a bookmark."
        }
        "请按桶所在区域同时核对 Region 和 Endpoint。" => {
            "Check that Region and Endpoint both match the bucket location."
        }
        "签名不匹配。请核对密钥、签名版本和 Region。" => {
            "Signature mismatch. Check the secret key, signature version and Region."
        }
        "请核对 Access Key ID、Secret Access Key 和临时令牌的有效期。" => {
            "Check the access key ID, secret access key and temporary token expiry."
        }
        "无法列出所有桶。若仅有单桶权限，请填写 Bucket 后重试。" => {
            "Cannot list all buckets. If you have access to one bucket, enter its name in Bucket and retry."
        }
        "请检查当前密钥是否有权列出该桶和目录。" => {
            "Check whether this key can list the bucket and folder."
        }
        "请核对 Bucket、目录和桶所在区域。" => {
            "Check the bucket name, folder and region."
        }
        "请检查 Endpoint、端口、HTTPS 设置和网络连接。" => {
            "Check the endpoint, port, HTTPS setting and network connection."
        }
        "请核对 Region、Endpoint 和服务支持的寻址模式。" => {
            "Check the region, endpoint and supported addressing style."
        }
        "S3 连接失败" => "S3 connection failed",
        "编辑书签" => "Edit bookmark",
        "修改地址" => "Edit address",
        "已取消连接" => "Connection cancelled",
        "打开书签" => "Open Bookmarks",
        "在本地编辑器打开文件夹 (按需下载)" => "Open in Local Editor (On Demand)",
        "进入文件夹" => "Open Folder",
        "下载整个文件夹到 ~/Downloads" => "Download Folder to ~/Downloads",
        "远端压缩为 .tar.gz" => "Archive as .tar.gz on Server",
        "修改权限 (chmod)" => "Change Permissions (chmod)",
        "重命名 / 移动" => "Rename / Move",
        "新路径" => "New path",
        "服务端复制" => "Copy on Server",
        "目标路径" => "Destination path",
        "复制远程路径" => "Copy Remote Path",
        "已复制路径到剪贴板" => "Path copied",
        "删除文件夹" => "Delete Folder",
        "在本地编辑器编辑 (保存自动回传)" => "Edit Locally (Upload on Save)",
        "快速预览 (前 64 KiB)" => "Quick Look (First 64 KiB)",
        "下载到 ~/Downloads" => "Download to ~/Downloads",
        "计算 SHA-256 校验和" => "Calculate SHA-256",
        "远端解压到当前目录" => "Extract Here on Server",
        "删除文件" => "Delete File",
        "当前文件夹操作" => "Current Folder",
        "新建文件夹" => "New Folder",
        "新建空文件" => "New Empty File",
        "新文件名称" => "New file name",
        "上传本地文件..." => "Upload Local File…",
        "刷新目录" => "Refresh Folder",
        "警告：远端主机指纹已变更！" => "Warning! Remote host key changed.",
        "未知 SSH 主机指纹确认" => "Verify Unknown SSH Host Key",
        "拒绝" => "Reject",
        "仅本次信任" => "Trust Once",
        "信任并保存到 known_hosts" => "Trust and Save to known_hosts",
        "确认" => "Confirm",
        "解锁" => "Unlock",
        "多因素认证 (Keyboard-Interactive)" => {
            "Multi-Factor Authentication (Keyboard-Interactive)"
        }
        "提交" => "Submit",
        "新建远端文件夹" => "New Remote Folder",
        "创建" => "Create",
        "新建远端空文件" => "New Empty Remote File",
        "确定" => "OK",
        "服务端直接复制" => "Copy on Server",
        "递归子目录" => "Recursive",
        "仅目录" => "Folders Only",
        "仅文件" => "Files Only",
        "应用" => "Apply",
        "无效八进制权限（如 755）" => "Invalid octal permissions (e.g. 755)",
        "编辑 S3 书签" => "Edit S3 Bookmark",
        "编辑 SSH 书签" => "Edit SSH Bookmark",
        "保存 SSH 书签" => "Save SSH Bookmark",
        "SigV2(老)" => "SigV2 (Legacy)",
        "匿名" => "Anonymous",
        "V1(老)" => "V1 (Legacy)",
        "允许自签证书" => "Allow self-signed certificates",
        "保存" => "Save",
        "未连接" => "Not connected",
        "曜石" => "Obsidian",
        "深海" => "Deep Sea",
        "暖夜" => "Warm Night",
        "纸白" => "Paper",
        "跟随程序" => "Follow App",
        "方块" => "Block",
        "竖线" => "Beam",
        "下划线" => "Underline",
        "填满" => "Fill",
        "适应" => "Fit",
        "拉伸" => "Stretch",
        "本地终端" => "Local terminal",
        "字号与编码" => "Font size and encoding",
        "系统盘容量未知" => "Root disk capacity unknown",
        "未知" => "Unknown",
        "处理器使用率" => "CPU usage",
        "内存使用率" => "Memory usage",
        "交换空间使用率" => "Swap usage",
        "网络接收速率" => "Network receive rate",
        "网络发送速率" => "Network send rate",
        "资源不可用" => "Metrics unavailable",
        "正在采样…" => "Sampling…",
        "本地" => "Local",
        "远端" => "Remote",
        "演示" => "Presentation",
        "配置" => "Profile",
        "Finder / 默认应用" => "Finder / Default App",
        "语言" => "Language",
        _ => label,
    }
}

#[test]
fn connection_and_status_labels_have_english_text() {
    assert_eq!(english_label("下载"), "Download");
    for label in [
        "新建 S3 连接",
        "自定义",
        "阿里云 OSS",
        "天翼云 OOS",
        "华为云 OBS",
        "所有分组",
        "未分组",
        "重命名",
        "分组名称",
        "网络接收速率",
        "内存使用率",
        "处理器使用率",
        "字号与编码",
        "连接中…",
        "本地终端",
        "未连接",
    ] {
        assert_ne!(english_label(label), label);
    }
}
