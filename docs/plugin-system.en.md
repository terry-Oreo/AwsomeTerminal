# Feasibility of an OreoTerm plugin system

[简体中文](plugin-system.md) | **English**

2026-12-19 · Design proposal. No plugin runtime has shipped. Module names, permissions, manifests and quotas below are illustrative.

**Give built-in features shared commands, events and UI extension points first.** Then allow third-party WebAssembly components to run in separate processes. Start with production badges, failed-transfer filtering and JSON formatting for a selection. These exercise continuous display, host actions and processing data the user explicitly supplies. The host retains control of windows, PTYs, connections, credentials, file-write confirmation and terminal rendering.

## Technology choices

| Approach | Benefits | Costs and scope |
| --- | --- | --- |
| Built-in Rust modules with declarative manifests | Reuse GPUI, Tokio and tests. Data alone can describe themes, badges and combinations of existing commands. | Built-ins have full application privileges. Suitable for prototyping interfaces. New executable logic requires a rebuild. |
| WebAssembly components in separate processes with WIT contracts | Plugins compute, filter and react to events. The host renders the UI and restricts imports through typed, versioned interfaces. | **Preferred for third parties.** Requires a runtime, IPC, quotas, SDK and signed macOS builds. Measure cold starts and bundle size. |
| External Python or Node processes using JSON-RPC | Easy integration with operations tooling and familiar debugging. | Interpreters may inherit filesystem, network and environment access. Consider only for explicitly trusted local automation. Process separation alone does not enforce permissions. |
| In-process Rust dynamic libraries or native views | Direct access to native controls. | Crashes and privileges affect the host. Tight coupling to GPUI versions. Exclude from the first release. |

See [Zed's Rust/Wasm extensions](https://zed.dev/docs/extensions/developing-extensions) and the [iTerm2 Python API](https://iterm2.com/python-api/). Use [WIT](https://component-model.bytecodealliance.org/design/wit.html) for component imports and exports. The app and helper need a separate length-limited, versioned IPC protocol.

## UI and functional extensions

| Surface | Plugin supplies | Host manages | Example |
| --- | --- | --- | --- |
| Tabs and status bar | Short labels, built-in icons, semantic colors, tooltips, click commands | Width, order, overflow, accessibility and visibility | Production badge, failure count, elapsed time |
| Selection menu | Applicability and command ID | Read the selection only on click, enforce byte limits, show a read-only result | Format JSON, convert time, extract log fields |
| File menu and transfer view | Filters, previews or requests | Bind the connection and selection, run authorized actions | Filter failed transfers, preview by file type |
| Collapsible side panel | Bounded text, tables, lists and buttons | Focus, scrolling, layout, theme, dismissal and attribution | Recent failures or command timings |
| Plugins page in Settings | Descriptions, typed fields, options and suggested shortcuts | Installation, enablement, permission prompts, conflicts and reset | Environment labels, thresholds and placement |

GPUI renders the latest validated view data without running plugin code on each frame. Preserve the window hierarchy and shortcuts. Plugins cannot pin split or transparency buttons to the upper right, pin bookmarks or show transfer progress when an event arrives. Visually separate plugin content from trusted connection identity, host-key prompts and permission dialogs.

## Integration points

1. Add a command registry before `Workspace::action` in [terminal/mod.rs](../crates/app-gpui/src/terminal/mod.rs). Use stable IDs, typed arguments, scopes and permissions. Keep the internal `Action` enum private. Route menus, shortcuts and buttons through the registry. Add a plugins page and conflict feedback to [settings.rs](../crates/app-gpui/src/terminal/settings.rs).
2. Collect active-pane changes, profile tags, command completion and duration from [shell.rs](../crates/app-gpui/src/terminal/shell.rs) and the workspace. Aggregate [transfer events](../crates/core-transfer/src/manager.rs) in [bridge.rs](../crates/app-gpui/src/bridge.rs). Exclude raw sessions, command content, full paths and credentials.
3. Add menu and filtering adapters to [app.rs](../crates/app-gpui/src/app.rs) and [activity.rs](../crates/app-gpui/src/activity.rs). Provide badge, status and preview slots in the workspace. Hide empty slots and preserve connection isolation between file tabs.
4. A proposed `plugin-api` crate holds manifests, versions, events and WIT. `plugin-host` manages grants, lifecycle, queues and validation. `plugin-runner` executes components in a helper process. All three are independent of GPUI. Only app adapters hold UI entities and backend references. The UI thread never waits for a plugin.

### Example interaction

This transfer summary manifest requests aggregate counts and permission for one user-triggered filtering action.

```json
{
  "id": "local.example.transfer-summary",
  "version": "0.1.0",
  "api": "1.0",
  "entry": "summary.wasm",
  "permissions": ["transfer.summary.read", "activity.filter.on_click"],
  "events": ["transfer.summary.changed"],
  "commands": [{"id": "show-failed", "title": "View Failed Transfers"}],
  "ui": [{"slot": "status.right", "id": "failures", "onClick": "show-failed"}]
}
```

1. The host sends running and failed counts with a snapshot sequence number. The plugin returns a status item such as “2 failed”. The floating panel keeps its current visibility.
2. A click binds the command, workspace and plugin instance to a single-use gesture token. The plugin requests `SetActivityFilter(Failed)`.
3. The host checks the grant, token, instance generation and workspace. If valid, it opens or focuses the existing progress panel and filters failures. Reject duplicates, stale responses and unsolicited background requests. Users control hiding and clearing filters.
4. Disabling a plugin revokes handles, cancels subscriptions, removes UI and releases resources. Transfers already started by the host continue.

**Production badge.** Pass only an environment value based on user-assigned bookmark or profile tags. Remote output cannot assert trusted identity. Show unknown when uncertain, clear the badge immediately on pane changes and ignore expired responses.

**JSON formatting.** Clicking Format JSON grants access to the current selection once. Parse offline and preview in a read-only panel. Only a second click on the host's Copy button writes to the clipboard. Parse errors identify a position and leave the selection and terminal input untouched.

## Permissions, failure and upgrades

- **Consent.** Expose only declared, approved capabilities. Initially omit general WASI filesystem, environment, network, process and terminal input imports. Exclude Keychain, scrollback, PTY bytes and clipboard history. Check each structured request. Render plain text, filter control characters and reject HTML, scripts and terminal escapes.
- **Isolation.** Bind opaque handles to the plugin, window, tab, pane, connection generation and selection revision. Invalidate them on host change, disconnect, revocation or restart. Never resolve a file target against a tab activated after dispatch. Future writes require host previews of the destination and overwrite risk.
- **Trial budgets.** Start with one 32 MiB linear memory per instance, 64 KiB per message, 128 queued messages and five status updates per second. Reject oversized selections with feedback, coalesce progress and recover final states from snapshots. Use fuel or epoch interruption, host-call deadlines and process monitoring. Limit instance counts and monitor resident memory separately. See [Wasmtime security](https://docs.wasmtime.dev/security.html), [execution controls](https://docs.wasmtime.dev/api/wasmtime/struct.Config.html) and [store limits](https://docs.wasmtime.dev/api/wasmtime/struct.StoreLimitsBuilder.html).
- **Failure.** Start with one helper per plugin. Cancel timed-out tasks and pause the plugin after three consecutive failures. Explain the pause. Reissue handles after restart without replaying side effects. Log only plugin ID, event class, duration and error code.
- **Distribution.** Begin with offline packages. Validate size, extraction paths, publisher signatures and manifest digests before an atomic update. Accept trusted publishers in production. Reject incompatible major API versions. Pause for expanded grants and support rollback. Store configuration by plugin ID, preserving the existing database, Keychain and terminal.json. Sign the bundled helper and test runtime compilation with release signing on Apple Silicon.

## Delivery and acceptance

Estimates assume one engineer familiar with Rust, GPUI and macOS. They include automated tests and exclude a marketplace, cloud sync, mobile access and other language SDKs. Validate estimates with a prototype before scheduling.

| Phase | Effort | Acceptance criteria |
| --- | --- | --- |
| A · Built-in pilot | 5–8 person-days | Command registry, sanitized events, badges, transfer filter and settings switches. Existing UI remains unchanged with no plugins. |
| B · Third-party MVP | 10–15 person-days | Separate runner, WIT, grants and offline packages. Install, run, disable and remove the JSON formatter. Measure cold start and memory on a signed build. |
| C · Distribution checks | 5–10 person-days | Test upgrades, rollback, revocation, stale callbacks, double clicks, hangs, crashes, oversized messages and event bursts. Publish API documentation and samples. |

**Decision after A.** If declarative rules suffice, ship themes, badges and filters first. The remaining 15–25 person-days are justified when users need custom logic. Compare P95 input latency, frame time, memory and bundle size with a zero-plugin baseline on the same machine under 20 continuously active sessions and concurrent transfers. Plugin crashes must leave PTYs and transfers running.
