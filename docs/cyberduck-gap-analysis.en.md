# OreoTerm and Cyberduck file transfer comparison

**2026-12-23 update**  The comparison below is historical. Content comparison, two-way conflict choices, root-folder retries, parallel selection and streaming folder scans are available. See [Transfer behavior](../README.en.md#transfer-behavior).

[简体中文](cyberduck-gap-analysis.md) | **English**

Reviewed on 2026-12-20 against OreoTerm `3e2b8f0` and Cyberduck’s official desktop documentation. Covers the macOS transfer UI. Separate CLI features and Mountain Duck are outside the comparison. See the [usage guide](../README.en.md#file-transfer-tabs).

**What changed**  Multi-selection, conflict prompts, sync previews, queued file recovery and S3 multipart recovery now have implementations. For recurring SFTP and S3 work, prioritize repeatable conflict handling, reliable recovery and large-folder transfers. Teams using several cloud providers will benefit more from integrated sign-in and provider controls.

“Covered” applies to the actions listed. “Partial” indicates a working flow with limits. “External” requires an additional tool or configuration. Each row links to the relevant Cyberduck reference and OreoTerm source.

## Everyday operations

| Workflow · Cyberduck reference | OreoTerm | Remaining differences | Source |
| --- | --- | --- | --- |
| [Selection and file operations](https://docs.cyberduck.io/cyberduck/transfer/) | **Covered**　⌘ and Shift selection, select all visible rows, batch download, move, delete and POSIX permission edits. Save As, a default destination, deletion prompts and dragging to Finder are available. | Finder drag-out uses macOS file promises. Manual Finder testing is pending. | [browser_state.rs](../crates/app-gpui/src/browser_state.rs) · [finder.rs](../crates/app-gpui/src/finder.rs) |
| [SFTP and editing](https://cyberduck.io/) | **Covered**　SSH agent, certificates, ProxyJump, ProxyCommand and upload on save in an external editor. Open an SSH terminal from the current folder. | The terminal opens a separate SSH connection and may prompt again. | [ssh_config.rs](../crates/proto-sftp/src/ssh_config.rs) · [bridge.rs](../crates/app-gpui/src/bridge.rs) |
| [Search and preview](https://cyberduck.io/) | **Partial**　Filter the current folder, use `re:` patterns, press Return to recurse, Esc to cancel and Space for Quick Look. | Preview stages a temporary copy. Search walks directories. Cyberduck can use search APIs on supported services including S3. | [search.rs](../crates/app-gpui/src/app/search.rs) · [relay.rs](../crates/app-gpui/src/app/relay.rs) |
| [Bookmarks](https://docs.cyberduck.io/cyberduck/bookmarks/) | **Partial**　Protocol categories, saved SSH config aliases and `.duck` import. The storage layer supports export. | The transfer UI lacks custom labels and groups, bookmark filtering and `.duck` export. | [app.rs](../crates/app-gpui/src/app.rs) · [duck_bookmark.rs](../crates/core-store/src/duck_bookmark.rs) |

## Batch transfers and synchronization

| Workflow · Cyberduck reference | OreoTerm | Remaining differences | Source |
| --- | --- | --- | --- |
| [Name conflicts](https://docs.cyberduck.io/cyberduck/transfer/) | **Partial**　Compare displayed size and time, then skip, keep both, resume or overwrite. Apply a choice to remaining conflicts. | Missing a selectable conflict list, automatic comparison by checksum or date in the prompt and renaming the existing destination. | [conflicts.rs](../crates/app-gpui/src/conflicts.rs) · [manager.rs](../crates/core-transfer/src/manager.rs) |
| [Folder synchronization](https://docs.cyberduck.io/cyberduck/sync/) | **Partial**　Upload, download and two-way sync have a selectable preview. The GUI excludes deletions and compares size and time. | The GUI does not expose the core SHA-256 comparison. Cyberduck uses checksums when available. Both desktop workflows require manual initiation. | [synchronize.rs](../crates/app-gpui/src/app/synchronize.rs) · [sync.rs](../crates/core-transfer/src/sync.rs) |
| [Queue recovery](https://docs.cyberduck.io/cyberduck/transfer/) | **Partial**　Pause, cancel and retry. Reconnect a saved bookmark and use ⌘J to recover queued and interrupted files. | Unscanned subfolders and unsaved connections are outside restart recovery. Cyberduck retains pending and completed transfers with Resume and Reload. | [activity.rs](../crates/app-gpui/src/activity.rs) · [db.rs](../crates/core-store/src/db.rs) |
| [Concurrency and large folders](https://docs.cyberduck.io/cyberduck/transfer/) | **Partial**　Global limit of 1–32 files, default 4. Files inside a directory run in groups. Top-level selections run sequentially. | Missing per-bookmark connection policies and overlapping enumeration with transfers. Cyberduck requires 9.7 or later for overlap, enabled by default only for downloads. | [app.rs](../crates/app-gpui/src/app.rs) · [manager.rs](../crates/core-transfer/src/manager.rs) |
| [Bandwidth and exclusions](https://docs.cyberduck.io/cyberduck/transfer/) | **Partial**　Separate shared upload and download limits and optional SHA-256 verification. | Missing per-transfer limits and saved exclusion patterns. A search regex does not exclude files from a folder transfer. | [limits.rs](../crates/app-gpui/src/app/limits.rs) · [manager.rs](../crates/core-transfer/src/manager.rs) |
| [Cross-connection copy](https://docs.cyberduck.io/cyberduck/copy/) | **Partial**　⌘C / ⌘V stages one file at a time locally and excludes symlinks. Same-session S3 supports server-side copy. | Cross-tab transfers do not choose server-side copy automatically. Cyberduck supports it for compatible S3, WebDAV and SMB targets. SFTP also requires a relay in Cyberduck. | [relay.rs](../crates/app-gpui/src/app/relay.rs) · [session.rs](../crates/proto-s3/src/session.rs) |

## Cloud storage, protocols and encryption

| Workflow · Cyberduck reference | OreoTerm | Remaining differences | Source |
| --- | --- | --- | --- |
| [Large S3 objects](https://docs.cyberduck.io/protocols/s3/) | **Covered**　Segmented downloads depend on threshold, ETag and concurrency. Interrupted multipart uploads can verify and reuse completed parts. | Explicit cancellation attempts to abort multipart uploads. SHA-256 verification may read the full object again if a usable checksum is missing. | [session.rs](../crates/proto-s3/src/session.rs) · [checkpoint.rs](../crates/proto-s3/src/checkpoint.rs) |
| [S3 objects and sharing](https://docs.cyberduck.io/protocols/s3/) | **Partial**　SigV4 download links for 15 minutes, 1 hour or 24 hours, metadata and five storage classes, version listing and restoration by copy. | Missing version deletion, Glacier retrieval and provider-specific sharing across clouds. Restoring a version and retrieving an archive are separate operations. | [properties.rs](../crates/proto-s3/src/client/properties.rs) · [object.rs](../crates/app-gpui/src/app/object.rs) |
| [AWS identity and bucket management](https://docs.cyberduck.io/protocols/s3/) | **Dedicated controls missing**　Access keys, session tokens, environment variables, static credentials from AWS profiles and bucket creation and deletion. | No IAM Identity Center sign-in, STS AssumeRole or controls for bucket versioning, lifecycle rules, ACLs and KMS. | [config.rs](../crates/proto-s3/src/config.rs) · [client.rs](../crates/proto-s3/src/client.rs) |
| [Additional protocols and drives](https://cyberduck.io/) | **External**　Configure WebDAV, FTP, FTPS, SMB or cloud drives in rclone and connect using a URI such as `rclone://work/reports`. | Setup, browser authorization and provider-specific account management are external. Available operations depend on the backend. | [rclone.rs](../crates/proto-sftp/src/rclone.rs) · [bridge.rs](../crates/app-gpui/src/bridge.rs) |
| [Cryptomator](https://docs.cyberduck.io/cyberduck/cryptomator/) | **External**　Launch the desktop app and select an unlocked mount. Exports and temporary previews may leave plaintext outside the vault. | Cyberduck can create and access compatible vaults directly. OreoTerm relies on the official app to unlock and lock them. | [vault.rs](../crates/app-gpui/src/app/vault.rs) · [rclone.rs](../crates/proto-sftp/src/rclone.rs) |

## Recommended order

1. **P0 · Prevent accidental overwrites.** Show all conflicts in one view. Expose checksum comparison, flag newer destinations and let users rename existing files. In two-way sync, equal timestamps with different sizes currently favor the local file. Same-sized files with timestamps within two seconds can be treated as identical even when their contents differ.
2. **P1 · Recover whole jobs.** Keep the selected root folders and remaining work, show completed history after restart and offer batch retry or reload after confirming the destination.
3. **P1 · Reduce waiting and local disk use.** Schedule independent selections concurrently, overlap directory enumeration with transfers, and use server-side copy when source and destination are compatible. Measure time to first file, total time and peak temporary disk use.
4. **P2 · Expand integrations by need.** For AWS teams, prioritize SSO, role switching and archival retrieval. For multiple clouds, prioritize account setup and sharing links. For encrypted storage, evaluate direct vault support separately.

## Verification scope

This update reviewed source and documentation. Earlier checks on this revision passed 128 workspace tests. Additional tests covered local folders, WebDAV, FTP and explicit FTPS with the bundled helper. [S3 integration tests](../crates/proto-s3/tests/s3_integration.rs) use a mock service. Live AWS and SMB, real vault unlocking and dragging to Finder still need end-to-end checks. No head-to-head performance tests were performed.
