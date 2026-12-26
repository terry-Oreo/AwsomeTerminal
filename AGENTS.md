# OreoTerm 项目规则

**简体中文** | [English](AGENTS.en.md)

## 更新后自动打包（必须执行）

每次修改 `crates/`、`ui-design/icon/` 或 `scripts/build-macos.sh` 中的代码或资源后，结束任务前必须自动执行以下流程：

1. 运行 `cargo check --workspace --all-targets --locked`（确保零错误、零警告）。
2. 运行相关测试；涉及核心逻辑、终端或跨模块改动时运行 `cargo test --workspace --locked`（若沙箱拦截 loopback/PTY/NFS 集成测试，再以沙箱外模式执行）。
3. 运行 `./scripts/build-macos.sh debug`（若脚本无执行权限则使用 `sh scripts/build-macos.sh debug`），重新构建并签名最新的 Debug 版 `target/OreoTerm.app`，同时清理旧的 `target/MySftp.app`。

## 产品与交互约束

- **名称与图标**：桌面应用名称为 **OreoTerm**，打包产物为 `target/OreoTerm.app`；`.app` 图标使用 `ui-design/icon/AppIcon.icns`，非 `.app` 运行（如 `cargo run`）使用 `ui-design/icon/AppIcon-1024x1024.png`。不要修改 `core-store` 数据库路径或 Keychain service 名（`io.mysftp.credentials`），以保持历史书签、密钥与 `terminal.json` 兼容。
- **终端设置与顶栏**：快捷键、背景透明度、磨砂强度与左右/上下分屏统一收纳在 macOS 菜单栏 **OreoTerm → 设置…（`⌘,`）** 内，禁止在终端顶栏右上角常驻分屏/透明度/磨砂按钮。
- **文件传输**：
  - 书签栏不得常驻，仅通过弹窗按需打开，并按协议分类管理（`全部` / `SFTP` / `S3` / `SSH Config`），支持分类内新建、编辑与从 SSH Config 收藏。
  - 支持多 tab 文件传输，各 tab 保持独立连接与目录状态。
  - 传输进度使用右下角悬浮的可显示/隐藏小窗（通过工具栏「传输进度」或 `⌘J` 手动开关，点击「隐藏」关闭），不得在底部停靠或开始传输时强行自动弹出。

## Git 提交与推送

- 每完成并验证一个独立功能（`feat`）或缺陷修复（`fix`），立即执行一次本地 `git commit`，无需等待用户提醒。
- 每次提交只包含该项改动及其相关测试和文档。提交信息使用 `feat(范围): 摘要` 或 `fix(范围): 摘要`。
- 仅在用户明确要求时执行 `git push`。
