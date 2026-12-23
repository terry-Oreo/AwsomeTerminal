# OreoTerm 与 Cyberduck 文件传输功能对照

**2026-12-23 更新**　下文保留当时的对照结果。现已支持同名文件内容比较、双向冲突选择、目录重扫恢复、多选并发和边扫描边传输。见[传输行为](../README.md#传输行为)。

**简体中文** | [English](cyberduck-gap-analysis.en.md)

核对日期为 2026-12-20，基准为 OreoTerm `3e2b8f0` 和 Cyberduck 官方桌面文档。范围限于 macOS 文件传输界面，单独的 CLI 功能和 Mountain Duck 不计入。操作步骤见[使用说明](../README.md#文件传输标签)。

**本轮变化**　多选、冲突提示、同步预览、排队文件恢复和 S3 分片续传已实现。日常使用 SFTP 和 S3，下一步优先改进重复传输时的冲突处理、任务恢复和大目录传输。经常使用多家云盘的团队，更需要应用内登录和各服务的管理功能。

“已覆盖”限于表中列出的动作。“部分覆盖”表示可以完成主要操作，但有明确限制。“外部接入”表示需要其他工具或外部配置。每行链接分别指向 Cyberduck 官方说明和 OreoTerm 实现。

## 日常操作

| 工作流与 Cyberduck 依据 | OreoTerm 现状 | 仍有的差异 | 源码 |
| --- | --- | --- | --- |
| [多选与文件操作](https://docs.cyberduck.io/cyberduck/transfer/) | **已覆盖**　⌘ / Shift 多选、全选可见行、批量下载、移动、删除和修改 POSIX 权限。支持另存为、默认下载目录、删除确认和拖到 Finder。 | 拖到 Finder 已接入 macOS 文件承诺接口，尚未在 Finder 中实测。 | [browser_state.rs](../crates/app-gpui/src/browser_state.rs) · [finder.rs](../crates/app-gpui/src/finder.rs) |
| [SFTP 与编辑](https://cyberduck.io/) | **已覆盖**　支持 SSH Agent、证书、ProxyJump、ProxyCommand、外部编辑器保存回传，可从当前目录打开 SSH 终端。 | 终端另开 SSH 连接，可能再次认证。 | [ssh_config.rs](../crates/proto-sftp/src/ssh_config.rs) · [bridge.rs](../crates/app-gpui/src/bridge.rs) |
| [搜索与预览](https://cyberduck.io/) | **部分覆盖**　当前目录过滤、`re:` 正则、回车递归、Esc 取消、空格 Quick Look。 | 预览先下载临时副本。搜索逐层列目录，Cyberduck 对 S3 等服务可调用搜索 API。 | [search.rs](../crates/app-gpui/src/app/search.rs) · [relay.rs](../crates/app-gpui/src/app/relay.rs) |
| [书签管理](https://docs.cyberduck.io/cyberduck/bookmarks/) | **部分覆盖**　按协议分类、SSH Config 收藏和 `.duck` 导入。存储层支持导出。 | 传输页缺少自定义标签分组、书签过滤和 `.duck` 导出入口。 | [app.rs](../crates/app-gpui/src/app.rs) · [duck_bookmark.rs](../crates/core-store/src/duck_bookmark.rs) |

## 批量传输与同步

| 工作流与 Cyberduck 依据 | OreoTerm 现状 | 仍有的差异 | 源码 |
| --- | --- | --- | --- |
| [同名冲突](https://docs.cyberduck.io/cyberduck/transfer/) | **部分覆盖**　显示大小和时间，可跳过、保留两份、续传、覆盖，支持本批剩余项应用同一操作。 | 缺少整批冲突清单逐项勾选、自动按校验值或时间比较，以及重命名目标旧文件。 | [conflicts.rs](../crates/app-gpui/src/conflicts.rs) · [manager.rs](../crates/core-transfer/src/manager.rs) |
| [目录同步](https://docs.cyberduck.io/cyberduck/sync/) | **部分覆盖**　上传、下载、双向同步均可预览和勾选，不执行删除。默认按大小和时间比较。 | 同步界面未开放核心层的 SHA-256 比较。Cyberduck 在可用时使用校验值。两者的桌面同步都需要手动触发。 | [synchronize.rs](../crates/app-gpui/src/app/synchronize.rs) · [sync.rs](../crates/core-transfer/src/sync.rs) |
| [队列恢复](https://docs.cyberduck.io/cyberduck/transfer/) | **部分覆盖**　暂停、取消、重试。已保存书签的排队文件和中断项可在重连后通过 ⌘J 恢复。 | 未扫描子目录和未保存连接不在重启恢复范围内。Cyberduck 可在重启后查看待处理和已完成任务，并选择续传或从头重传。 | [activity.rs](../crates/app-gpui/src/activity.rs) · [db.rs](../crates/core-store/src/db.rs) |
| [并发与大目录](https://docs.cyberduck.io/cyberduck/transfer/) | **部分覆盖**　全局并发 1–32，默认 4。目录内文件分组并发，顶层多选任务逐项等待。 | 缺少按书签配置连接策略、边列目录边传输的选项。Cyberduck 的边列目录边传输需要 9.7 或更高版本，默认仅下载开启。 | [app.rs](../crates/app-gpui/src/app.rs) · [manager.rs](../crates/core-transfer/src/manager.rs) |
| [限速与排除](https://docs.cyberduck.io/cyberduck/transfer/) | **部分覆盖**　上传与下载分别设置共享限速，可启用传输后 SHA-256 校验。 | 缺少单任务限速和可保存的传输排除规则。文件列表的搜索正则不会排除上传或下载内容。 | [limits.rs](../crates/app-gpui/src/app/limits.rs) · [manager.rs](../crates/core-transfer/src/manager.rs) |
| [跨连接复制](https://docs.cyberduck.io/cyberduck/copy/) | **部分覆盖**　跨标签 ⌘C / ⌘V 通过本机临时目录逐个中转，不复制符号链接。同一 S3 会话已有服务端复制。 | 跨标签不会自动选用服务端复制。Cyberduck 在适用的 S3、WebDAV、SMB 等连接上支持服务端复制，SFTP 也需中转。 | [relay.rs](../crates/app-gpui/src/app/relay.rs) · [session.rs](../crates/proto-s3/src/session.rs) |

## 云存储、协议与加密

| 工作流与 Cyberduck 依据 | OreoTerm 现状 | 仍有的差异 | 源码 |
| --- | --- | --- | --- |
| [S3 大文件](https://docs.cyberduck.io/protocols/s3/) | **已覆盖**　满足阈值、ETag 和并发条件时分段下载。分片上传中断后，可校验并复用已完成的分片。 | 主动取消会尝试终止分片上传。远端缺少可用校验值时，SHA-256 校验可能重新读取整个对象。 | [session.rs](../crates/proto-s3/src/session.rs) · [checkpoint.rs](../crates/proto-s3/src/checkpoint.rs) |
| [S3 对象与分享](https://docs.cyberduck.io/protocols/s3/) | **部分覆盖**　可生成 15 分钟、1 小时或 24 小时的 SigV4 下载链接，编辑元数据和五种存储类型，查看并复制恢复历史版本。 | 缺少历史版本删除、Glacier 归档取回和多云原生分享。恢复旧版本和取回归档对象是不同操作。 | [properties.rs](../crates/proto-s3/src/client/properties.rs) · [object.rs](../crates/app-gpui/src/app/object.rs) |
| [AWS 身份与桶管理](https://docs.cyberduck.io/protocols/s3/) | **缺少专项入口**　支持访问密钥、会话令牌、环境变量和 AWS 共享配置中的静态凭据，可创建、删除桶。 | 缺少 IAM Identity Center 登录、STS AssumeRole、桶版本控制开关、生命周期、ACL 和 KMS 配置界面。 | [config.rs](../crates/proto-s3/src/config.rs) · [client.rs](../crates/proto-s3/src/client.rs) |
| [扩展协议与云盘](https://cyberduck.io/) | **外部接入**　WebDAV、FTP、FTPS、SMB 和更多云盘经 rclone 配置后，用 `rclone://work/reports` 连接。 | 缺少应用内创建远端、浏览器授权和按服务管理连接的流程。扩展后端可用操作取决于服务。 | [rclone.rs](../crates/proto-sftp/src/rclone.rs) · [bridge.rs](../crates/app-gpui/src/bridge.rs) |
| [Cryptomator](https://docs.cyberduck.io/cyberduck/cryptomator/) | **外部接入**　可启动官方应用并选择已解锁的挂载目录。导出和临时预览可能在保险库外留下明文。 | Cyberduck 内置兼容保险库的创建和访问。OreoTerm 依赖官方应用管理解锁和锁定。 | [vault.rs](../crates/app-gpui/src/app/vault.rs) · [rclone.rs](../crates/proto-sftp/src/rclone.rs) |

## 下一轮建议

1. **P0 · 降低误覆盖风险。** 在一个窗口列出整批冲突，开放校验值比较，标出目标端修改时间更晚的文件，并允许重命名旧文件。当前双向同步中，时间相同但大小不同会优先上传本地文件。大小相同且修改时间相差不超过两秒时，即使内容不同也可能被跳过。
2. **P1 · 恢复整批任务。** 保存选中的根目录和未完成部分，重启后保留已完成历史，核对目标后可整批重试或从头重传。
3. **P1 · 减少等待和临时磁盘占用。** 让多选的独立文件并发传输，目录枚举与传输并行。跨标签时先判断能否服务端复制。记录从发起任务到首个文件开始传输的等待时间、总耗时和临时磁盘占用峰值。
4. **P2 · 按使用场景扩展。** AWS 团队优先补 SSO、角色切换和归档取回。多云用户优先补账号配置和分享链接。加密存储场景单独评估直接访问保险库。

## 核验范围

本次核对源码和文档。该版本此前工作区回归通过 128 项，另用包内辅助程序验证了本地目录、WebDAV、FTP 和显式 FTPS。[S3 集成测试](../crates/proto-s3/tests/s3_integration.rs)使用模拟服务。真实 AWS、SMB、保险库解锁和拖到 Finder 仍需端到端验证。未进行两款软件的同机性能测试。
