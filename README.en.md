# OreoTerm

[简体中文](README.md) | **English**

OreoTerm is a Rust terminal for macOS with an integrated SFTP and S3 browser. The desktop app opens a local login shell in a PTY. Each tab or split owns its own process and scrollback. The file browser and its backend are initialized when you open **File Transfer**.

The app starts in Simplified Chinese. Open **OreoTerm → 设置… (⌘,) → 配置与外观 → 语言** and choose **English**. Switch back in **Settings → Appearance → Language**. The language applies to all windows and persists across restarts. Terminal output, server responses, file names and custom labels keep their original text.

[Feature comparison](docs/iterm2-gap-analysis.en.md) · [Plugin proposal](docs/plugin-system.en.md) · [Design reference](ui-design/README.en.md) · [Project rules](AGENTS.en.md) · [MIT license](LICENSE)

## Run on macOS

```sh
cargo run --locked -p app-gpui
```

Use `scripts/build-macos.sh` to create a locally signed debug bundle at `target/OreoTerm.app`. Pass `release` for an optimized build. The bundle is for local use and is not notarized.

## Terminal controls

Choose **OreoTerm → Settings…** (⌘,) to open the independent macOS settings window. Repeating the shortcut brings the same window forward. Use **Done**, ⌘W, or the red close button to return to the terminal. Esc first cancels a field edit, font search, or shortcut recording.

- **Appearance** manages profiles, host and path matching, transparency, blur, color schemes, background images and ANSI background opacity.
- **Text & Cursor** includes font search, a monospace filter, non-ASCII font selection, font size, scrollback (1,000–200,000 lines), cursor style and blinking.
- **Panes & Sessions** controls the main terminal's split layout and session restoration.
- **MCP** lets you [share open local and SSH panes with AI](#share-terminals-over-mcp).
- **Shortcuts** lets you customize eight commands using ⌘ or ⌘⇧ plus a letter.

The **Background transparency** slider ranges from 0% (opaque) to 100% (clear). The default is 22%. Text, the cursor, and explicit ANSI background colors retain their opacity by default. **Native blur strength** enables macOS background blur with adjustable strength. Settings are stored in `~/Library/Application Support/MySftp/terminal.json`.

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
| ⌥⌘S | Toggle the SSH sidebar on either page |
| ⌘J | Show or hide transfer progress on either page |

**SSH sidebar** opens on the left by default. Move it to the right in Settings → Panes & Sessions. Both pages share SFTP bookmarks and `~/.ssh/config` aliases. Choose SSH or SFTP next to a host to open a new tab. Choose Manage to edit bookmarks. System OpenSSH may prompt for separate authentication.

**Resource charts** show CPU, RAM and swap usage plus network receive and transmit rates under each visible pane. Sampling runs every three seconds. Linux and macOS hosts must allow an extra command channel on the existing SSH connection. Open a terminal from the sidebar or SFTP, or use a standard interactive system `ssh` login from local zsh or bash. Custom SSH wrappers or multiplexing restrictions may make metrics unavailable.

**Session history** opens at the cursor with ⌘R for commands or ⌘⇧H for pastes. Type to filter, switch lists with Tab, select with ↑↓, insert with Return or dismiss with Esc. Review multiline pastes before sending with ⌘↵. Each pane keeps up to 300 commands and 50 pastes in memory. Without shell integration, remote history relies on common prompts and echoed commands. If a custom prompt causes missed entries, press ⌘⇧I at an empty remote zsh or bash prompt and follow the instructions.

Drag to select, double-click to select a word, or triple-click to select a line. Hold Shift while selecting/scrolling to override mouse reporting in Vim/tmux. Drag local files onto a local pane to insert shell-quoted paths, or onto an SSH pane to upload to the remote working directory. Inferred SSH sessions or an unknown directory require confirmation. Dropping onto the file browser uses its displayed directory.

Local `zsh`, `bash`, and `fish` shells automatically emit OSC markers for current directory, command history, exit status, long-running command notifications (≥ 5s), and SSH host detection. When **恢复Terminal会话与窗口布局** is enabled in Settings, quitting persists window bounds, split trees, and profiles in `workspace.json` and keeps detached PTY helper processes alive (in-memory replay buffer, up to 24 hours). Closing an individual pane still terminates its process.

See the [iTerm2 feature comparison](docs/iterm2-gap-analysis.en.md) and the [plugin architecture proposal](docs/plugin-system.en.md). Third-party plugins are still in the design phase.

## Share terminals over MCP

Open **OreoTerm → Settings… (⌘,) → MCP**. Pick a transport supported by your local MCP client. Both work with existing local and SSH panes and retain their login, environment, working directory and foreground program.

| Client setup | Configuration |
| --- | --- |
| stdio with a config file | Click **Generic JSON** (root key `mcpServers`), **VS Code** (`servers`) or **Codex TOML** (`mcp_servers`). Merge the snippet into the client configuration. Copy it again if you move the app. |
| stdio with manual fields | Set the name to `oreoterm`. Use **Copy path** for the executable and enter `--mcp` as a separate argument. Leave HTTP off. |
| Streamable HTTP | Click **Start local server** and copy the URL into the client. Use **Copy token** for the Bearer Token field or set the header `Authorization: Bearer <token>`. Keep the token out of URLs and source control. |

HTTP is off by default and listens only on `127.0.0.1`. Each start allocates a temporary port and a new token. Stopping the server or quitting OreoTerm invalidates the token. Copy the new URL and token after restarting. Agents running in the cloud or on another computer cannot reach this loopback address directly.

Find a pane by its tab and pane numbers, such as `2.1`. Choose **Read only** to share screen text and scrollback, or **Read & write** to allow keystrokes and commands. The tab badge shows the highest permission in that tab, `MCP R` or `MCP RW`. Reload the client's MCP server and try “List shared OreoTerm sessions and read the last 20 lines of tab 2, pane 1. Don't type anything yet.”

| Tool | Usage |
| --- | --- |
| `list_sessions` | List live shared panes with their `session_id`, tab and pane numbers, host hint and write permission. |
| `read_terminal` | Provide `session_id` and optional `lines` (1–500, default 80). Returns up to 64 KiB of recent plain text without scrolling the pane. |
| `send_input` | Provide `session_id` and `text` (up to 16 KiB). Set `submit: true` to append Enter. Newlines and control characters act as keystrokes even with the default `false`. Success means input was queued. Read the screen again to check the result. |

**Access scope**　Sharing is off by default. Other local processes running as the same macOS user can access shared panes through a private Unix socket. Check earlier scrollback for sensitive content before sharing. Host names and titles can come from terminal output. Verify the prompt before typing. Access follows the pane, so nested SSH sessions or tmux can change the input target.

Choose **Off** to revoke access. Closing a pane, ending its shell, quitting the app or detecting a switch between local and SSH also revokes access. Share restored panes again and request fresh IDs. When the last share ends, the Unix socket used by stdio closes. If HTTP is enabled, clients can still discover tools and will see an empty session list. **Stop server** stops HTTP only. Choose **Off** on each shared pane to revoke all access. Only one OreoTerm instance can share panes at a time.

<details>
<summary>Verify MCP interoperability as a developer</summary>

OreoTerm supports both the legacy `initialize` handshake and modern `server/discover`. This test uses the official TypeScript SDK to check stdio and Streamable HTTP, including access control on a temporary read-only pane. It requires Node.js and npm. The SDK stays under `target`.

```sh
npm install --prefix target/mcp-interop --ignore-scripts @modelcontextprotocol/sdk@1.32.3
cargo build --locked -p app-gpui
cargo test --locked -p app-gpui --bin app-gpui typescript_sdk_interop -- --ignored --nocapture
```

</details>

## File transfer tabs

Use **＋ New Connection** or ⌘T on the file transfer page to open another connection. Each tab keeps its own login prompts, directory, filter and selection. **Bookmarks** opens a categorized popup for saved **SFTP** and **S3** connections, **`~/.ssh/config`** aliases, and active mounts, with per-protocol tabs, in-popup create/edit/delete, and one-click saving from SSH aliases. Select a host to connect in the current tab, or press Esc to dismiss the popup.

Use **Transfers** or ⌘J to toggle the floating panel manually. Starting a transfer leaves it hidden if it was hidden. It shows all running file transfers and up to 40 recent results across tabs. Hide the panel, switch to the terminal or close a transfer tab to leave started transfers running while the app remains open. Use **Cancel** on a running file to cancel its transfer. The window also shows **Mounts**. Concurrent GUI downloads targeting the same local name are rejected while the first download is active.

In an SFTP directory, **Terminal** opens a new tab with the system OpenSSH client. It starts a separate SSH connection and may prompt for authentication. S3 has no remote shell.

## Transfer behavior

- Single-direction sync requires an existing source directory. Review a dry run before using `--delete`.
- Before resuming a partial download or SFTP upload, OreoTerm reads back the existing prefix in chunks. This costs additional network traffic. A mismatched prefix or unsupported range read causes a fresh transfer.
- A failed unmount keeps cached files for retry. If the app exits, check `~/Library/Caches/MySftp/vfs_cache/` for the affected mount and its `RECOVERY.txt` index. Copy the retained blobs to a safe location and compare them with the remote files before restoring. Recovery after exit is manual.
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
