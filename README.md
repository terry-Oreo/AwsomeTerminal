# MySftp

A high-performance, UI-agnostic Rust core engine for SFTP (with full Cyberduck SFTP feature parity), designed to power both a CLI (`mysftp`) and a future macOS GPU-accelerated native UI (GPUI / Swift + Metal).

## Workspace Crates

- `crates/core-model`: UI-agnostic domain types (`RemotePath`, `FileEntry`, `PosixPermissions`, `Bookmark`, `Capabilities`, `TransferRecord`, `CoreError`).
- `crates/core-proto`: Unified `ProtocolSession` async trait, `InteractionHandler`, lock-free `TransferMetrics` for VSync UI polling, and `RateLimiter`.
- `crates/proto-sftp`: Full Cyberduck-grade SFTP engine on `russh` + `russh-sftp` (SSH Agent, OpenSSH/PEM/PPK keys & certificates, Keyboard-Interactive MFA, partial-auth chains, `~/.ssh/config`, multi-hop `ProxyJump`, `ProxyCommand`, `known_hosts` TOFU/MITM checks, pipelined concurrent I/O, OpenSSH extensions, remote exec helpers).
- `crates/core-pool`: Connection pool, multi-channel SFTP multiplexing, auto-reconnect, and idle session reaper.
- `crates/core-transfer`: Bounded concurrent transfer queue, `.part` atomic resume, rate limiting, directory tree sync (`plan_sync`/`execute_sync`), and external editor file watcher (`ExternalEditorSession`).
- `crates/core-store`: SQLite WAL persistence (bookmarks, transfer journal, history), Cyberduck `.duck` XML plist import/export, and macOS Keychain credential storage.
- `crates/sftp-cli`: Full-featured `mysftp` CLI client.

## Cyberduck SFTP Feature Parity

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
