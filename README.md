# OreoTerm

**简体中文** | [English](README.en.md)

OreoTerm 是一款用 Rust 编写的 macOS 终端，内置 SFTP 和 S3 文件浏览器。启动后进入本地登录 Shell，每个标签和分屏都有独立的 PTY 进程及回滚区。首次打开「文件传输」时才初始化文件浏览器及其后端。

**切换语言**　默认使用简体中文。打开 **OreoTerm → 设置…（⌘,）→ 配置与外观 → 语言**，选择 **English**。切回中文请打开 **Settings → Appearance → Language → 简体中文**。语言对所有窗口生效，重启后保留。终端输出、服务器响应、文件名和用户自定义名称保留原文。

[iTerm2 功能对照](docs/iterm2-gap-analysis.md) · [Cyberduck 功能对照](docs/cyberduck-gap-analysis.md) · [插件方案](docs/plugin-system.md) · [设计文档](ui-design/README.md) · [项目规则](AGENTS.md) · [MIT 许可证](LICENSE) · [中文参考译文](LICENSE.zh-CN.md)

## 在 macOS 上运行

```sh
cargo run --locked -p app-gpui
```

执行 `./scripts/build-macos.sh debug` 生成本地签名的 `target/OreoTerm.app`。把 `debug` 换成 `release` 即可构建优化版。本机使用的应用包未经过 Apple 公证。

## 终端与设置

按 ⌘, 打开独立设置窗口。再次按下会聚焦已有窗口。「完成」、⌘W 和红色关闭按钮可返回终端。编辑字段、搜索字体或录制快捷键时，Esc 优先取消当前操作。

- **配置与外观**　管理语言、配置、主机和路径匹配、透明度、磨砂、配色、背景图及 ANSI 底色。
- **字体与光标**　可以搜索字体、筛选等宽字体，独立设置非 ASCII 字体，调整字号、回滚行数（1,000 至 200,000 行）、光标样式与闪烁。
- **分屏与会话**　控制主终端分屏布局与会话恢复。
- **MCP**　[将已打开的本地或 SSH 分屏共享给 AI](#通过-mcp-共享终端)。
- **快捷键**　可为八项常用操作设置 ⌘ 或 ⌘⇧ 加英文字母的组合键。

在「配置与外观」中点选 **iTerm2、曜石、深海、暖夜、纸白** 的预览卡片，终端和应用界面会一起切换。配色按配置保存，切换标签时跟随当前标签的配置。首次升级会保留原有配置，另加并选中 **iTerm2 Default**。恢复会话时仍沿用各标签上次的配置。

默认外观使用 iTerm2 的深灰背景与 ANSI 色表、12 pt 的 Hack Nerd Font Mono 和闪烁方块光标。缺少该字体时自动选用已安装的等宽字体。「背景透明度」从 0%（不透明）到 100%（全透明），默认 5%。文字、光标和显式 ANSI 底色默认保持不透明。原生磨砂支持调整混合强度。设置保存在 `~/Library/Application Support/MySftp/terminal.json`。

| 默认快捷键 | 操作 |
| --- | --- |
| ⌘U | 切换透明背景或恢复原透明度 |
| ⌘T / ⌘W | 新建标签 / 关闭当前分屏或标签 |
| ⌘1 … ⌘9 | 切换标签 |
| ⌘⇧[ / ⌘⇧] | 上一个 / 下一个标签，终端和文件传输分别首尾循环 |
| ⌘D / ⌘⇧D | 左右 / 上下分屏，支持嵌套和拖动分隔条 |
| ⌘↵ | 放大或还原当前分屏 |
| ⌘[ / ⌘] | 聚焦上一个 / 下一个分屏 |
| ⌘F | 查找回滚内容。⌘E 切换正则，⌘I 切换大小写，↵ 上一处，⇧↵ 下一处，Esc 退出 |
| ⌘⇧G | 在所有标签和分屏中搜索，支持正则和大小写 |
| ⌘⇧C | Vi 复制模式，支持 hjkl、w/b/e、0/^/$、H/M/L、g/G、v/V/Ctrl+V、/、n/N、y 和 Esc |
| ⌘R / ⌘⇧P / ⌘; | 命令历史 / 目录历史 / 单词补全 |
| ⌘⇧H / ⌘⇧V | 粘贴历史 / 粘贴前编辑，用 ⌘↵ 确认 |
| ⌘⇧↑ / ⌘⇧↓ / ⌘⇧L | 上一个提示符 / 下一个提示符 / 选择最近命令的输出 |
| ⌘A / ⌘C / ⌘V / ⌘K | 全选 / 复制 / 粘贴 / 清屏 |
| ⌘+ / ⌘− / ⌘0 | 增大 / 减小 / 重置字号 |
| ⌘+单击 | 打开网址、本地文件或路径，或在 SFTP 中打开远端路径 |
| ⌘⇧I / ⌘⇧O | 插入远端 Shell 集成脚本 / 用 SFTP 打开当前远端目录 |
| ⌘⇧F | 在终端与文件传输之间切换 |
| ⌥⌘S | 在终端或文件传输页打开或收起 SSH 侧栏 |
| ⌘J | 在任一页面显示或隐藏传输进度 |

**标签操作**适用于终端和文件传输。双击标签名即可编辑，回车或点击勾号保存，Esc 取消。清空名称可恢复自动标题。拖动标签到另一个标签的位置即可排序。点标签上的「×」关闭整个标签及其分屏，⌘W 仍只关闭当前分屏。右键选择「移到独立窗口」可带着现有会话或文件连接一起移动。移窗后如需继续共享 MCP 分屏，请在新窗口重新授权。

**SSH 侧栏**通过顶栏左侧的服务器图标开关，默认收起，打开时显示在左侧。可在「设置 → 分屏与会话」切换到右侧。两页共用 SFTP 书签和 `~/.ssh/config` 别名。双击主机时，终端页新建 SSH 标签，文件传输页新建 SFTP 标签。也可点主机旁的 SSH 或 SFTP 按钮直接指定连接方式，点「管理连接」可编辑书签。SSH 使用系统 OpenSSH，可能提示单独认证。

**记住 SSH 密码**　在新建或编辑 SSH / SFTP 书签时填写可选密码，保存后由 macOS 钥匙串保管。编辑时留空保留原密码，选择「保存时忘记」可移除。密码只供该书签的目标主机和用户使用。首次连接仍须核对主机指纹。跳板机、私钥口令、交互式验证及手动执行的 `ssh` 命令需单独认证。

**使用 SSH 密钥或证书**　在「SSH 认证」选择「仅密钥 / 证书」。如果已有 `~/.ssh/config` 配置，在主机栏填 `Host` 别名，用户名和端口可留空。连接时使用本机 SSH 配置（包括 `IdentityFile` 和 `CertificateFile`）或 SSH Agent。目标主机拒绝密钥时不会继续尝试账号密码。私钥解锁、主机指纹确认和跳板机认证仍可能需要交互。需要额外验证时选择「自动」。已有密码的书签改为仅密钥模式后，保存时会移除已记住的密码。

**批量迁移书签**　打开「SSH 侧栏 → 管理连接」或「文件传输 → 书签」。按 [JSON 示例](docs/examples/bookmarks.json) 或 [CSV 示例](docs/examples/bookmarks.csv) 准备 UTF-8 文件，每行或每个对象一条书签，点击「导入」。只要求填写 `host`，协议默认 SSH / SFTP。可选填 `nickname`、`port`、`username`、`auth`、`password`、`group`、`default_path`、`proxy_jump` 和 `notes`。每次最多 5000 条、8 MiB。导入前可以选择忽略密码或存入钥匙串。重复项跳过，不会覆盖旧密码。若某条格式不正确，请按提示修正后重新导入。

SSH / SFTP 的 `auth` 留空或填 `auto` 时沿用自动认证。只用密钥或证书的书签可写成 `{"host":"files-alias","auth":"key"}`，CSV 填 `key` 并留空密码列。此模式同时填写密码会提示修正该条记录。导出保留认证方式，不包含私钥、证书文件或本机密钥路径。

「导出」按当前协议及分组筛选已保存的书签。选择 JSON 或 CSV，并使用新文件名。仅选择「明文导出密码」才会附带这些书签在应用中记住的 SSH 密码。**文件未加密，请妥善保管并在迁移后删除。** 建议直接使用 JSON，避免电子表格改动密码或前导零。FTP、FTPS、S3 仅迁移连接参数，不包括云密钥、令牌或私钥。SSH Config、本机密钥文件及验证配置需在目标机器单独设置。

**跳板与隧道**　SFTP 书签的「跳板机 · ProxyJump」可填写 `user@edge:2222,middle:2201`，留空按 SSH 配置解析。各跳可在 `~/.ssh/config` 中分别指定用户名、端口和密钥。通过侧栏或文件页打开 SSH 终端时，OpenSSH 按对应 Host 的 `LocalForward`、`RemoteForward` 和 `DynamicForward` 建立转发。监听失败会在终端显示错误并退出。只打开 SFTP 不会启动这些监听。

仅需隧道时可为独立的 Host 别名设置 `SessionType none`，从侧栏打开 SSH。关闭对应分屏或标签会结束隧道。启用会话恢复时，直接退出应用可能保留后台会话。手动运行 `ssh` 时，转发和错误处理遵循命令行及 OpenSSH 配置。

**终端状态栏**　在「OreoTerm → 自定义状态栏…」或「设置 → 状态栏」选择主机、目录、命令状态、字号和编码，以及 CPU、内存、系统盘、交换空间和网络收发速率。可切换趋势图、用量条或纯数值，选择标准或紧凑高度。系统盘可显示占用率、可用空间或已用与可用容量，按根文件系统的总容量减去可用容量计算占用。悬停读数或窄窗的 +N 可查看详情。资源跟随活动分屏，每 3 秒采样一次。仅选系统盘时只查磁盘，取消所有资源后停止采样。Linux 和 macOS 远端需要允许在现有 SSH 连接上打开命令通道。无法采样时显示未知。

**会话记录板**按 ⌘R 查看命令，按 ⌘⇧H 查看粘贴记录。输入关键词筛选，Tab 切换列表，↑↓ 选择，↵ 填到光标处，Esc 关闭。多行粘贴先进入编辑预览，确认内容后用 ⌘↵ 发送。每个分屏在内存中最多保留 300 条命令和 50 条粘贴记录。未启用 Shell 集成的远端根据常见提示符与屏幕回显识别命令。自定义提示符如有漏记，可在远端 zsh 或 bash 的空白提示符下按 ⌘⇧I 并按提示启用集成。

拖动选择，双击选词，三击选行。在 Vim 或 tmux 中，按住 Shift 可优先在本地选择、滚动。把本地文件拖入本地面板会插入带 Shell 转义的路径。拖入 SSH 面板会上传到远端工作目录，推测出的 SSH 连接或未知目录会先提示确认。拖入文件浏览器会使用当前显示的目录。

本地 zsh、bash、fish 通过 OSC 标记跟踪当前目录、命令历史、退出码和 SSH 主机，并提供耗时至少 5 秒的命令完成通知。启用「恢复终端会话与窗口布局」后，会将各终端窗口的位置、标签名和顺序、分屏树及配置写入 `workspace.json`。分离的 PTY 辅助进程最长保留 24 小时，最近输出缓存在内存中。单独关闭分屏仍会结束该进程。

[iTerm2 功能对照](docs/iterm2-gap-analysis.md)列出了已覆盖和待补齐的功能。[插件系统](docs/plugin-system.md)仍处于设计阶段。

## 通过 MCP 共享终端

点击终端顶栏的 **MCP** 状态或打开 **OreoTerm → 设置…（⌘,）→ MCP**。选择「配置向导」，按提示配置客户端、授权分屏并验证连接。建议先给一个不含敏感信息的分屏授予「只读」权限。在验证页复制提示，发送到本机客户端。只有所选接入方式在进入验证页后成功调用 `list_sessions`，且仍有授权分屏时，才会显示验证成功。

顶栏状态按窗口显示。「未开启」表示没有共享分屏且 HTTP 已关闭。「待请求」表示服务已就绪。「活跃」表示最近 30 秒有成功的工具调用，之后显示「空闲」。两种接入方式均按请求工作，状态无法表示客户端是否持续在线。

支持 MCP 的本机 Agent 可以按客户端能力任选一种接入方式。两种方式都能操作已打开的本地和 SSH 终端，沿用现有登录、环境变量、目录和前台程序。

| 客户端支持的方式 | 配置步骤 |
| --- | --- |
| stdio，支持导入配置 | 点击「通用 JSON」（顶层键为 `mcpServers`）、「VS Code」（`servers`）或「Codex TOML」（`mcp_servers`），预览后点「复制配置」，将片段合并到客户端配置。移动应用后请重新复制。 |
| stdio，手动填写 | 名称填 `oreoterm`，命令填「复制路径」得到的可执行文件绝对路径，参数单独填 `--mcp`。无需开启 HTTP 服务。 |
| Streamable HTTP | 点击「开启本机服务」，复制 URL 到客户端。将「复制令牌」取得的值填入 Bearer Token 字段，或设置请求头 `Authorization: Bearer <令牌>`。请勿将令牌放入 URL 或提交到仓库。 |

HTTP 默认关闭，仅监听 `127.0.0.1`，每次开启都会生成临时端口和新令牌。停止服务或退出应用后令牌失效，下次使用须重新复制 URL 和令牌。在云端或另一台机器上运行的 Agent 无法直接访问这个本机地址。

在设置页按「标签.分屏」编号选择共享对象。选择「只读」可查看屏幕和回滚内容，选择「读写」可直接发送按键并执行命令。标签上的 `MCP R` 和 `MCP RW` 表示该标签内最高的共享权限。重新加载客户端的 MCP 服务后，可以先试「列出 OreoTerm 共享会话，读取第 2 个标签第 1 个分屏的最后 20 行，先不要输入」。

| 工具 | 用法 |
| --- | --- |
| `list_sessions` | 列出已共享且仍在运行的分屏，返回 `session_id`、标签和分屏编号、主机提示及是否可写。 |
| `read_terminal` | 指定 `session_id`，可选 `lines`（默认 80，范围 1–500）。返回最近的纯文本，最多 64 KiB，不改变滚动位置。 |
| `send_input` | 指定 `session_id` 和 `text`（最多 16 KiB）。`submit: true` 追加回车，默认不追加。换行和控制字符仍会作为按键发送。成功仅表示输入已排队，请再次读取屏幕确认结果。 |

**权限范围**　所有分屏默认不共享。共享期间，同一 macOS 用户下的本地程序均可通过私有 Unix 套接字访问已授权分屏，包括共享前的回滚记录。请在授权前检查敏感内容。主机名和标题可能来自终端输出，执行命令前请核对实际提示符。授权跟随分屏，嵌套 SSH、tmux 等程序可能改变输入目标。

选择「不共享」、关闭分屏、Shell 退出或退出应用都会撤销权限。检测到本地和 SSH 状态切换时也会撤销。恢复会话后需要重新共享，并重新获取 ID。最后一个分屏停止共享时，stdio 使用的 Unix 套接字关闭。已开启的 HTTP 服务仍可供客户端发现工具，此时会话列表为空。点击「停止服务」只会关闭 HTTP，若要停止所有访问，请将分屏切回「不共享」。一次只能由一个 OreoTerm 实例共享分屏。

<details>
<summary>开发者验证 MCP 客户端兼容性</summary>

支持旧版 `initialize` 握手和新版 `server/discover`。下面的测试使用官方 TypeScript SDK，验证 stdio 和 Streamable HTTP，并通过临时只读分屏检查权限。需要 Node.js 和 npm，SDK 仅安装在 `target` 下。

```sh
npm install --prefix target/mcp-interop --ignore-scripts @modelcontextprotocol/sdk@1.32.3
cargo build --locked -p app-gpui
cargo test --locked -p app-gpui --bin app-gpui typescript_sdk_interop -- --ignored --nocapture
```

</details>

## 文件传输标签

点击顶栏右侧的文件夹图标进入文件传输，点击终端图标返回。点击「＋」或按 ⌘T 新建连接，各标签分别管理认证、目录、过滤和选择状态。「书签」按需弹出，按全部、SFTP、FTP、S3、SSH Config 分类，可新建、编辑、删除、从 SSH 配置收藏，并查看活动挂载。单击选中，双击或回车在当前标签连接，Esc 关闭弹窗。编辑书签时可用 Tab 或 ⇧Tab 切换字段，回车保存，Esc 取消。

使用「传输进度」或 ⌘J 手动开关右下角浮窗。开始传输时不会自动弹出。浮窗显示所有标签的活动任务、最多 40 条最近结果和挂载动态。应用运行时，隐藏浮窗、回到终端或关闭传输标签均不影响已开始的传输。点击「取消」可以终止任务。同一路径及其下载临时文件不能被多个任务同时占用。

| 操作 | 用法 |
| --- | --- |
| 多选与批处理 | ⌘ 单击增减选择，Shift 连选，⌘A 全选可见行。右键下载、移动、删除或在支持 POSIX 权限的连接上修改权限。删除前会列出目标并要求确认。 |
| 下载与冲突 | 可将选中项拖到 Finder，右键另存为、选择目标文件夹或设置默认下载目录。遇到同名文件可跳过、保留两份、续传或覆盖，也可将选择应用于本批剩余冲突。 |
| 搜索与预览 | 输入文件名实时过滤，回车搜索子目录，Esc 停止。以 `re:` 开头可用正则，例如 `re:^report.*[.]csv$`。选中单个文件后按空格，下载临时副本供 macOS 快速查看。 |
| 跨标签复制 | 在源标签按 ⌘C，在另一连接的目标目录按 ⌘V。请保持源连接开启。文件经本机临时目录逐个中转，不复制符号链接。 |
| 目录同步 | 右键目录选择「同步目录…」，选择上传、下载或双向同步，再选择本地目录。核对并勾选差异后执行，界面不执行删除操作。 |
| 速度与校验 | 右键「传输设置…」调整跨标签并发文件数（默认 4，范围 1–32）、上传和下载限速（KiB/s，0 不限），可启用传输后 SHA-256 校验。远端需要支持相应校验。 |
| 恢复任务 | 通过原书签重新连接，按 ⌘J，点击「重试」并核对两端路径。已排队的文件和中断记录可恢复。目录逐层入队，尚未扫描的子目录和未保存的快速连接无法在重启后恢复。 |

「书签」中可点击「+ 分组」，再通过「编辑」为已有书签选组。选中分组后可以重命名或删除，删除只会将成员移回「未分组」。

「新建 S3 连接」可使用自定义参数或以下预设。切换厂商会清空连接参数和密钥，选择预设不会发出请求。保存后从书签连接。请按桶所在区域同时修改 Endpoint 和 Region，并使用对应服务的凭据。厂商预设不读取 AWS 环境或共享配置文件。

- [AWS S3](https://docs.aws.amazon.com/general/latest/gr/s3.html) 默认美国东部，使用 SigV4。
- [阿里云 OSS](https://help.aliyun.com/zh/oss/developer-reference/use-aws-sdks-to-access-oss) 默认杭州的 S3 兼容域名，使用 SigV4。
- [天翼云 OOS](https://www.ctyun.cn/document/10066310/10716876) 仅预设经典版 I 型中国大陆统一入口，签名区域为 `cn`，使用 [V4](https://www.ctyun.cn/document/10026693/10027129)。其他产品用自定义。
- [华为云 OBS](https://support.huaweicloud.com/intl/zh-cn/usermanual-obs/obs_41_0003.html) 默认北京四，仅支持 S3 兼容接口，以虚拟主机寻址，按现有客户端逻辑尝试 V4 和 V2。请核对[桶的兼容限制](https://support.huaweicloud.com/bestpractice-css/css_07_0001.html)。

在 SFTP 目录点击「终端」会通过系统 OpenSSH 客户端建立独立连接，可能再次要求认证。S3 不提供远程 Shell。

### 扩展连接与加密卷

**FTP 与 FTPS**　在「文件传输 → 新建 FTP 连接」保存主机、端口、用户名和目录，再从 FTP 分类双击书签。也可输入 `ftps://user@host/path`（默认显式 TLS，21）、`ftps-implicit://user@host/path`（隐式 TLS，990）或 `ftp://user@host/path`（明文，21）。两种 FTPS 都校验证书，失败不会退回明文。FTP 会明文发送密码和文件。请在连接时输入密码，书签和地址都不保存密码。需要下述 rclone 辅助程序，无需预先配置命名远端。

WebDAV、FTP、FTPS、SMB 和其他云存储也可通过 [rclone](https://rclone.org/overview/) 连接。先在终端运行 `rclone config` 配置远端。如果应用内置了辅助程序，也可在仓库根目录运行 `target/OreoTerm.app/Contents/Helpers/rclone config`。例如，远端命名为 `work` 后，在快速连接栏输入 `rclone://work/reports`。地址只填写配置名和路径。认证由 rclone 管理，连接时需能无交互读取配置。各后端的续传、权限和重命名能力可能不同。

在未连接的标签点「挂载卷…」可选择已有挂载目录。「Cryptomator…」可启动官方应用，创建或解锁保险库后，返回 OreoTerm 选择已解锁目录。导出和临时预览可能在保险库外留下明文。传输完成后请断开连接，并在 Cryptomator 中锁定保险库。

打包时可将 `OREOTERM_RCLONE_DIST` 指向包含 `rclone` 和 `README.txt` 的解压目录，例如 `OREOTERM_RCLONE_DIST=/path/to/rclone-dist ./scripts/build-macos.sh debug`。未指定时，重新打包会移除包内辅助程序。运行时依次查找 `OREOTERM_RCLONE` 指定的绝对路径、包内辅助程序、`/opt/homebrew/bin/rclone` 和 `/usr/local/bin/rclone`。原生 SFTP、S3 不依赖 rclone。

可选集成测试使用临时目录和回环服务。打包 rclone 后在仓库根目录运行下面的命令。显式 FTPS 测试需要安装 pyftpdlib 2.2 和 pyOpenSSL 的 Python 环境。

```sh
OREOTERM_TEST_PYTHON=/path/to/venv/bin/python \
OREOTERM_RCLONE="$PWD/target/OreoTerm.app/Contents/Helpers/rclone" \
cargo test -p proto-sftp --lib --locked rclone:: -- --include-ignored
```

## 传输行为

- 单向同步要求源目录已存在。使用 `--delete` 前先预演并检查计划。
- 下载或 SFTP 上传续传前会分块读回已传部分，增加网络流量。内容不匹配或协议明确不支持范围读取时会重新传输。
- 卸载失败会保留缓存以便重试。退出后可在 `~/Library/Caches/MySftp/vfs_cache/` 中查找对应挂载及 `RECOVERY.txt`。先把缓存文件复制到安全位置，与远端比对后手动恢复。
- S3 大对象支持并行范围下载。分片上传会在 `~/Library/Caches/MySftp/s3-uploads/` 保存检查点。中断后重试会校验本地分片，复用仍有效的已上传分片。主动取消会尝试中止分片上传。
- 右键 S3 对象可复制 SigV4 限时下载链接（15 分钟、1 小时或 24 小时），请仅向获准访问的人分享。「对象属性与版本…」可修改元数据和存储类型，或从历史版本复制恢复。可用操作取决于服务端和权限，复制可能产生费用并影响对象属性。
- S3 目录移动先复制键快照再删除原键，操作不具备原子性。移动期间请避免并发写入同名键。
- 集成测试需要回环套接字、PTY 和本地 NFS 挂载权限。运行 `cargo test --workspace --locked`。

## 工作区模块

| 模块 | 职责 |
| --- | --- |
| `app-gpui` | GPUI/Metal 界面、Alacritty 终端引擎、macOS 原生透明效果 |
| `proto-s3` | S3 兼容存储、SigV4/SigV2、分页、分片上传与流式 PUT |
| `core-vfs` | 通过本地 NFS 挂载实现按需编辑 |
| `core-model` | 远端路径、文件、POSIX 权限、书签、能力、传输记录和错误类型 |
| `core-proto` | 异步 ProtocolSession、InteractionHandler、供界面轮询的 TransferMetrics 和 RateLimiter |
| `proto-sftp` | 基于 russh 和 russh-sftp 的认证、远程操作及传输 |
| `core-pool` | 连接池、SFTP 多通道复用、自动重连、回收空闲会话 |
| `core-transfer` | 有界并发、临时文件续传、限速、目录同步、外部编辑监听 |
| `core-store` | SQLite WAL 书签、传输日志、历史、Cyberduck .duck 交换和 macOS 钥匙串 |
| `sftp-cli` | SFTP 与 S3 命令行客户端 |

## SFTP 能力

| 功能 | 模块 |
| --- | --- |
| SSH 配置支持 Host、HostName、Port、User、IdentityFile、IdentitiesOnly、IdentityAgent、ProxyJump、ProxyCommand 和 Include | `proto-sftp::ssh_config` |
| SSH Agent、OpenSSH/PEM/PKCS#8、用户证书、PuTTY .ppk、交互式多因素认证、密码和多阶段认证 | `proto-sftp::auth`、`key_loader` |
| known_hosts 首次信任及主机密钥变化检测 | `proto-sftp::known_hosts` |
| 并发流水线读写和 limits@openssh.com | `proto-sftp::transfer_io` |
| 流式目录、软链接解析、stat/lstat、递归 chmod、chown、utime、软硬链接及 posix-rename | `proto-sftp::remote_ops` |
| statvfs 或 df 查询配额、服务端复制、tar/zip 压缩解压、校验、查找、执行命令和启动终端 | `proto-sftp::remote_ops` |
| 连接池与 SFTP 通道复用 | `core-pool` |
| 断点续传、冲突处理、目录同步、限速和自动回传 | `core-transfer` |
| .duck 导入导出、SQLite WAL 和 macOS 钥匙串 | `core-store` |

## 快速测试

```sh
cargo test --workspace
cargo run -p sftp-cli -- --help
```
