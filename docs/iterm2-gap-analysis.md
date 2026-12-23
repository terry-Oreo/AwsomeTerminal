# OreoTerm 与 iTerm2 的功能对照

**2026-12-23 更新**　下文保留当时的对照结果。现已支持标签移窗、命名布局、单次命令广播、全局呼出和按名称重连 tmux。设置窗口已改用侧栏导航，可[自定义 44 项操作和全局呼出键](../README.md#自定义快捷键)，也可添加[按键映射](../README.md#按键映射)。尚未实现 tmux 控制模式映射。见[会话菜单](../README.md#会话菜单)。

**简体中文** | [English](iterm2-gap-analysis.en.md)

核对日期为 2026-12-19。以本仓库 `2e5c0fd` 加本次修复为基准，对照 [iTerm2 功能页](https://iterm2.com/features.html)、[手册](https://iterm2.com/documentation.html)和[菜单说明](https://iterm2.com/documentation-menu-items.html)。官网功能页会更新，具体能力可能依赖版本、系统、远端配置或额外应用。未在同一台机器上对两个产品做性能测试。

**优先建议**　日常多服务器运维先做独立终端多窗口、命名布局和按配置绑定快捷键。高频跨主机工作再加受控输入广播。状态栏、环境标记、选区处理与传输筛选适合通过[插件接口](plugin-system.md)交付。远端会话保活优先验证 tmux 控制模式，单纯增大本地缓冲区无法解决 SSH 断线。

## 已能完成的工作

下表按用户能完成的任务归类。“具备”仅覆盖表中列出的动作。“部分”说明同类入口存在且有明确限制。“缺失”指从主程序入口、菜单、事件处理和后端中未找到对应实现。源码链接相对于仓库。独立设置窗口和分屏经过 macOS 操作验证，其他项目主要依据源码和自动测试核对。

| 工作流 | OreoTerm 现状与依据 | 边界与差距 |
| --- | --- | --- |
| 设置与外观 | **具备**。菜单「OreoTerm → 设置…」或 ⌘, 打开独立窗口。四页分别管理配置与外观、字体与光标、分屏与会话、快捷键。[settings.rs](../crates/app-gpui/src/terminal/settings.rs) | 支持透明度、原生磨砂、配色、背景图和 ANSI 底色。重复打开聚焦已有窗口，关闭后当前进程记住分页。 |
| 多标签与分屏 | **具备**。独立 PTY 和回滚区，左右、上下嵌套，拖动分隔条，⌘↵ 放大还原。[layout.rs](../crates/app-gpui/src/terminal/layout.rs) | 当前分屏在同一终端窗口中，尚无跨窗口移动。 |
| 字体和输入 | **部分**。可检索等宽字体，独立设置非 ASCII 字体，调整光标、字号和 1,000 至 200,000 行回滚。支持鼠标上报及 Shift 覆盖。[appearance.rs](../crates/app-gpui/src/terminal/appearance.rs) · [input.rs](../crates/app-gpui/src/terminal/input.rs) | 缺少用户可调的连字、横纵间距等[排版选项](https://iterm2.com/documentation-preferences-profiles-text.html)。 |
| 配置切换 | **部分**。可以新建配置、按主机和目录自动匹配。8 个动作可自定义 ⌘ 或 ⌘⇧ 加字母。[settings.rs](../crates/app-gpui/src/terminal/settings.rs) | 自动匹配只负责选择已有配置。尚缺[动态配置文件加载和继承](https://iterm2.com/documentation-dynamic-profiles.html)、标签分类和[按配置覆盖键位](https://iterm2.com/documentation-preferences-profiles-keys.html)。 |
| 搜索、复制和粘贴 | **部分**。⌘F 和 ⌘⇧G 支持正则和大小写，另有 Vi 复制、粘贴前编辑、内存粘贴历史和单词补全。[tools.rs](../crates/app-gpui/src/terminal/tools.rs) | 全局搜索每个面板最多取 50 个匹配，粘贴历史最多 50 条。编辑粘贴内容与完整 Composer 的用途有差异。缺少用户自定义智能选择规则。 |
| Shell 和 SSH | **部分**。本地 zsh、bash、fish 使用 OSC 跟踪命令、提示符、目录和退出状态，支持历史跳转、输出选择、长命令通知。⌘⇧I 可插入远端集成脚本。[shell.rs](../crates/app-gpui/src/terminal/shell.rs) · [links.rs](../crates/app-gpui/src/terminal/links.rs) | 解析 ssh 命令只能推测连接，远端目录依赖标记。历史命令和目录分别保留至多 300 和 100 条。与[官方 Shell 集成](https://iterm2.com/documentation-shell-integration.html)及 SSH 深度集成相比，缺少远端文件补全等能力。 |
| 重启恢复 | **部分**。可选保存窗口位置、分屏树、配置与最近工作区，通过本机辅助进程重连，缓冲至多 2 MiB，分离后最长 24 小时。[restore.rs](../crates/app-gpui/src/terminal/restore.rs) · [host.rs](../crates/app-gpui/src/terminal/host.rs) | 辅助进程失效时可能退回本地 Shell。没有多套命名布局、远端持久会话接管或可拖动的历史时间轴。 |
| 文件与远程编辑 | **具备**。⌘⇧O 打开 SFTP，SFTP 与 S3 多标签、分类书签弹窗、拖拽、挂载和外部编辑回传。[app.rs](../crates/app-gpui/src/app.rs) · [bridge.rs](../crates/app-gpui/src/bridge.rs) | 这是 OreoTerm 可继续发挥的工作流。进度浮窗由用户通过工具栏或 ⌘J 开关，传输开始不会自动展开。S3 没有 SSH Shell。 |

## 需要新增的能力

| 建议顺序 | iTerm2 对照项 | OreoTerm 缺口及验收场景 | 推荐实现位置 |
| --- | --- | --- | --- |
| 1 | [多窗口与布局](https://iterm2.com/documentation-menu-items.html) | ⌘N 独立创建终端窗口，将标签移到另一屏，按名称保存和恢复多窗口布局。设置面板独立后仍只有一个终端工作区。 | 原生。先拆分 [main.rs](../crates/app-gpui/src/main.rs) 的窗口创建和工作区状态，避免多个窗口互相覆盖 workspace.json。 |
| 1 | [全局热键窗口](https://iterm2.com/features.html) | 其他应用在前台时按热键呼出指定配置，再按一次还原焦点。 | 原生。与应用内快捷键分开注册并检测冲突。 |
| 1 | [可配置状态栏](https://iterm2.com/documentation-status-bar.html)与[自动化接口](https://iterm2.com/python-api/) | 现有底栏和调试面板都由宿主写死。用户无法自由添加组件、注册外部命令或订阅会话事件。 | 宿主负责命令、事件和布局，插件提供组件和操作。无需承诺兼容 iTerm2 Python 脚本。 |
| 2 | [输入广播](https://iterm2.com/documentation-menu-items.html) | 选定两个测试面板同时输入，未选中的生产面板不得收到内容。目标变更时停播，输入区持续显示目标。 | 原生。先做显式选择、预览和紧急停止，第三方插件无权自动打开。 |
| 2 | [Triggers](https://iterm2.com/documentation-triggers.html) 与 Smart Selection | 输出匹配规则后高亮或提醒，从选区提取工单、路径或 JSON。现有固定链接识别和长命令通知不能表达自定义规则。 | 宿主做有界匹配和权限校验，插件提供规则、菜单和只读预览。 |
| 2 | [tmux 控制模式](https://iterm2.com/documentation-tmux-integration.html) | 可以在 PTY 内运行普通 tmux，缺少将远端 tmux 窗口与分屏映射为本地原生界面、断线后重新附着的控制器。 | 原生。先用独立测试服务器验证附着、断连、重连和布局同步。 |
| 2 | 垂直标签、标签组和[浮动面板](https://iterm2.com/documentation-floating-panes.html) | 大量主机按环境分组，临时面板悬浮在当前布局上。 | 原生布局管理，插件可贡献标签标记。 |
| 3 | [Instant Replay](https://iterm2.com/features.html) | 用户按时间回看被全屏应用覆盖的屏幕。需要带时间戳的屏幕状态、内存上限和隐私开关。 | 原生终端引擎。 |
| 3 | [行内图片](https://iterm2.com/documentation-images.html) | 命令输出的图片可随文本滚动、裁剪和清理。当前背景图只用于装饰窗口。 | 原生解析及绘制，限制解码尺寸、数量和内存。 |
| 3 | [程序状态与 iTerm2 Buddy](https://iterm2.com/features.html) | 缺少针对编码代理的状态协议展示和移动端配套。 | 状态显示可放进插件。移动访问涉及独立客户端和授权体系，单独立项。 |

## 验证与维护

- 每次发布前核对菜单和实际可达路径，尤其区分“能在终端运行某个工具”和“客户端能控制该工具的会话”。
- 在 macOS 测试 ⌘, 重复打开、切换分页、左右分屏、⌘W、Esc 和原生标题栏的红色关闭按钮。关闭后重新打开，确认已保存更改。退出编辑或录快捷键时，Esc 先取消当前操作。确认终端输入未被设置页截获，文件传输面板仍需手动开启。
- 对多会话搜索和插件扩展，先记录无扩展时的输入延迟与内存，再用相同回滚量、标签数和输出速率对比。上表优先级基于多主机运维工作流，没有据此推算功能完成百分比。
