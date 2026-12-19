# MySftp 现代科技风 UI 组件规范（Component Specification）

**简体中文** | [English](component-spec.en.md)

> 此文保留 MySftp 时期的设计方案。现行 OreoTerm 使用独立设置窗口、按需打开的书签弹窗和手动开关的传输浮窗。当前交互以[项目说明](../README.md)为准。

本规范面向 `crates/app-gpui`（GPUI / Metal），所有颜色、间距、圆角与状态均提供可直接落地到 `theme.rs` 与组件渲染代码的精确数值。

---

## 1. 设计 Token（Design Tokens）

### 1.1 色彩系统（Color Palette）

> 建议直接替换 `crates/app-gpui/src/theme.rs` 中的色值函数，保持函数名兼容并按需扩展。

| Token 名称 | Hex / RGBA | GPUI 写法 | 用途说明 |
| --- | --- | --- | --- |
| `bg_base` | `#0B0F17` | `rgb(0x0b0f17)` | 应用主画布底色（深空曜石黑） |
| `bg_sidebar` | `#0F1623` | `rgb(0x0f1623)` | 左侧书签与 SSH 配置导航栏 |
| `bg_surface` | `#131C2B` | `rgb(0x131c2b)` | 顶栏、工具栏、底部抽屉与表头底色 |
| `bg_elevated` | `#1A2538` | `rgb(0x1a2538)` | 悬浮按钮、卡片、输入框背景 |
| `bg_hover` | `#213048` | `rgb(0x213048)` | 列表行 / 按钮悬停态背景 |
| `bg_selected` | `rgba(34, 211, 238, 0.14)` | `rgba(0x22d3ee24)` | 表格行 / 侧边栏选中态（电光青透底） |
| `border` | `#1F2B3E` | `rgb(0x1f2b3e)` | 全局 `1px` 光学分割线与容器描边 |
| `border_strong` | `#2E405C` | `rgb(0x2e405c)` | 输入框/卡片悬停及次级高亮描边 |
| `border_glow` | `rgba(34, 211, 238, 0.55)` | `rgba(0x22d3ee8c)` | 焦点输入框、激活分屏边框、高亮切换按钮 |
| `text_primary` | `#E6F1FF` | `rgb(0xe6f1ff)` | 主文本、文件名、标题（冷白高对比） |
| `text_secondary` | `#94A3B8` | `rgb(0x94a3b8)` | 次级文本、路径、大小、时间、标签 |
| `text_muted` | `#5B6B82` | `rgb(0x5b6b82)` | 占位符、禁用文本、权限占位 `--` |
| `accent_cyan` | `#22D3EE` | `rgb(0x22d3ee)` | **核心科技主色**：激活态、滑动条、波形、光标 |
| `accent_blue` | `#3B82F6` | `rgb(0x3b82f6)` | 主操作按钮（重新连接）、目录图标主色 |
| `accent_green` | `#10B981` | `rgb(0x10b981)` | 已连接状态、按需编辑 CTA、成功提示 |
| `accent_amber` | `#F59E0B` | `rgb(0xf59e0b)` | 警告、权限变更、传输限速 |
| `accent_red` | `#EF4444` | `rgb(0xef4444)` | 断开/删除/传输失败/MITM 告警 |
| `badge_dir` | `#38BDF8` | `rgb(0x38bdf8)` | 目录徽标（天青蓝） |
| `badge_link` | `#A78BFA` | `rgb(0xa78bfa)` | 软链接徽标（赛博紫） |
| `modal_backdrop` | `rgba(5, 8, 15, 0.72)` | `rgba(0x05080fb8)` | 模态弹窗遮罩层 |

### 1.2 字体排版（Typography）

- **界面无衬线字体（UI Sans）**：`-apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", sans-serif`
- **代码与数据等宽字体（Monospace）**：`"JetBrains Mono", "MesloLGS NF", "SF Mono", "Menlo", monospace`（推荐内置或提示安装 Nerd Font，避免终端 Powerline 图标出现 `?` 缺字）

| 层级 | 字号 / 行高 | 字重 | 适用场景 |
| --- | --- | --- | --- |
| `Title / Tab` | `13px / 18px` | Medium (500) | 顶栏标签页、模态框标题 |
| `Body / Table` | `13px / 20px` | Regular (400) | 文件列表名、侧边栏主机名、表单输入 |
| `Data / Mono` | `12px / 18px` | Regular (400) | 文件大小、权限 `drwxr-xr-x`、修改时间、地址栏 URL |
| `Section / Header` | `11px / 16px` | Semibold (600) | 表头、`~/.ssh/config` 分组标题、状态栏 |
| `Micro / Badge` | `10px / 14px` | Bold (700) | `DIR`/`FILE`/`S3` 徽标、快捷键帽 `⌘T` |
| `Terminal` | `14–15px / 1.45` | Regular (400) | 终端 PTY 画布（支持 `⌘+` / `⌘-` 动态缩放） |

### 1.3 间距与圆角（Spacing & Radii）

- **基础栅格**：`4px` 基准倍数（`4 / 8 / 12 / 16 / 20 / 24px`）。
- **圆角规范**：
  - `radius_xs = 4px`：徽标（`DIR`/`FILE`）、快捷键帽（`⌘T`）。
  - `radius_sm = 6px`：按钮、输入框、标签页、表格选中行、工具栏切换胶囊。
  - `radius_md = 8px`：侧边栏卡片、下拉菜单、挂载状态卡片。
  - `radius_lg = 10px`：模态弹窗、窗口主容器圆角（与 macOS 原生一致）。

---

## 2. 核心组件规范（Core Components）

### 2.1 窗口顶栏与标签栏（Titlebar & Tab Bar）

对应两张截图顶部区域，高度固定为 **`38px`**，背景 `bg_surface`（终端透明模式下随窗口透明叠加磨砂），底边 `1px solid border`。

- **左侧安全区**：预留 `76px` 给 macOS 红黄绿交通灯按钮。
- **标签页（Tab Item）**：
  - 高度 `26px`，左右内边距 `10px`，最大宽度 `200px`（超出省略号），圆角 `6px`。
  - **激活态**：背景 `bg_elevated`，描边 `1px solid rgba(34, 211, 238, 0.35)`，左侧带 `2px` 高亮指示点或编号徽章（`1` 使用 `accent_cyan`）。
  - **非激活态**：透明背景，悬停显示 `bg_hover`。
  - 标签右侧紧跟 `+`（新建本地终端）与 `×`（关闭）微按钮，尺寸 `24×24px`。
- **右侧模式切换与控制区**：
  - 终端视图：`左右分屏`、`上下分屏`（图标+文字紧凑按钮） | 分割线 | `透明` 胶囊开关 + 发光滑动条 + 百分比读数（等宽 `34px` 固定宽防抖动） | `磨砂` 胶囊开关 | **`文件传输`**（青色微光描边胶囊按钮，快捷键 `⌘⇧F`）。
  - 文件传输视图：右侧保持同一位置放置 **`返回终端`** 胶囊按钮，确保两个模式切换时肌肉记忆完全一致。

### 2.2 连接与操作工具栏（Connection & Action Toolbar）

仅在文件传输视图显示，高度 **`48px`**，内边距 `0 12px`，元素间距 `8px`，底边 `1px solid border`。

- **协议地址栏（URI Input）**：
  - 占据左侧弹性宽度（`flex-1`, `min-width: 280px`），高度 `32px`，圆角 `6px`，背景 `bg_base`，描边 `1px solid border`；聚焦态描边切换为 `border_glow`。
  - 左侧内嵌协议识别徽标（`SFTP` 蓝色 / `S3` 青色 / `SSH` 紫色），输入文本采用等宽字体。
- **按钮层级（4 种语义变体）**：
  1. **Primary（主操作，如 `重新连接`）**：背景 `accent_blue`（`#3B82F6`），悬停 `#2563EB`，文字 `#FFFFFF`，微弱外发光阴影。
  2. **Secondary（次操作，如 `断开`、`上级`、`刷新`、`+文件夹`、`上传`）**：背景 `bg_elevated`，描边 `1px solid border_strong`，悬停背景 `bg_hover` + 描边提亮；图标尺寸 `14px` 与文字间距 `5px`。
  3. **Accent CTA（特色功能，如 `按需编辑文件夹 (VS Code)`）**：背景 `rgba(16, 185, 129, 0.16)`，描边 `1px solid rgba(16, 185, 129, 0.55)`，文字 `#34D399`（或实心渐变 `#10B981 → #059669` 搭配深色/白色高对比文字），避免生硬荧光绿。
  4. **Ghost / Danger（如删除书签 `×`）**：默认透明，悬停背景 `rgba(239, 68, 68, 0.15)`、图标变 `accent_red`。

### 2.3 左侧连接导航栏（Sidebar & Host List）

固定宽度 **`240px`**（支持拖拽 `200–320px`），背景 `bg_sidebar`，右边 `1px solid border`。

- **顶部栏（`书签与连接`）**：高度 `36px`，左侧 `12px` Semibold 标题，右侧紧凑胶囊按钮 `.duck` 与 `+保存`（高度 `22px`）。
- **已保存书签卡片（Bookmark Card）**：
  - 内边距 `8px 10px`，圆角 `8px`。
  - 第一行：协议徽标（`S3` / `SFTP`）+ 主标题（`text_primary`）+ 悬停显现的 `×` 按钮。
  - 第二行：主机地址/端口/Region（`11px` `text_secondary` 等宽截断）。
  - 激活连接项带左侧 `2px` `accent_cyan` 竖条及微弱青色背景 `bg_selected`。
- **`~/.ssh/config` 节点列表**：
  - 分组标题 `11px` 大写/等宽 `text_muted`，带 `1px` 顶部分割线。
  - 每项高度 `44px`，左侧 `6px` 状态圆点（已连接为 `accent_green` 微光，空闲为 `text_muted`），右侧双行显示 Host 别名与 IP/HostName。
- **底部固定区（`按需编辑挂载 (N)`）**：
  - 独立玻璃态面板，顶部 `1px solid border`，内边距 `12px`。
  - 标题使用 `accent_green` 状态点 + 计数；空状态显示温和提示文案 `右键文件夹选择「在本地编辑器打开」`。

### 2.4 面包屑与实时过滤栏（Breadcrumb & Filter Bar）

位于主文件区顶部，高度 **`40px`**，背景 `bg_base` 与 `bg_surface` 过渡，底边 `1px solid border`。

- **左侧面包屑**：根目录 `/` 与各路径段支持独立点击，路径分隔符 `/` 使用 `text_muted`，当前目录段加粗显示 `text_primary`，悬停段出现 `bg_hover` 圆角底块。
- **右侧过滤框**：宽度 `220px`，高度 `28px`，圆角 `6px`，左侧带 `13px` 放大镜图标，输入时实时高亮匹配项并在右侧显示一键清除 `×`。

### 2.5 文件列表数据表格（File Browser Data Table）

> **重点修复**：解决当前截图中列数据粘连与选中条不满宽的问题。

- **表头（Table Header）**：高度 `32px`，背景 `bg_surface`，底边 `1px solid border`，文字 `11px` `text_secondary`，排序列高亮为 `accent_cyan` 并附 `▲`/`▼` 箭头。
- **严格列宽定义（Flex + Fixed 组合）**：
  - **名称（Name）**：`flex: 1; min-width: 240px; text-align: left`（包含 `28px` 徽标/图标区 + `8px` 间距 + 文件名截断）。
  - **大小（Size）**：`width: 110px; text-align: right; font-variant-numeric: tabular-nums`（目录显示 `—` 居中或右对齐，避免与文件名粘连）。
  - **权限（Permissions）**：`width: 110px; text-align: left; font-family: monospace`（如 `drwxr-xr-x` 或 `-rw-r--r--`，S3 无 POSIX 权限时显示 `—` 静音色）。
  - **修改时间（Modified）**：`width: 160px; text-align: right; font-variant-numeric: tabular-nums`（格式 `YYYY-MM-DD HH:mm`）。
- **行高与状态**：
  - 行高 **`34px`**，左右内边距 `12px`，行间无需生硬横线（或使用极淡 `rgba(255,255,255,0.03)` 分割）。
  - **悬停态**：整行铺满 `bg_hover`。
  - **选中态**：整行铺满 `bg_selected`，左侧贴边 `2px` 宽度 `accent_cyan` 高亮条。
- **类型徽标（Type Badges）**：
  - `DIR`：背景 `rgba(56, 189, 248, 0.14)`，描边 `1px solid rgba(56, 189, 248, 0.35)`，文字 `#38BDF8`。
  - `FILE`：背景 `rgba(148, 163, 184, 0.12)`，描边 `1px solid rgba(148, 163, 184, 0.25)`，文字 `#94A3B8`。
  - `LINK`：背景 `rgba(167, 139, 250, 0.14)`，描边 `1px solid rgba(167, 139, 250, 0.35)`，文字 `#A78BFA`。

### 2.6 底部传输队列与波形抽屉（Transfer Drawer & Sparkline）

可折叠面板，展开高度 **`150–180px`**，收起后仅保留 `34px` 标题条，顶边 `1px solid border`。

- **抽屉顶栏**：
  - 左侧选项卡：`传输队列 (0)`、`按需挂载动态 (0)`，激活项底部带 `2px` `accent_cyan` 发光下划线。
  - 右侧实时监控：`0 B/s` 等宽速率文本 + `140×20px` **电光青渐变波形图（Sparkline）**（曲线 `1.5px` `#22D3EE`，下方填充 `rgba(34,211,238,0.18) → transparent`） + `收起` 按钮。
- **任务行**：显示方向图标（上传青色 `↑` / 下载蓝色 `↓`）、文件名、进度条（`4px` 圆角轨道 + 青蓝渐变填充）、速率与剩余时间、暂停/取消按钮。

### 2.7 终端工作区与分屏控制器（Terminal Workspace）

- **画布背景**：支持 `0%–100%` 透明调节（默认 `18%–22%`）与原生 `磨砂`（NSVisualEffectView Blur）。
- **分屏边框（Split Pane Divider）**：
  - 非激活分屏间使用 `1px solid border`。
  - **激活分屏**四周或顶/左侧使用 `1px solid rgba(34, 211, 238, 0.55)` 微光边框，一眼识别当前输入焦点。
- **透明度滑动条（Transparency Slider）**：
  - 轨道高度 `4px`，未填充底色 `#1F2B3E`，已填充段使用 `#22D3EE → #3B82F6` 渐变，滑块为 `12px` 白色圆点带 `2px` 青色外环。
- **终端光标**：默认采用高辨识度电光青/翡翠绿块状光标（`#22D3EE` 或 `#10B981`），失焦时空心 `1px` 描边。

### 2.8 底部状态栏（Status Bar）

全局共享高度 **`28px`**，背景 `bg_surface`，顶边 `1px solid border`，左右内边距 `12px`。

- **终端视图**：
  - 左侧：快捷键提示采用微拟物键帽（`⌘T`、`⌘W`、`⌘D`、`⌘F`、`⌘U`、`⌘⇧F`），键帽背景 `bg_elevated`，描边 `1px solid border_strong`，圆角 `4px`，内边距 `1px 5px`，紧跟 `text_secondary` 功能说明。
  - 右侧：字体信息（`Menlo 15 pt · UTF-8`）+ 在线/PTY 绿色脉冲点。
- **文件传输视图**：
  - 左侧：当前路径与条目数（例如 `/demo-bucket (15 项)`）。
  - 右侧：连接状态绿色微光圆点 + 连接地址（例如 `已连接: https://s3.example.com`）。

---

## 3. 交互动效与实现建议（GPUI / Metal）

1. **零卡顿过渡**：在 GPUI 中保持悬停与选中态即时响应（无臃肿动画），仅在传输进度条、实时 Sparkline 与连接状态点使用 VSync 同步刷新。
2. **表格对齐改造**：建议在 `app.rs` 中将文件列表每行拆分为固定宽度的 `div().w(px(...))` 与 `div().flex_1().min_w_0().overflow_hidden()` 组合，彻底消除长文件名挤压或列错位。
3. **色值一键切换**：直接将本文档第 1.1 节色值映射到 `crates/app-gpui/src/theme.rs`，即可完成约 70% 的现代科技风视觉迁移。
