# OreoTerm and iTerm2 feature comparison

[简体中文](iterm2-gap-analysis.md) | **English**

Reviewed on 2026-12-19 against commit `2e5c0fd` plus the current fixes, using the iTerm2 [feature list](https://iterm2.com/features.html), [manual](https://iterm2.com/documentation.html) and [menu reference](https://iterm2.com/documentation-menu-items.html). The live feature list changes. Availability can depend on the release, OS, remote configuration or companion app. This review includes no head-to-head performance measurements.

**Recommended priorities for multi-host operations.** Start with independent terminal windows, named arrangements and per-profile key bindings. Add controlled input broadcasting for frequent work across hosts. Use the [proposed plugin API](plugin-system.en.md) for status items, environment badges, selection tools and transfer filters. For remote persistence, prototype tmux control mode. A larger local buffer alone cannot keep a remote session alive after SSH disconnects.

## Workflows available today

“Available” covers the actions listed. “Partial” means that an entry point exists with specific limitations. “Missing” means the review found no corresponding implementation in application startup, menus, event handlers or backends. The separate settings window and splitting were tested interactively on macOS. Other findings primarily reflect source inspection and automated tests.

| Workflow | OreoTerm support and source | Scope and gaps |
| --- | --- | --- |
| Settings and appearance | **Available.** OreoTerm → Settings… or ⌘, opens a separate window with Appearance, Text & Cursor, Panes & Sessions and Shortcuts. [settings.rs](../crates/app-gpui/src/terminal/settings.rs) | Transparency, native blur, color schemes, background images and ANSI backgrounds. Reopening focuses the same window and remembers its page while the app is running. |
| Tabs and panes | **Available.** Independent PTYs and scrollback, nested splits in both directions, draggable dividers and ⌘↵ to zoom or restore. [layout.rs](../crates/app-gpui/src/terminal/layout.rs) | The panes share one terminal window. Moving a tab to another window is missing. |
| Text and input | **Partial.** Font search, monospace filter, non-ASCII font, cursor and size controls, 1,000–200,000 scrollback lines, mouse reporting and Shift override. [appearance.rs](../crates/app-gpui/src/terminal/appearance.rs) · [input.rs](../crates/app-gpui/src/terminal/input.rs) | Missing user controls for ligatures and horizontal and vertical [spacing](https://iterm2.com/documentation-preferences-profiles-text.html). |
| Profiles | **Partial.** Create profiles and select them by host or directory. Eight actions accept ⌘ or ⌘⇧ plus a letter. [settings.rs](../crates/app-gpui/src/terminal/settings.rs) | Matching selects existing profiles. Missing [dynamic loading and inheritance](https://iterm2.com/documentation-dynamic-profiles.html), profile tags and [per-profile key mappings](https://iterm2.com/documentation-preferences-profiles-keys.html). |
| Search, copy and paste | **Partial.** ⌘F and ⌘⇧G offer regex and case controls. Vi copy mode, editable paste, in-memory paste history and word completion are available. [tools.rs](../crates/app-gpui/src/terminal/tools.rs) | Global search returns up to 50 hits per pane. Paste history holds 50 entries. Paste editing covers only part of Composer. Custom smart selection rules are missing. |
| Shell and SSH | **Partial.** Local zsh, bash and fish report commands, prompts, directories and exit status via OSC. Jump through history, select output, receive long-command notifications or use ⌘⇧I to insert remote hooks. [shell.rs](../crates/app-gpui/src/terminal/shell.rs) · [links.rs](../crates/app-gpui/src/terminal/links.rs) | Parsing ssh commands infers the host. Remote directories depend on markers. History retains 300 commands and 100 directories. Remote file completion remains a gap alongside deeper SSH and [shell integration](https://iterm2.com/documentation-shell-integration.html). |
| Restart recovery | **Partial.** Optionally save window geometry, pane trees, profiles and the latest workspace. A local helper buffers up to 2 MiB and stays detached for up to 24 hours. [restore.rs](../crates/app-gpui/src/terminal/restore.rs) · [host.rs](../crates/app-gpui/src/terminal/host.rs) | An unavailable helper may lead to a fresh local shell. Multiple named arrangements, remote session attachment and a seekable timeline are missing. |
| Files and remote editing | **Available.** ⌘⇧O opens SFTP. Independent SFTP and S3 tabs, categorized bookmark pop-up, drag and drop, mounts and external editor uploads. [app.rs](../crates/app-gpui/src/app.rs) · [bridge.rs](../crates/app-gpui/src/bridge.rs) | Continue developing this workflow. Users toggle the floating panel with Transfers or ⌘J. Starting a transfer leaves a hidden panel hidden. S3 has no SSH shell. |

## Missing capabilities

| Priority | iTerm2 reference | Acceptance scenario for OreoTerm | Implementation |
| --- | --- | --- | --- |
| 1 | [Windows and arrangements](https://iterm2.com/documentation-menu-items.html) | Create a terminal window with ⌘N, move a tab to another display, save and restore a named multi-window layout. The separate settings window still belongs to one terminal workspace. | Native. Separate window creation in [main.rs](../crates/app-gpui/src/main.rs) from workspace state and prevent windows from overwriting each other's workspace.json. |
| 1 | [Hotkey window](https://iterm2.com/features.html) | Show a selected profile while another app has focus, then restore focus on the next press. | Native. Register global keys separately and detect conflicts. |
| 1 | [Configurable status bar](https://iterm2.com/documentation-status-bar.html) and [automation](https://iterm2.com/python-api/) | Let users add components, register commands and subscribe to session events. The current footer and debug panel are built in. | Host manages commands, events and layout. Plugins supply components and actions. Compatibility with iTerm2 Python scripts is outside the proposal. |
| 2 | [Broadcast input](https://iterm2.com/documentation-menu-items.html) | Send input to two selected test panes while a production pane receives nothing. Show all targets continuously and stop if they change. | Native. Require explicit selection, preview and emergency stop. Prevent plugins from initiating broadcasts. |
| 2 | [Triggers](https://iterm2.com/documentation-triggers.html) and Smart Selection | Highlight matching output, notify the user or extract tickets, paths and JSON. Fixed links and long-command notifications cannot express these rules. | Host bounds matching and checks permissions. Plugins supply rules, menus and previews. |
| 2 | [tmux control mode](https://iterm2.com/documentation-tmux-integration.html) | Map remote tmux windows and panes to local views and reattach after disconnect. Ordinary tmux already runs inside a PTY. | Native. Validate attachment, disconnection, reconnection and layout sync on a test server. |
| 2 | Vertical tabs, groups and [floating panes](https://iterm2.com/documentation-floating-panes.html) | Group many hosts by environment and float a temporary pane above the current layout. | Native layout with plugin badges. |
| 3 | [Instant Replay](https://iterm2.com/features.html) | Seek back to a screen overwritten by a full-screen app. | Native timestamped screen state, bounded memory and privacy controls. |
| 3 | [Inline images](https://iterm2.com/documentation-images.html) | Images from command output scroll, clip and clear with text. Existing backgrounds decorate the window. | Native parsing and rendering with limits on dimensions, count and memory. |
| 3 | [Program status and iTerm2 Buddy](https://iterm2.com/features.html) | Display coding-agent status and offer mobile access. | Plugins can display status. A mobile client needs its own authorization model and project. |

## Verification and maintenance

- Check menus and reachable actions before releases. Distinguish running a program in a terminal from controlling its sessions through the client.
- On macOS, press `⌘,` twice, switch pages, split horizontally and try ⌘W, Esc, the red button and Done. Esc cancels an active edit or shortcut recording first. Verify that terminal input goes to the focused window and progress remains manual.
- Measure input latency and memory without extensions first. Compare the same tab count, scrollback and output rate. Priorities reflect multi-host workflows and do not imply a completion percentage.
