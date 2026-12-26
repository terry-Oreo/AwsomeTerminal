# OreoTerm project rules

[简体中文](AGENTS.md) | **English**

## Required build after edits

After each change to code or resources under `crates/`, `ui-design/icon/` or `scripts/build-macos.sh`, complete these steps before finishing the task.

1. Run `cargo check --workspace --all-targets --locked` with zero warnings and errors.
2. Run related tests. Core logic, terminal and cross-module changes require `cargo test --workspace --locked`. If the sandbox blocks loopback, PTY or NFS integration tests, rerun outside the sandbox when permitted.
3. Run `./scripts/build-macos.sh debug`. If the script is not executable, use `sh scripts/build-macos.sh debug`. Rebuild and sign the current Debug bundle at `target/OreoTerm.app` and remove the old `target/MySftp.app`.

## Product and interaction requirements

- Use **OreoTerm** for the desktop app and `target/OreoTerm.app` for the bundle. Use `ui-design/icon/AppIcon.icns` in the bundle and `ui-design/icon/AppIcon-1024x1024.png` for unbundled launches such as `cargo run`. Preserve the core-store database path and Keychain service `io.mysftp.credentials` for compatibility with existing bookmarks, keys and `terminal.json`.
- Keep shortcuts, background transparency, blur strength and both split directions in **OreoTerm → Settings… (⌘,)**. Keep the upper-right terminal bar free of persistent split, transparency and blur buttons.
- Show bookmarks on demand in a pop-up grouped by All, SFTP, S3 and SSH Config. Support creating and editing within categories and saving aliases from SSH Config.
- Keep each transfer tab's connection and directory state independent.
- Use a floating panel in the bottom-right corner for transfers. Users toggle it with Transfers or ⌘J and dismiss it with Hide. Do not dock it or automatically show it when transfers start.

## Git commits and pushes

- Create a local `git commit` as soon as each individual feature (`feat`) or bug fix (`fix`) is complete and verified. Do this without waiting for a reminder.
- Include only that change and its related tests and documentation. Use `feat(scope): summary` or `fix(scope): summary` for the commit subject.
- Only run `git push` on explicit user request.
