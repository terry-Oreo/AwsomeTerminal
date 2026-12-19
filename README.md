# OreoTerm

OreoTerm is a Rust terminal for macOS with an integrated SFTP and S3 browser. The desktop app opens a local login shell in a PTY. Each tab or split owns its own process and scrollback. The file browser and its backend are initialized when you open **文件传输**.

## Run on macOS

```sh
cargo run --locked -p app-gpui
```

Use `scripts/build-macos.sh` to create a locally signed debug bundle at `target/OreoTerm.app`. Pass `release` for an optimized build. The bundle is for local use and is not notarized.

## Terminal controls

Open **OreoTerm → 设置…** (⌘,) in the macOS menu bar. **外观与分屏** houses transparency/blur strength, color schemes, background images, ANSI background opacity, font family & non-ASCII font picker (with live search and monospace filter), font size, configurable scrollback (`1,000`–`200,000` lines), cursor style/blink, side-by-side / vertical split controls, independent profiles (defaults: **本地**, **远端**, **演示**; add, rename, or delete custom profiles), host/path auto-matching rules, and session restoration. **快捷键** lets you customize eight commands using ⌘ or ⌘⇧ plus a letter.

The **背景透明度** slider ranges from 0% (opaque) to 100% (clear). The default is 22%. Text, the cursor, and explicit ANSI background colors retain their opacity by default. **背景磨砂** enables macOS background blur with adjustable strength. Settings are stored in `~/Library/Application Support/MySftp/terminal.json`.

| Default shortcut | Action |
| --- | --- |
| ⌘U | Toggle transparency and restore the previous level |
| ⌘T / ⌘W | New tab / close active pane or tab on the current page |
| ⌘1 … ⌘9 | Select tab |
| ⌘D / ⌘⇧D | Split active pane side by side / stack vertically (nested split tree with draggable dividers) |
| ⌘↵ | Maximize or restore the active pane |
| ⌘[ / ⌘] | Focus previous / next pane |
| ⌘F | Find in scrollback (`.*` regex via ⌘E, `Aa` case via ⌘I, match count, Return backward, Shift+Return forward, Esc exits) |
| ⌘⇧G | Global search across all tabs and panes (with regex & case toggles) |
| ⌘⇧C | Toggle Vi-style Copy Mode (`hjkl`, `w/b/e`, `0/^/$`, `H/M/L`, `g/G`, `v/V/Ctrl+V`, `/`, `n/N`, `y`, `Esc`) |
| ⌘R / ⌘⇧P / ⌘; | Command history / Directory history / Word completion |
| ⌘⇧H / ⌘⇧V | Paste history / Edit clipboard before paste (⌘↵ confirms) |
| ⌘⇧↑ / ⌘⇧↓ / ⌘⇧L | Jump to previous/next prompt / select last command output |
| ⌘A / ⌘C / ⌘V / ⌘K | Select all / copy selection / paste / clear screen |
| ⌘+ / ⌘− / ⌘0 | Increase / decrease / reset font size |
| ⌘+Click | Open URLs, local files/paths, or remote paths in SFTP |
| ⌘⇧I / ⌘⇧O | Insert shell integration hook on SSH / open current remote directory in SFTP |
| ⌘⇧F | Switch between terminal and file transfer |
| ⌘J | Show or hide transfer progress on either page |

Drag to select, double-click to select a word, or triple-click to select a line. Hold Shift while selecting/scrolling to override mouse reporting in Vim/tmux. Drag local files onto a local pane to insert shell-quoted paths, or onto an SSH pane (or the file browser) to upload them directly.

Local `zsh`, `bash`, and `fish` shells automatically emit OSC markers for current directory, command history, exit status, long-running command notifications (≥ 5s), and SSH host detection. When **恢复终端会话与窗口布局** is enabled in Settings, quitting persists window bounds, split trees, and profiles in `workspace.json` and keeps detached PTY helper processes alive (in-memory replay buffer, up to 24 hours). Closing an individual pane still terminates its process.

See the [iTerm2 feature comparison and priorities](docs/iterm2-gap-analysis.md) for current coverage and remaining Stage 3 work.

## File transfer tabs

Use **＋ 新连接** or ⌘T on the file transfer page to open another connection. Each tab keeps its own login prompts, directory, filter and selection. **书签** opens a categorized popup for saved **SFTP** and **S3** connections, **`~/.ssh/config`** aliases, and active mounts, with per-protocol tabs, in-popup create/edit/delete, and one-click saving from SSH aliases. Select a host to connect in the current tab, or press Esc to dismiss the popup.

**传输进度** shows all running file transfers and up to 40 recent results across tabs. Hide the panel, switch to the terminal or close a transfer tab to leave started transfers running while the app remains open. Use **取消** on a running file to cancel its transfer. The window also shows **挂载动态**. Concurrent GUI downloads targeting the same local name are rejected while the first download is active.

In an SFTP directory, **终端** opens a new tab with the system OpenSSH client. It starts a separate SSH connection and may prompt for authentication. S3 has no remote shell.

## Transfer behavior

- Single-direction sync requires an existing source directory. Review a dry run before using `--delete`.
- SFTP supports offset-based transfers. S3 supports ranged downloads. For uploads, `--resume` skips matching objects after checksum comparison and re-uploads changed objects in full. Interrupted multipart upload IDs are not persisted.
- S3 directory moves copy a snapshot of keys before deleting those keys. Moves are not atomic. Avoid concurrent writes to the same keys during a move.
- Run `cargo test --workspace --locked` with loopback sockets, PTYs, and local NFS mounting available for integration tests.

## Workspace Crates

- `crates/app-gpui` uses GPUI/Metal, Alacritty's Rust terminal engine and native macOS transparency.
- `crates/proto-s3` implements S3-compatible storage with SigV4/SigV2, pagination, multipart uploads and streaming PUT.
- `crates/core-vfs` provides on-demand folder editing through a local NFS mount.
- `crates/core-model`: UI-agnostic domain types (`RemotePath`, `FileEntry`, `PosixPermissions`, `Bookmark`, `Capabilities`, `TransferRecord`, `CoreError`).
- `crates/core-proto`: Unified `ProtocolSession` async trait, `InteractionHandler`, lock-free `TransferMetrics` for VSync UI polling, and `RateLimiter`.
- `crates/proto-sftp`: Full Cyberduck-grade SFTP engine on `russh` + `russh-sftp` (SSH Agent, OpenSSH/PEM/PPK keys & certificates, Keyboard-Interactive MFA, partial-auth chains, `~/.ssh/config`, multi-hop `ProxyJump`, `ProxyCommand`, `known_hosts` TOFU/MITM checks, pipelined concurrent I/O, OpenSSH extensions, remote exec helpers).
- `crates/core-pool`: Connection pool, multi-channel SFTP multiplexing, auto-reconnect, and idle session reaper.
- `crates/core-transfer`: Bounded concurrent transfer queue, `.part` atomic resume, rate limiting, directory tree sync (`plan_sync`/`execute_sync`), and external editor file watcher (`ExternalEditorSession`).
- `crates/core-store`: SQLite WAL persistence (bookmarks, transfer journal, history), Cyberduck `.duck` XML plist import/export, and macOS Keychain credential storage.
- `crates/sftp-cli`: SFTP and S3 CLI client.

## SFTP Features

| Feature | Crate / Module |
| --- | --- |
| `~/.ssh/config` (`Host`, `HostName`, `Port`, `User`, `IdentityFile`, `IdentitiesOnly`, `IdentityAgent`, `ProxyJump`, `ProxyCommand`, `Include`) | `proto-sftp::ssh_config` |
| Auth: SSH Agent, OpenSSH/PEM/PKCS#8 keys, User Certs (`-cert.pub`), PuTTY `.ppk`, Keyboard-Interactive MFA, Password, Partial-Auth chains | `proto-sftp::auth`, `proto-sftp::key_loader` |
| `known_hosts` TOFU & MITM key-change detection | `proto-sftp::known_hosts` |
| Pipelined concurrent SFTP read/write + `limits@openssh.com` | `proto-sftp::transfer_io` |
| Directory streaming (`list_stream`), symlink resolution, `stat`/`lstat` | `proto-sftp::remote_ops` |
| POSIX permissions (`chmod` recursive + dirs/files filter), `chown`, `utime`, `symlink`, `hardlink`, `posix-rename` | `proto-sftp::remote_ops` |
| Quota (`statvfs@openssh.com` + `df` fallback), server-side `cp`, `tar`/`zip` compress & uncompress, checksums, `find`, remote `exec`, terminal launch args | `proto-sftp::remote_ops` |
| Connection pool & SFTP channel multiplexing | `core-pool` |
| Interrupted transfer `.part` resume, conflict policies, directory sync, bandwidth throttling, external editor auto-upload | `core-transfer` |
| `.duck` bookmark import/export, SQLite WAL journal, macOS Keychain | `core-store` |

## Quick Start

```bash
cargo test --workspace
cargo run -p sftp-cli -- --help
```
