# OreoTerm

[简体中文](README.md) | **English**

OreoTerm is a Rust terminal for macOS and Windows with an integrated SFTP and S3 browser. The desktop app opens a local shell in a PTY. Each tab or split owns its own process and scrollback. The file browser and its backend are initialized when you open **Files**.

The app starts in Simplified Chinese. Open **OreoTerm → 设置… (⌘,) → 配置与外观 → 语言** and choose **English**. Switch back in **Settings → Appearance → Language**. The language applies to all windows and persists across restarts. Terminal output, server responses, file names and custom labels keep their original text.

[iTerm2 comparison](docs/iterm2-gap-analysis.en.md) · [Cyberduck comparison](docs/cyberduck-gap-analysis.en.md) · [Plugin proposal](docs/plugin-system.en.md) · [Design reference](ui-design/README.en.md) · [Project rules](AGENTS.en.md) · [MIT license](LICENSE)

## Download and run

Choose the package for your platform on [GitHub Releases](https://github.com/terry-Oreo/AwsomeTerminal/releases/latest). The release includes `SHA256SUMS.txt` for verification. The macOS builds target Apple Silicon only.

### Windows x64

Extract the entire ZIP and start `OreoTerm.exe`. Keep `rclone.exe` beside it. Use Windows 10 version 1809 or later, preferably an up-to-date Windows 11 installation. OreoTerm looks for PowerShell 7 in the standard installation directory and falls back to Windows PowerShell. SSH terminals use the OpenSSH Client optional feature.

- Open Settings using the toolbar or Ctrl+Comma. For the macOS shortcuts below, use Ctrl+Shift for ⌘, Ctrl+Alt+Shift for ⇧⌘ and Ctrl+Alt for ⌥⌘. Use Ctrl+Shift+T for a new tab, Ctrl+Shift+D to split, Ctrl+Shift+C to copy and Ctrl+V to paste. Ctrl+C and Ctrl+D remain shell controls.
- Ctrl-click a local terminal path to reveal it in Explorer. Press Space in Files for a text preview. Settings and bookmarks live in `%LOCALAPPDATA%\MySftp`. Saved passwords use Windows Credential Manager.
- Windows supports local folders and mounted volumes. Finder drag-out, Quick Look, on-demand NFS folder mounts, the global hotkey and SSH control-socket resource sampling are macOS features.

For development, install stable Rust MSVC, the Visual Studio C++ desktop build tools and a Windows SDK with `fxc.exe`. Run `cargo run --locked -p app-gpui`. To build the portable ZIP with rclone in `target/release-dist`, run `./scripts/package-windows-release.ps1` in PowerShell 7.

### macOS

```sh
cargo run --locked -p app-gpui
```

Use `scripts/build-macos.sh` to create a locally signed debug bundle at `target/OreoTerm.app`. Pass `release` for an optimized build. The bundle is for local use and is not notarized.

## Terminal controls

Choose **OreoTerm → Settings…** (⌘,) to open the independent macOS settings window. Repeating the shortcut brings the same window forward. In Settings, use the magnifier or ⌘⇧F to find an option in Chinese or English. Return jumps to its control or opens its color editor. Click **Save** for input mappings and confirm color edits. Other changes save automatically. Click the red close button at the top left of the macOS title bar or press ⌘W to close Settings. Esc first cancels a field edit, font search, or shortcut recording.

- **Appearance** controls interface appearance, language, tab profiles, built-in schemes, defaults, host and path matching, background images, transparency, blur and ANSI background opacity.
- **Colors** lets you customize 48 colors across the interface, terminal and ANSI palette.
- **Text & Cursor** includes font search, a monospace filter, non-ASCII font selection, font size, scrollback (1,000–200,000 lines), cursor style and blinking.
- **Panes & Sessions** controls the main terminal's split layout and session restoration.
- **Status Bar** controls the visible fields, resource metrics, charts and bar height.
- **MCP** lets you [share all or selected tabs with local clients](#share-terminals-over-mcp).
- **Shortcuts** lets you customize 290 actions and the global shortcut, or map a key combination to text or a key sequence.

### Tab profiles and colors

In **Settings → Appearance**, select a **Tab profile** and a built-in scheme. Tabs using the same profile share edits. Check the tab count and defaults before editing. **Copy for This Tab** pins an independent copy without automatic matching rules. Choose a replacement before deleting a profile. You can undo the deletion immediately.

New installations use **Graphite** for local tabs and **Deep Sea** for SSH connections. **Warm Night** offers a larger 19 pt font. Upgrades replace legacy preset names with their scheme names and preserve saved profiles and custom names.

- **New tabs**　Choose separate defaults for **New local tabs** and **New SSH connections**. Pressing ⌘T from an SSH session opens a local tab using the local rules. Splits keep the current tab’s profile. Restored tabs keep their saved profiles.
- **Automatic matching**　Expand **Profile name and matching** to enter hosts such as `prod-*, *.internal` or directories such as `~/work, /srv/app`. Use an exact hostname or a pattern with `*`. OreoTerm checks hosts first, then paths including subdirectories. The first match in each pass wins. Leaving a matching directory restores the prior profile. Pin your choice to suspend matching and unpin it to evaluate rules again.
- **Built-in schemes**　Dark schemes include Graphite, Obsidian, Deep Sea, Warm Night, Starlit Night, Pine Moon, Wisteria Rain and Desert Dusk. Light schemes include Paper, Bamboo Dew, Apricot Linen, Cherry Mist and Alpine Snow.

In **Settings → Colors**, click a swatch, enter `#RRGGBB` or drag the RGB sliders, then confirm the change. You can reset one color or choose **Reset Group** and confirm.

| Group | What you can change |
| --- | --- |
| Interface (23 colors) | Window and panel backgrounds, sidebar and toolbar, active tab, text, buttons, focus, selection, hover, borders, status indicators, folders, symlinks and more |
| Terminal (9 colors) | Background, text, link underline, and separate background and text colors for the cursor, copy-mode cursor and selection |
| ANSI (16 colors) | Eight standard and eight bright colors, with an option to use bright colors for bold text |

Each profile saves edits separately for each scheme. Switching back to a scheme restores your edits. Interface colors are saved independently for **Light**, **Dark** and **Match terminal**. New installations use **Match terminal**. To try the new look on an existing profile, choose **Graphite** and **Match terminal** in **Settings → Appearance**.

**Colors → ANSI** shows ratios against the opaque base and flags values below 4.5 to 1. **Enhance text contrast** adjusts displayed text and ANSI foregrounds on the default background. Saved color values stay intact.

New local and SSH profiles default to Hack Nerd Font Mono at 14 pt with a blinking block cursor. If the font is missing, OreoTerm uses an available monospace font. **Background transparency** ranges from 0% (opaque) to 100% (clear) and defaults to 0%. Text, the cursor and explicit ANSI background colors retain their opacity by default. You can also adjust the strength of macOS background blur. Settings are stored in `~/Library/Application Support/MySftp/terminal.json`.

### Customize shortcuts

1. Press **⌘,** and choose **Shortcuts** in the Settings toolbar. Press ⌘F to search for an action or shortcut.
2. Click the key or **Unassigned** beside an action. Press ⌘ with a letter, digit, common punctuation key, arrow, Return, Space or F1–F20. Add ⌃, ⌥ or ⇧ as needed. macOS may intercept some combinations.
3. Changes save to `terminal.json` and apply across windows. The eight original bindings migrate automatically. A conflict leaves the existing binding in place and identifies the action using it. While recording, press Esc to cancel or Delete to clear. To swap two shortcuts, clear one first.
4. Use **Modified only** to review changes. The curved arrow restores one action. **Restore Defaults** resets actions and disables the global shortcut while keeping your input mappings. If a mapping uses a default shortcut, change that mapping first.

Search the 22 groups by English or Chinese name, group, or shortcut. Try `Terminal History`, `连接书签`, or `cmd+d`. The terminal and file browser share the ⌘1–9 tab bindings. You can reassign Settings, Quit, Debug Mode and Minimize. The **OreoTerm → Settings…** menu remains available even when its shortcut is cleared.

- **Focus** determines which command runs. For example, ⌘Return maximizes a pane in the terminal and confirms a paste in the paste editor. These bindings are independent. File actions depend on the active connection, protocol and selection. Transfer commands require focus in the progress panel.
- **Editing** keeps the standard macOS shortcuts. Add an extra binding for Cut, Copy, Paste, Select All, Undo or Redo. Typing, Ctrl and Option combinations without Command remain available to input methods, editors and terminal applications.
- **Commands with parameters or confirmations** open the corresponding editor or guide, or act on the current selection. Confirm deletion, enable MCP and approve client configuration changes in the interface.

### Input mappings

Open **Settings → Shortcuts → Input Mappings** and click **New Mapping**. Record a shortcut, choose the input type and save. Click an existing mapping to edit or delete it.

- **Insert Text** can bind ⌥⌘G to `git status`. The shortcut types the text in the focused terminal pane and waits for you to press Return.
- **Send Sequence** sends a sequence such as `\e[1;5D`. It supports `\\`, `\e`, `\r`, `\n`, `\t`, `\b` and `\xNN`. A `\r` sends Return and may run a command immediately.

Mappings apply only to terminal input. Save up to 128 mappings with up to 1,024 characters each. OreoTerm stores their contents in plain text under `input_mappings` in `terminal.json`. Keep passwords and tokens out of mappings.

### Default shortcuts

| Default shortcut | Action |
| --- | --- |
| ⌘U | Toggle transparency and restore the previous level |
| ⌘T / ⌘W | New tab / close active pane or tab on the current page |
| ⌘1 … ⌘9 | Select tab |
| ⌘⇧[ / ⌘⇧] | Previous / next tab, wrapping within Terminal or File Transfer |
| ⌘D / ⌘⇧D | Split active pane side by side / stack vertically (nested split tree with draggable dividers) |
| ⌘↵ | Maximize or restore the active pane |
| ⌘[ / ⌘] | Focus previous / next pane |
| ⌘F | Find in scrollback directly in the toolbar without resizing the terminal (`.*` regex via ⌘E, `Aa` case via ⌘I, match count, Return backward, Shift+Return forward, Esc exits) |
| ⌘⇧G | Global search across all windows, tabs and panes (with regex & case toggles) |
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
| ⌘L | Edit the connection address or current folder on the File Transfer page |

**Terminal and file tabs** support inline renaming. Click the window title for tab actions. With two or more tabs, the tabs replace the title in the toolbar. Local tabs show the last directory name and SSH tabs prioritize the host. Hover for the full path. Matching folder names and connections to the same host include a distinguishing path suffix. Account and port details distinguish similar connections. Choose **Window → Show All Tabs** to filter panes, accounts, directories and profiles across windows. Move with ↑↓ and press Return to switch or Esc to restore focus. With three or more tabs, the arrow next to the tabs also opens the list.

 Double-click a title, then press Return or click the checkmark to save. Escape cancels. Clear the name to restore the automatic title. Drag a tab onto another to reorder. The × button closes the entire tab after confirmation if it contains multiple panes. ⌘W closes just the active pane. Active jobs and SSH sessions prompt before closing. Use **Settings → Panes & Sessions** to choose whether to prompt for an unknown job state. Right-click and choose **Move to New Window** to move the live session or file connection. Moving or reordering a tab retains its MCP grants.

The **SSH sidebar** starts collapsed. Click the sidebar icon at the upper left to open it. Move it to the right in Settings → Panes & Sessions. Both pages share SSH and SFTP bookmarks under **Sessions** and `~/.ssh/config` aliases. Double-click a host to open an SSH tab on the terminal page or an SFTP tab on the file transfer page. Select a host to use the SSH, SFTP or tmux buttons at the bottom. Choose Manage to edit bookmarks. System OpenSSH may prompt for separate authentication.

**Remember SSH passwords**　Enter an optional password when creating or editing an SSH / SFTP bookmark to store it in macOS Keychain or Windows Credential Manager. Leave the field blank to keep it or choose **Forget on save** to remove it. Only the bookmarked destination account can use this password. Verify the host fingerprint on first use. Jump hosts, key passphrases, interactive challenges and manually typed `ssh` commands still require separate authentication.

**SSH keys and certificates**　Select **Key / certificate only** under **SSH auth**. For an existing `~/.ssh/config` entry, enter the `Host` alias and leave the username and port blank to inherit them. OreoTerm uses the local SSH configuration (including `IdentityFile` and `CertificateFile`) or SSH agent. If the destination rejects the key, authentication stops without trying an account password. Unlocking a key, verifying a host fingerprint or authenticating to a jump host may still require interaction. Select **Auto** for additional authentication. Saving a switch to key-only mode removes any password saved for that bookmark.

**Bulk bookmark transfer**　Open **SSH sidebar → Manage** or **File Transfer → Bookmarks**. Choose **Import** and select a UTF-8 file following the [JSON example](docs/examples/bookmarks.json) or [CSV example](docs/examples/bookmarks.csv). Each record requires a `host`. The protocol defaults to SSH / SFTP. Optional fields include `nickname`, `port`, `username`, `auth`, `password`, `group`, `default_path`, `proxy_jump` and `notes`. Each file can contain up to 5,000 records or 8 MiB. Review the counts and choose whether to save SSH passwords to Keychain. Duplicates are skipped. Fix invalid records before importing again.

For SSH / SFTP, omit `auth` or use `auto` for automatic authentication. For keys or certificates only, use `{"host":"files-alias","auth":"key"}` or enter `key` in the CSV auth column and leave the password blank. A conflicting password triggers a record error. Exports preserve the authentication mode and exclude private keys, certificates and local key paths.

**Export** saves the current protocol and group selection as JSON or CSV. Choose a new filename. Only **Include plaintext passwords** adds SSH passwords saved by the app. **Keep unencrypted files private and delete them after migration.** Prefer JSON to avoid spreadsheet conversions. FTP, FTPS and S3 export connection settings only. Cloud secrets, tokens and private keys are excluded. Configure SSH aliases, key files and host verification on the destination Mac separately.

**Jump hosts and tunnels**　Enter a route such as `user@edge:2222,middle:2201` in the SFTP bookmark’s ProxyJump field, or leave it blank to use SSH configuration. Each hop can have its own user, port and identity in `~/.ssh/config`. SSH terminals opened from the sidebar or file browser use the host’s `LocalForward`, `RemoteForward` and `DynamicForward` settings. Listener setup errors appear in the terminal and end the connection. Opening SFTP alone starts no listeners.

For a dedicated tunnel, configure a separate Host alias with `SessionType none` and launch SSH from the sidebar. Close its pane or tab to stop forwarding. Quitting the app with session restoration enabled can keep the session alive. Manually entered `ssh` commands follow their own command-line options and OpenSSH configuration.

**Terminal status bar**　Click Resource Details at the lower right or choose View → Resource Details. To keep readings visible, enable **Show metrics in status bar** in Settings → Status Bar. Choose the host, path, command status, font, encoding, CPU, memory, root disk, swap and network rates. Adjust bar height and chart style. The root disk can show a percentage, free space or used and available capacity.

Copy feedback clears automatically. Startup errors stay available under **View → Terminal Message…** to review, copy or dismiss.

Only the focused terminal pane is sampled every three seconds. When you switch tabs or open Files, the Mac and each SSH session retain their own readings and graphs. Returning shows cached values immediately. Samples six seconds old or older display their age and trigger a refresh. Resource Details identifies network averages over long intervals. Selecting only the disk skips other counters. Deselecting all metrics stops sampling. Linux and macOS hosts must permit an extra command channel over the current SSH connection. Failed samples retain the last reading and indicate the failure.

**Session history** opens at the cursor with ⌘R for commands or ⌘⇧H for pastes. Type to filter, switch lists with Tab, select with ↑↓, insert with Return or dismiss with Esc. Review multiline pastes before sending with ⌘↵. Each pane keeps up to 300 commands and 50 pastes in memory. Without shell integration, remote history relies on common prompts and echoed commands. If a custom prompt causes missed entries, press ⌘⇧I at an empty remote zsh or bash prompt and follow the instructions.

In SSH, ⌘ click a path to query its type in a new Files tab. A directory opens directly. A file is selected in its parent folder. If ⌘⇧O cannot determine the working directory, the file browser explains the fallback and shows the actual path.

Each pane has its own scrollbar. Hover over the right edge to preview line density, click to jump or drag the highlighted viewport. The preview uses retained lines only and shows no text. Narrow panes keep just the scrollbar. Alternate screens hide both controls. Click ↓ to resume following output.

Drag to select, double-click to select a word, or triple-click to select a line. Hold Shift while selecting/scrolling to override mouse reporting in Vim/tmux. Drag local files onto a local pane to insert shell-quoted paths, or onto an SSH pane to upload to the remote working directory. Inferred SSH sessions or an unknown directory require confirmation. Dropping onto the file browser uses its displayed directory.

Local `zsh`, `bash` and `fish` shells emit OSC markers for the current directory, command history, exit status and SSH host detection. When a command runs for at least five seconds, OreoTerm sends a completion notification only if all its windows have lost focus. Launch `OreoTerm.app` and allow notifications in macOS. The notification shows the tab and pane numbers, duration and exit status, omitting the command text. Click the notification or **Show** to return to the original pane, even if you moved its tab to another window. Closed sessions are ignored.

When **Restore terminal sessions and window layout** is enabled in Settings, OreoTerm saves each terminal window’s bounds, tab names and order, split trees, and profiles in `workspace.json` and keeps detached PTY helper processes alive (in-memory replay buffer, up to 24 hours). Closing an individual pane still terminates its process.

See the [iTerm2 feature comparison](docs/iterm2-gap-analysis.en.md) and the [plugin architecture proposal](docs/plugin-system.en.md). Third-party plugins are still in the design phase.

### Session menu

- **Named Workspaces…** Save terminal window bounds, tabs, panes, profiles, working directories and app-launched SSH targets in `named-workspaces.json` beside `terminal.json`. Review the listed hosts before opening new windows. Current sessions stay open. Templates exclude passwords, output, manually typed commands and file tabs. Session restoration remains separate and can reattach a live local PTY.
- **Broadcast Command…** Select panes in this window. Review one line and the target list before sending the command and Return once. Check each actual host and foreground program first. Never send passwords. A changed target requires a new selection. Check each pane after submission. Esc closes the panel.
- **SSH and tmux…** Use an app-launched SSH pane or select a host in the SSH sidebar and choose tmux at the bottom. Choose the same user, host and session name to reattach after a disconnect. The remote SSH command environment must have `tmux` on PATH. A missing session starts fresh. Existing plain SSH sessions stay independent.
- In **Settings → Shortcuts**, click **Off** next to **Show or hide OreoTerm**. Record ⌘ with ⌃ or ⌥ or both and a key, for example ⌃⌥⌘T. Shift is optional. Function keys are unavailable for global shortcuts. If registration fails, the previous binding stays active. It activates the last workspace or hides OreoTerm and attempts to restore the prior app.
- Global search (⌘⇧G) scans in background batches. A new query cancels the previous one. Each pane returns up to 50 matches per page. Press Shift+Return or click Load more for older results. Invalid regex syntax gets a separate message.

## Share terminals over MCP

Click **MCP** at the bottom right of Terminal or Files, choose a scope and turn on sharing. Expand a tab in the list to check its panes and grants. **Settings → MCP** still contains the sharing switch and client setup. Sharing starts off. Both the switch and scope persist across restarts. Turning it off stops tool access over stdio and HTTP.

- **All tabs** retains the global behavior of 0.2.0. Clients can read and write existing, new and restored terminals across windows and invoke application commands.
- **Selected tabs** grants access to the live panes of each checked tab. An empty selection exposes no sessions. Grant access again after adding a split, restarting a shell or switching to a detected SSH target. Reconnecting to the same live session can retain its grant. The only app commands available are scrolling actions on an authorized active pane.

Tab selection limits the OreoTerm tools available to the client. It can still execute shell commands with the permissions of the account in a shared terminal.

**Only enable this if you trust local programs.** Programs running as your system user can access MCP through a private socket. Local clients with the Bearer token can also use HTTP. They can read earlier scrollback, type into local and remote terminals, run shell commands and control the app. Host names and titles can come from terminal output. Verify the target and prompt before sending input.

| Transport | Client setup |
| --- | --- |
| stdio with a config file | Choose **Generic JSON**, **VS Code** or **Codex TOML**. Click **Copy config** and merge the snippet into your client configuration. It survives restarts. Update the executable path if you move the app. |
| stdio with manual fields | Set the name to `oreoterm`. Use **Copy path** for the executable and enter `--mcp` as a separate argument. Keep the `.exe` extension on Windows. |
| Streamable HTTP | Choose **HTTP**, then copy the URL and token. Use the Bearer Token field or the `Authorization: Bearer <token>` header. The server listens only on `127.0.0.1`. Copy the new port and token each time you re-enable MCP or restart the app. |

Reload the client. In **Setup guide → Verify connection**, ask the client to call `list_sessions`. A new successful request over the chosen transport verifies the connection. The status bar shows app-wide activity. **Ready** means no successful tool call yet. **Active** lasts for 30 seconds after a successful call and then changes to **Idle**. Click the indicator for details and a link to MCP settings.

| Tool | Usage |
| --- | --- |
| `list_sessions` | List authorized live panes with their `session_id`, window, tab and pane numbers, host hint and `active` flag. |
| `read_terminal` | Read the active pane or supply a `session_id`. Set `lines` to 1–500 (default 80). Returns the session ID and up to 64 KiB of recent plain text without scrolling. |
| `send_input` | Send `text` (up to 16 KiB) to the active pane or a specific `session_id`. Set `submit: true` to append Enter. Newlines and control characters act as keystrokes. Success means input was queued. Read the screen again to check the result. |
| `focus_terminal` | Switch to the window and pane with the specified `session_id`. |
| `list_commands` | Discover permitted OreoTerm commands by stable `id`, name and group. |
| `run_command` | Dispatch an app command by `command_id`. In global mode try `tab`, `split_right`, `split_down` or `close` in Terminal, or `files` and `settings`. Commands use the same focus, selection and confirmation rules as shortcuts. A `dispatched` response means the UI received the action. Some actions still need confirmation in the app. |

The default target is the current terminal pane of the most recently active workspace. If Files is showing, the pane exited or the current pane lacks authorization, provide an ID or call `focus_terminal` first. Refresh IDs with `list_sessions` after a restart or a switch between local and SSH mode. Only one OreoTerm process can serve MCP at a time.

<details>
<summary>Verify MCP interoperability as a developer</summary>

OreoTerm supports both the legacy `initialize` handshake and modern `server/discover`. This test uses the official TypeScript SDK to check stdio and Streamable HTTP, including default read and write targets and command discovery with an isolated fixture. It requires Node.js and npm. The SDK stays under `target`.

```sh
npm install --prefix target/mcp-interop --ignore-scripts @modelcontextprotocol/sdk@1.32.3
cargo build --locked -p app-gpui
cargo test --locked -p app-gpui --bin app-gpui typescript_sdk_interop -- --ignored --nocapture
```

</details>

## File transfer tabs

Switch between **Terminal** and **Files** at the upper left. New tabs focus the address field. Enter a hostname, SSH alias or URL and press Return. You can also open bookmarks or create one by protocol. Mounted folders and Cryptomator are available below the address field. The start page shows up to three recent destinations. You can hide or clear the history. Choosing an unsaved entry fills the address field. File actions appear in the toolbar after connecting. Select a downloadable item to reveal the download button. Use **＋** or ⌘T on the file transfer page to open another connection. Each tab keeps its own login prompts, directory, filter and selection. **Bookmarks** opens a categorized popup for saved **Sessions** (SSH and SFTP), **FTP/FTPS** and **S3** connections, **`~/.ssh/config`** aliases, and active mounts, with per-protocol tabs, in-popup create/edit/delete, and one-click saving from SSH aliases. Double-click a host or select it and press Return to connect in the current tab, or press Esc to dismiss the popup. In the bookmark editor, Tab and Shift-Tab move between fields, Return saves, and Esc cancels.

**Quick Connect**　Type to find bookmarks and recent connections. Press ↓ in an empty field to see recent connections. Use ↑↓ to select a row and Esc to dismiss. Return connects a selected bookmark. A Fill row only enters an address. For S3 or older records without protocol information, verify and complete the address first. Forget one history entry or choose Clear History without deleting bookmarks.

**Enter a path**　Once connected, click the current folder or the empty space in the path bar, or press ⌘L. Type a path such as `/var/log`, `../reports` or `logs`. Press Return to open it or Esc to cancel. Clicking a parent folder still takes you there. To switch hosts, use **More Actions → Change Connection…** or open another tab. You can change **Edit Address Bar** in **Settings → Shortcuts**.

Use **Transfers** or ⌘J to toggle the floating panel manually. The toolbar shows separate active and unresolved failure counts. If a transfer fails, open the panel to focus the most recent failure. When the panel has focus, use ↑↓ to select a job, Space to pause or resume, Delete to request cancellation and Esc to hide the panel. It shows active jobs, unresolved failures and up to 40 completed or cancelled results across tabs. Hide the panel, switch to the terminal or close a transfer tab to leave started transfers running while the app remains open. Use **Cancel** on a running file to cancel its transfer. The window also shows **Mounts**. Concurrent jobs cannot reserve the same local destination or its partial file.

| Action | Usage |
| --- | --- |
| Select and manage files | ⌘-click toggles a row, Shift selects a range and ⌘A selects visible rows. Right-click to download, move, delete or change POSIX permissions where supported. Check the targets in the deletion prompt. |
| Download and resolve conflicts | Drag selections to Finder or right-click to save as, choose a destination or set the default folder. Compare both files and choose Keep Both (default), Skip, Resume or Replace. Applying the choice to the remaining conflicts in the batch is optional. When resuming would require starting over, confirm replacement for that item separately. |
| Search and preview | Press ⌘F to filter by name, Return to search subfolders and Esc to restore the directory and selection. Prefix a regular expression with `re:`, for example `re:^report.*[.]csv$`. Press Space on one file to download a temporary copy for macOS Quick Look. |
| Copy across tabs | Press ⌘C in the source tab and ⌘V in the destination folder of another connection. Keep the source connected. Copies pass through a local temporary folder one file at a time. Symlinks are unsupported. |
| Synchronize folders | Right-click a folder, choose **Synchronize Folder…**, select upload, download or two-way sync and choose a local folder. Review and select changes before applying them. The GUI excludes deletions. |
| Tune transfers | Right-click **Transfer Settings…** to control parallel files across tabs (default 4, range 1–32), upload and download rates in KiB/s (0 for unlimited) and optional SHA-256 verification. Verification requires remote checksum support. |
| Recover files | Press ⌘J and choose **Retry**. If disconnected, reconnect in a new file tab. When the original bookmark is missing or a temporary connection has closed, choose a bookmark or enter a server address and sign in. Check the protocol, account and both paths before confirming. Retrying a folder rescans the original root, including unvisited folders and new files. Review conflicts again or dismiss unwanted failure records. |

Choose **+ Group** in Bookmarks and use **Edit** to assign a bookmark. Select a group to rename it or remove it. Removing a group moves its bookmarks to Ungrouped.

**New S3 Connection** offers Custom, AWS S3 (US East), Alibaba OSS (Hangzhou S3 endpoint), CT Cloud OOS (Classic Type I, mainland China only), and Huawei OBS (Beijing 4, S3-compatible buckets only). Check both endpoint and signing region against the provider console. The first three providers start with SigV4. OBS uses automatic V4/V2 negotiation, without native OBS signing. Switching providers clears connection settings and keys. Presets do not access AWS shared files or environment credentials. Save the bookmark and select it to connect.

In an SFTP directory, **Session → Open in Terminal** opens a new tab with the system OpenSSH client. It starts a separate SSH connection and may prompt for authentication. S3 has no remote shell.

### Additional connections and encrypted volumes

**FTP and FTPS**   Choose File Transfer → New Bookmark and select FTP. Save the host, username, port and directory, then double-click the bookmark under FTP. Quick Connect accepts `ftps://user@host/path` (explicit TLS, port 21, default), `ftps-implicit://user@host/path` (implicit TLS, port 990), and `ftp://user@host/path` (plain text, port 21). Both FTPS modes verify certificates and fail closed. Plain FTP exposes passwords and file contents. Enter passwords only at the connection prompt. Direct connections require the rclone helper below and work without a named remote.

**FTPS on Windows**  Uploads with the bundled rclone 1.76.1 can fail when a server sends session tickets on the TLS 1.3 data connection. The remote file may be incomplete. If you see a connection reset or a corruption error, keep the original, upload over SFTP if available and verify the remote copy.

Use [rclone](https://rclone.org/overview/) for WebDAV, FTP, FTPS, SMB and other cloud providers. Configure a remote with `rclone config` or run `target/OreoTerm.app/Contents/Helpers/rclone config` from the repository root if the helper is bundled. For a remote named `work`, enter `rclone://work/reports` in Quick Connect. Only include the remote name and path. rclone handles authentication and must be able to read its configuration without prompting. Resume, permission and rename support varies by backend.

In a disconnected tab, select **Mounted Folder…** for an existing mount. **Cryptomator…** can launch the official app to create or unlock a vault. Return to OreoTerm to select the unlocked folder. Exports and temporary previews may leave plaintext outside the vault. Finish transfers, disconnect and lock the vault in Cryptomator.

To bundle the helper, point `OREOTERM_RCLONE_DIST` at an extracted distribution containing `rclone` and `README.txt`, for example `OREOTERM_RCLONE_DIST=/path/to/rclone-dist ./scripts/build-macos.sh debug`. Rebuilding without the variable removes the bundled helper. At runtime OreoTerm checks the absolute path in `OREOTERM_RCLONE`, the bundled helper, `/opt/homebrew/bin/rclone` and `/usr/local/bin/rclone` in that order. Native SFTP and S3 work independently of rclone.

The optional local integration tests use temporary directories and loopback servers. After bundling rclone, run the following from the repository root. Use a Python environment with pyftpdlib 2.2 and pyOpenSSL for explicit FTPS.

```sh
OREOTERM_TEST_PYTHON=/path/to/venv/bin/python \
OREOTERM_RCLONE="$PWD/target/OreoTerm.app/Contents/Helpers/rclone" \
cargo test -p proto-sftp --lib --locked rclone:: -- --include-ignored
```

## Transfer behavior

- Multi-selection shares the concurrency limit. Folder scans overlap file transfers. In-flight siblings may finish after cancellation.
- SFTP overwrites stage data beside the original and check length and any requested checksum before replacement. Servers supporting POSIX rename replace the file atomically. Other backends use a backup and attempt rollback on failure. This fallback is non-atomic. After a disconnect, check the reported `.oreoterm-*.part.backup` path.
- S3 downloads use the initial strong ETag across prefix and range requests. A revision change stops the transfer. Without a reliable ETag the download restarts as one full request.
- Standard sync checks SHA-256 for files on both sides. Full SHA-256 also checks new files at preview and execution. Both may read remote content. In two-way sync, choose a direction for differing content with unknown times or timestamps within two seconds. Unresolved conflicts, incompatible types and changes detected before execution are skipped. A non-preview CLI sync with conflicts returns a nonzero status.

- Single-direction sync requires an existing source directory. Review a dry run before using `--delete`.
- Before resuming a partial download or SFTP upload, OreoTerm reads back the existing prefix in chunks. This costs additional network traffic. A mismatched prefix or unsupported range read requires a fresh transfer. Interactive Resume asks before replacing existing data.
- A failed unmount keeps cached files for retry. If the app exits, check `~/Library/Caches/MySftp/vfs_cache/` for the affected mount and its `RECOVERY.txt` index. Copy the retained blobs to a safe location and compare them with the remote files before restoring. Recovery after exit is manual.
- Large S3 downloads can fetch ranges in parallel. Multipart uploads save checkpoints under `~/Library/Caches/MySftp/s3-uploads/`. A retry checks local parts and reuses valid uploaded parts after interruption. Explicit cancellation attempts to abort the multipart upload.
- Right-click an S3 object to copy a temporary SigV4 download link (15 minutes, 1 hour or 24 hours). Share only with authorized recipients. **Object Properties and Versions…** can update metadata and storage class or copy an older version back. Availability depends on the server and permissions. Copies may incur charges and affect object properties.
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
- `crates/core-store`: SQLite WAL persistence (bookmarks, transfer journal, history), Cyberduck `.duck` XML plist import/export, and macOS Keychain or Windows Credential Manager credential storage.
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
| `.duck` bookmark import/export, SQLite WAL journal, macOS Keychain or Windows Credential Manager | `core-store` |

## Quick Start

```bash
cargo test --workspace
cargo run -p sftp-cli -- --help
```
