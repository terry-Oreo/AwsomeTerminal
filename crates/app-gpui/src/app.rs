use crate::bridge::{
    BackendBridge, EditorWatchInfo, GuiInteractionRequest, MountedFolderInfo, SshConfigHost,
};
use crate::browser_state::{BrowserState, SortColumn, SortOrder};
use crate::sparkline::speed_sparkline;
use crate::text_input::TextInput;
use crate::theme;
use core_model::{
    Capabilities, ChecksumAlgo, FileEntry, FileKind, ProtocolKind, RemotePath, S3AddressingStyle,
    S3ListApiVersion, S3Options, S3SignatureVersion, SftpProfile, TransferId, TransferState,
};
use core_proto::{
    ChmodOptions, HostKeyDecision, HostKeyPrompt, HostKeyStatus, KeyboardInteractivePrompt,
    SpeedMeter, TransferSnapshot,
};
use core_vfs::{LocalEditor, VfsEvent};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString,
    Styled, Window, div, prelude::*, px, uniform_list,
};
use proto_s3::{S3Credentials, parse_s3_uri};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use url::Url;
use uuid::Uuid;

#[derive(Clone)]
enum ContextTarget {
    Entry(FileEntry),
    CurrentDir,
}

#[derive(Clone)]
struct ContextMenuState {
    position: Point<Pixels>,
    target: ContextTarget,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DrawerTab {
    Transfers,
    VfsActivity,
}

enum ModalState {
    HostKey {
        prompt: HostKeyPrompt,
        reply: Option<oneshot::Sender<HostKeyDecision>>,
    },
    Password {
        username: String,
        host: String,
        input: Entity<TextInput>,
        reply: Option<oneshot::Sender<Option<String>>>,
    },
    Passphrase {
        key_path: String,
        input: Entity<TextInput>,
        reply: Option<oneshot::Sender<Option<String>>>,
    },
    KeyboardInteractive {
        name: String,
        instructions: String,
        prompts: Vec<KeyboardInteractivePrompt>,
        inputs: Vec<Entity<TextInput>>,
        reply: Option<oneshot::Sender<Option<Vec<String>>>>,
    },
    NewFolder {
        input: Entity<TextInput>,
    },
    NewFile {
        input: Entity<TextInput>,
    },
    Rename {
        from: RemotePath,
        input: Entity<TextInput>,
    },
    ServerCopy {
        src: RemotePath,
        recursive: bool,
        input: Entity<TextInput>,
    },
    Chmod {
        path: RemotePath,
        input: Entity<TextInput>,
        recursive: bool,
        dirs_only: bool,
        files_only: bool,
    },
    SaveBookmark {
        protocol: ProtocolKind,
        nickname: Entity<TextInput>,
        host: Entity<TextInput>,
        port: Entity<TextInput>,
        user: Entity<TextInput>,
        path: Entity<TextInput>,
        s3_region: Entity<TextInput>,
        s3_bucket: Entity<TextInput>,
        s3_secret: Entity<TextInput>,
        s3_use_tls: bool,
        s3_allow_invalid_certs: bool,
        s3_sig: S3SignatureVersion,
        s3_style: S3AddressingStyle,
        s3_list_api: S3ListApiVersion,
    },
    Preview {
        title: String,
        content: String,
    },
}

pub struct MySftpApp {
    bridge: Arc<BackendBridge>,
    focus_handle: FocusHandle,
    browser: BrowserState,
    quick_connect_input: Entity<TextInput>,
    filter_input: Entity<TextInput>,
    bookmarks: Vec<SftpProfile>,
    ssh_hosts: Vec<SshConfigHost>,
    mounts: Vec<MountedFolderInfo>,
    editor_watches: Vec<EditorWatchInfo>,
    transfers: Vec<(TransferId, TransferState, TransferSnapshot)>,
    speed_meters: HashMap<TransferId, SpeedMeter>,
    speed_history: Vec<f64>,
    drawer_tab: DrawerTab,
    drawer_open: bool,
    status_message: String,
    status_is_error: bool,
    connecting: bool,
    connected_label: Option<String>,
    context_menu: Option<ContextMenuState>,
    modal: Option<ModalState>,
}

impl MySftpApp {
    pub fn new(
        bridge: Arc<BackendBridge>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let app_weak = cx.entity().downgrade();

        let quick_connect_input = cx.new(|cx| {
            let weak_for_submit = app_weak.clone();
            TextInput::new(
                "输入 sftp://user@host/path、s3://bucket 或 s3+http://host:9000...",
                cx,
            )
            .on_submit(move |val, window, cx| {
                    let text = val.to_string();
                    if let Some(ent) = weak_for_submit.upgrade() {
                        ent.update(cx, |app, cx| {
                            app.connect_from_uri(&text, window, cx);
                        });
                    }
                })
        });

        let filter_input = cx.new(|cx| {
            let weak_for_change = app_weak.clone();
            TextInput::new("过滤当前目录...", cx).on_change(move |val, _window, cx| {
                let f = val.to_string();
                if let Some(ent) = weak_for_change.upgrade() {
                    ent.update(cx, |app, cx| {
                        app.browser.set_filter(f);
                        cx.notify();
                    });
                }
            })
        });

        let bookmarks = bridge.list_bookmarks();
        let ssh_hosts = bridge.discover_ssh_config_hosts();

        if let Some(rx) = bridge.take_interaction_rx() {
            Self::spawn_interaction_listener(rx, cx);
        }
        Self::spawn_telemetry_poller(cx);

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            bridge,
            focus_handle,
            browser: BrowserState::new(),
            quick_connect_input,
            filter_input,
            bookmarks,
            ssh_hosts,
            mounts: Vec::new(),
            editor_watches: Vec::new(),
            transfers: Vec::new(),
            speed_meters: HashMap::new(),
            speed_history: vec![0.0; 24],
            drawer_tab: DrawerTab::Transfers,
            drawer_open: true,
            status_message: "就绪 — 选择左侧书签/SSH 主机，或在上方输入 sftp:// / s3:// / s3+http:// 地址连接".into(),
            status_is_error: false,
            connecting: false,
            connected_label: None,
            context_menu: None,
            modal: None,
        }
    }

    fn spawn_interaction_listener(
        mut rx: mpsc::UnboundedReceiver<GuiInteractionRequest>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Some(req) = rx.recv().await {
                let ok = this
                    .update(cx, |app, cx| {
                        app.handle_interaction_request(req, cx);
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    fn spawn_telemetry_poller(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        app.refresh_live_telemetry(cx);
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_live_telemetry(&mut self, cx: &mut Context<Self>) {
        let new_mounts = self.bridge.mounted_folders_snapshot();
        let new_watches = self.bridge.editor_watches_snapshot();
        let new_transfers = self.bridge.transfer_snapshots();

        let has_active_xfers = new_transfers
            .iter()
            .any(|(_, s, _)| matches!(s, TransferState::Running | TransferState::Queued));

        let mut total_bps = 0.0f64;
        for (id, state, snap) in &new_transfers {
            if matches!(state, TransferState::Running) {
                let meter = self.speed_meters.entry(*id).or_default();
                let (bps, _) = meter.sample(snap);
                total_bps += bps;
            }
        }

        if has_active_xfers || !self.transfers.is_empty() {
            self.speed_history.push(total_bps);
            if self.speed_history.len() > 36 {
                self.speed_history.remove(0);
            }
        }

        let changed = !new_mounts.is_empty()
            || !self.mounts.is_empty()
            || !new_watches.is_empty()
            || !self.editor_watches.is_empty()
            || has_active_xfers
            || new_transfers.len() != self.transfers.len();

        self.mounts = new_mounts;
        self.editor_watches = new_watches;
        self.transfers = new_transfers;

        if changed {
            cx.notify();
        }
    }

    fn handle_interaction_request(
        &mut self,
        req: GuiInteractionRequest,
        cx: &mut Context<Self>,
    ) {
        self.modal = Some(match req {
            GuiInteractionRequest::VerifyHostKey { prompt, reply } => ModalState::HostKey {
                prompt,
                reply: Some(reply),
            },
            GuiInteractionRequest::Password {
                username,
                host,
                reply,
            } => {
                let input = cx.new(|cx| TextInput::new("输入 SSH 密码...", cx).masked(true));
                ModalState::Password {
                    username,
                    host,
                    input,
                    reply: Some(reply),
                }
            }
            GuiInteractionRequest::Passphrase { key_path, reply } => {
                let input = cx.new(|cx| TextInput::new("输入私钥口令...", cx).masked(true));
                ModalState::Passphrase {
                    key_path,
                    input,
                    reply: Some(reply),
                }
            }
            GuiInteractionRequest::KeyboardInteractive {
                name,
                instructions,
                prompts,
                reply,
            } => {
                let inputs = prompts
                    .iter()
                    .map(|p| {
                        let placeholder = p.prompt.clone();
                        let masked = !p.echo;
                        cx.new(|cx| TextInput::new(placeholder, cx).masked(masked))
                    })
                    .collect();
                ModalState::KeyboardInteractive {
                    name,
                    instructions,
                    prompts,
                    inputs,
                    reply: Some(reply),
                }
            }
            GuiInteractionRequest::Conflict { ctx, reply } => {
                let _ = reply.send(core_proto::ConflictResolution::Overwrite);
                self.set_status(
                    format!("检测到文件冲突，按默认策略覆盖: {}", ctx.remote_path),
                    false,
                    cx,
                );
                return;
            }
        });
        cx.notify();
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.status_message = msg.into();
        self.status_is_error = is_error;
        cx.notify();
    }

    fn connect_from_uri(&mut self, raw: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.set_status("请输入目标主机或 sftp:// / s3:// URI", true, cx);
            return;
        }
        if trimmed.starts_with("s3://")
            || trimmed.starts_with("s3+http://")
            || trimmed.starts_with("s3+https://")
        {
            match parse_s3_uri(trimmed) {
                Ok((profile, creds)) => {
                    self.connect_profile_with_creds(profile, Some(creds), cx);
                }
                Err(e) => {
                    self.set_status(format!("无效 S3 URI: {e}"), true, cx);
                }
            }
            return;
        }
        let profile = if trimmed.starts_with("sftp://") {
            match Url::parse(trimmed) {
                Ok(url) => {
                    let Some(host) = url.host_str() else {
                        self.set_status("URI 缺少主机名", true, cx);
                        return;
                    };
                    let mut p = SftpProfile::new(host);
                    p.port = url.port();
                    if !url.username().is_empty() {
                        p.username = Some(url.username().to_string());
                    }
                    if !url.path().is_empty() && url.path() != "/" {
                        p.default_path = Some(url.path().to_string());
                    }
                    p
                }
                Err(e) => {
                    self.set_status(format!("无效 URI: {e}"), true, cx);
                    return;
                }
            }
        } else {
            SftpProfile::new(trimmed)
        };
        self.connect_profile_with_creds(profile, None, cx);
    }

    fn connect_profile(&mut self, profile: SftpProfile, cx: &mut Context<Self>) {
        self.connect_profile_with_creds(profile, None, cx);
    }

    fn connect_profile_with_creds(
        &mut self,
        profile: SftpProfile,
        s3_creds: Option<S3Credentials>,
        cx: &mut Context<Self>,
    ) {
        if self.connecting {
            return;
        }
        self.connecting = true;
        self.context_menu = None;
        let label = if profile.nickname.is_empty() {
            profile.host.clone()
        } else {
            profile.nickname.clone()
        };
        self.set_status(format!("正在连接 {label}..."), false, cx);

        let bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let join = rt.spawn(async move { bridge.connect_async(profile, s3_creds).await });
            let result = join.await;
            let _ = this.update(cx, |app, cx| {
                app.connecting = false;
                match result {
                    Ok(Ok((dir, entries))) => {
                        app.connected_label = Some(label.clone());
                        app.browser.set_directory(dir.clone(), entries);
                        app.set_status(format!("已连接 {label} · 当前目录 {dir}"), false, cx);
                    }
                    Ok(Err(err)) => {
                        app.set_status(format!("连接失败: {err}"), true, cx);
                    }
                    Err(e) => {
                        app.set_status(format!("内部任务异常: {e}"), true, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn navigate_to(&mut self, dir: RemotePath, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(format!("正在加载 {dir}..."), false, cx);
        cx.spawn(async move |this, cx| {
            let dir_c = dir.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.list_dir(&dir_c).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(entries)) => {
                    let count = entries.len();
                    app.browser.set_directory(dir.clone(), entries);
                    app.set_status(format!("{dir} ({count} 项)"), false, cx);
                }
                Ok(Err(e)) => app.set_status(format!("列出目录失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn refresh_current(&mut self, cx: &mut Context<Self>) {
        let cur = self.browser.current_dir.clone();
        self.navigate_to(cur, cx);
    }

    fn go_up_dir(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = self.browser.current_dir.parent() {
            self.navigate_to(parent, cx);
        }
    }

    fn open_folder_in_editor(
        &mut self,
        dir: RemotePath,
        editor: LocalEditor,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        let ed_name = editor.name.clone();
        self.set_status(
            format!("正在按需挂载 {dir} 并在 {ed_name} 中打开..."),
            false,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.mount_and_open_folder(dir, editor).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(info)) => {
                    app.drawer_open = true;
                    app.drawer_tab = DrawerTab::VfsActivity;
                    app.mounts = app.bridge.mounted_folders_snapshot();
                    app.set_status(
                        format!(
                            "已按需挂载 {} -> {} (将在打开具体文件时按需下载)",
                            info.remote_root,
                            info.mount_point.display()
                        ),
                        false,
                        cx,
                    );
                }
                Ok(Err(e)) => app.set_status(format!("按需挂载失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn open_file_in_editor(
        &mut self,
        file: RemotePath,
        editor: LocalEditor,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        let ed_name = editor.name.clone();
        self.set_status(format!("正在下载并在 {ed_name} 中打开 {file}..."), false, cx);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.edit_file_locally(file, editor).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(info)) => {
                    app.editor_watches = app.bridge.editor_watches_snapshot();
                    app.set_status(
                        format!(
                            "已在 {ed_name} 打开 {}（保存文件将自动静默回传）",
                            info.remote_path
                        ),
                        false,
                        cx,
                    );
                }
                Ok(Err(e)) => app.set_status(format!("打开编辑器失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn download_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.drawer_open = true;
        self.drawer_tab = DrawerTab::Transfers;
        self.set_status(format!("正在下载 {}...", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.download_to_downloads(&entry).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(dest)) => app.set_status(
                    format!("下载完成: {}", dest.display()),
                    false,
                    cx,
                ),
                Ok(Err(e)) => app.set_status(format!("下载失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn pick_and_upload_local_file(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let target_dir = self.browser.current_dir.clone();
        let bridge = Arc::clone(&self.bridge);
        self.drawer_open = true;
        self.drawer_tab = DrawerTab::Transfers;
        cx.spawn(async move |this, cx| {
            let pick = bridge
                .rt
                .spawn_blocking(|| {
                    let out = std::process::Command::new("/usr/bin/osascript")
                        .arg("-e")
                        .arg("POSIX path of (choose file with prompt \"选择要上传的文件\")")
                        .output()
                        .ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    (!path.is_empty()).then(|| PathBuf::from(path))
                })
                .await
                .ok()
                .flatten();

            let Some(local) = pick else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                app.set_status(format!("正在上传 {}...", local.display()), false, cx);
            });
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.upload_local_path(local, &target_dir).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(())) => {
                    app.set_status("上传完成", false, cx);
                    app.refresh_current(cx);
                }
                Ok(Err(e)) => app.set_status(format!("上传失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn pick_and_import_duck(&mut self, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let pick = bridge
                .rt
                .spawn_blocking(|| {
                    let out = std::process::Command::new("/usr/bin/osascript")
                        .arg("-e")
                        .arg("POSIX path of (choose file with prompt \"选择 Cyberduck .duck 书签文件\")")
                        .output()
                        .ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    (!path.is_empty()).then(|| PathBuf::from(path))
                })
                .await
                .ok()
                .flatten();

            let Some(path) = pick else {
                return;
            };
            let _ = this.update(cx, |app, cx| match app.bridge.import_duck_file(&path) {
                Ok(p) => {
                    app.bookmarks = app.bridge.list_bookmarks();
                    app.set_status(format!("已导入 .duck 书签: {}", p.nickname), false, cx);
                }
                Err(e) => app.set_status(format!("导入 .duck 失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn delete_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(format!("正在删除 {}...", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let name = entry.name.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.delete_entry(&entry).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(())) => {
                    app.set_status(format!("已删除 {name}"), false, cx);
                    app.refresh_current(cx);
                }
                Ok(Err(e)) => app.set_status(format!("删除失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn preview_file(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(format!("正在预览 {}...", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let title = format!("快速预览: {} (前 64 KiB)", entry.name);
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.preview_head(&path, 64 * 1024).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(content)) => {
                    app.modal = Some(ModalState::Preview { title, content });
                    app.set_status("预览已加载", false, cx);
                }
                Ok(Err(e)) => app.set_status(format!("预览失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn compute_checksum(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(format!("正在计算 {} SHA-256...", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let name = entry.name.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.checksum(&path, ChecksumAlgo::Sha256).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(hash)) => {
                    app.modal = Some(ModalState::Preview {
                        title: format!("SHA-256 校验和: {name}"),
                        content: hash,
                    });
                    app.set_status("SHA-256 计算完成", false, cx);
                }
                Ok(Err(e)) => app.set_status(format!("计算失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn compress_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(format!("正在远端打包 {}.tar.gz...", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.compress_tar_gz(&path).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(arc)) => {
                    app.set_status(format!("已生成归档 {arc}"), false, cx);
                    app.refresh_current(cx);
                }
                Ok(Err(e)) => app.set_status(format!("压缩失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn uncompress_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        let dest = self.browser.current_dir.clone();
        self.set_status(format!("正在远端解压 {}...", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.uncompress(&path, &dest).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(())) => {
                    app.set_status("解压完成", false, cx);
                    app.refresh_current(cx);
                }
                Ok(Err(e)) => app.set_status(format!("解压失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn show_quota(&mut self, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        let dir = self.browser.current_dir.clone();
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.quota(&dir).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(Some(q))) => {
                    app.modal = Some(ModalState::Preview {
                        title: "远端文件系统配额".into(),
                        content: format!(
                            "总容量: {}\n已使用: {}\n可用空间: {}",
                            theme::format_bytes(q.total_bytes),
                            theme::format_bytes(q.used_bytes),
                            theme::format_bytes(q.available_bytes),
                        ),
                    });
                    cx.notify();
                }
                Ok(Ok(None)) => app.set_status("服务端未返回磁盘配额信息", false, cx),
                Ok(Err(e)) => app.set_status(format!("查询配额失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn flush_mount(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt.spawn(async move { bridge.flush_mount(id).await }).await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(n)) => app.set_status(format!("已强制回传 {n} 个修改文件"), false, cx),
                Ok(Err(e)) => app.set_status(format!("回传失败: {e}"), true, cx),
                Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn unmount_folder(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        self.set_status("正在回传并卸载按需挂载目录...", false, cx);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.unmount_folder(id).await })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.mounts = app.bridge.mounted_folders_snapshot();
                match res {
                    Ok(Ok(())) => app.set_status("已卸载按需挂载目录", false, cx),
                    Ok(Err(e)) => app.set_status(format!("卸载失败: {e}"), true, cx),
                    Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
                }
            });
        })
        .detach();
    }

    fn default_folder_editor(&self) -> Option<LocalEditor> {
        self.bridge
            .editors
            .iter()
            .find(|e| e.supports_folders)
            .cloned()
    }

    fn default_file_editor(&self) -> Option<LocalEditor> {
        self.bridge.editors.first().cloned()
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = self.bridge.current_session().is_some();
        let caps = self.bridge.current_capabilities();
        let cur_dir = self.browser.current_dir.clone();
        let default_ed = self.default_folder_editor();

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .h(px(48.))
            .px(px(14.))
            .bg(theme::bg_surface())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_1()
                    .child(
                        div()
                            .w(px(340.))
                            .child(self.quick_connect_input.clone()),
                    )
                    .child(action_btn(
                        "btn-connect",
                        if self.connecting {
                            "连接中..."
                        } else if connected {
                            "重新连接"
                        } else {
                            "连接"
                        },
                        theme::accent_blue(),
                        cx.listener(|this, _, window, cx| {
                            let val = this.quick_connect_input.read(cx).value().to_string();
                            this.connect_from_uri(&val, window, cx);
                        }),
                    ))
                    .when(connected, |el| {
                        el.child(small_btn(
                            "btn-disconnect",
                            "断开",
                            cx.listener(|this, _, _, cx| {
                                this.bridge.disconnect();
                                this.connected_label = None;
                                this.browser.set_directory(RemotePath::root(), Vec::new());
                                this.set_status("已断开连接", false, cx);
                            }),
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(connected, |el| {
                        el.child(small_btn(
                            "btn-up",
                            "上级",
                            cx.listener(|this, _, _, cx| this.go_up_dir(cx)),
                        ))
                        .child(small_btn(
                            "btn-refresh",
                            "刷新",
                            cx.listener(|this, _, _, cx| this.refresh_current(cx)),
                        ))
                        .child(small_btn(
                            "btn-mkdir",
                            "+文件夹",
                            cx.listener(|this, _, _, cx| {
                                let input = cx.new(|cx| TextInput::new("新文件夹名称", cx));
                                this.modal = Some(ModalState::NewFolder { input });
                                cx.notify();
                            }),
                        ))
                        .child(small_btn(
                            "btn-upload",
                            "上传",
                            cx.listener(|this, _, _, cx| this.pick_and_upload_local_file(cx)),
                        ))
                        .when(caps.contains(Capabilities::REMOTE_EXEC), |el| {
                            el.child(small_btn(
                                "btn-term",
                                "终端",
                                cx.listener(|this, _, _, cx| {
                                    let dir = this.browser.current_dir.clone();
                                    if let Err(e) = this.bridge.open_terminal_for_dir(&dir) {
                                        this.set_status(format!("打开终端失败: {e}"), true, cx);
                                    }
                                }),
                            ))
                        })
                        .when(caps.contains(Capabilities::QUOTA), |el| {
                            el.child(small_btn(
                                "btn-quota",
                                "配额",
                                cx.listener(|this, _, _, cx| this.show_quota(cx)),
                            ))
                        })
                        .when_some(default_ed, |el, ed| {
                            let d = cur_dir.clone();
                            el.child(action_btn(
                                "btn-edit-cur-folder",
                                format!("按需编辑文件夹 ({})", ed.name),
                                theme::accent_green(),
                                cx.listener(move |this, _, _, cx| {
                                    this.open_folder_in_editor(d.clone(), ed.clone(), cx);
                                }),
                            ))
                        })
                    }),
            )
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let bookmarks = self.bookmarks.clone();
        let ssh_hosts = self.ssh_hosts.clone();
        let mounts = self.mounts.clone();
        let watches = self.editor_watches.clone();
        let default_ed = self.default_folder_editor();

        div()
            .w(px(264.))
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::bg_sidebar())
            .border_r_1()
            .border_color(theme::border())
            .overflow_hidden()
            .child(
                // Bookmarks header
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("书签与连接"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(tiny_btn(
                                "btn-import-duck",
                                ".duck",
                                cx.listener(|this, _, _, cx| this.pick_and_import_duck(cx)),
                            ))
                            .child(tiny_btn(
                                "btn-add-bm",
                                "+保存",
                                cx.listener(|this, _, _, cx| {
                                    let active = this.bridge.active_profile();
                                    let protocol = active
                                        .as_ref()
                                        .map(|p| p.protocol)
                                        .unwrap_or(ProtocolKind::Sftp);
                                    let s3_opts = active
                                        .as_ref()
                                        .map(|p| p.s3_options())
                                        .unwrap_or_default();
                                    let nickname = cx.new(|cx| {
                                        TextInput::new("书签名称", cx).with_value(
                                            active
                                                .as_ref()
                                                .map(|p| p.nickname.clone())
                                                .unwrap_or_default(),
                                        )
                                    });
                                    let host = cx.new(|cx| {
                                        TextInput::new("主机 / S3 Endpoint", cx).with_value(
                                            active
                                                .as_ref()
                                                .map(|p| p.host.clone())
                                                .unwrap_or_default(),
                                        )
                                    });
                                    let port = cx.new(|cx| {
                                        TextInput::new("端口 (22 / 443 / 9000)", cx).with_value(
                                            active
                                                .as_ref()
                                                .map(|p| p.effective_port().to_string())
                                                .unwrap_or_else(|| "22".into()),
                                        )
                                    });
                                    let user = cx.new(|cx| {
                                        TextInput::new("用户名 / Access Key ID", cx).with_value(
                                            active
                                                .as_ref()
                                                .and_then(|p| p.username.clone())
                                                .unwrap_or_default(),
                                        )
                                    });
                                    let path = cx.new(|cx| {
                                        TextInput::new("默认远程目录", cx).with_value(
                                            this.browser.current_dir.as_str().to_string(),
                                        )
                                    });
                                    let s3_region = cx.new(|cx| {
                                        TextInput::new("Region (如 us-east-1)", cx)
                                            .with_value(s3_opts.region.clone())
                                    });
                                    let s3_bucket = cx.new(|cx| {
                                        TextInput::new("Bucket (可选，留空列全部桶)", cx)
                                            .with_value(s3_opts.bucket.clone().unwrap_or_default())
                                    });
                                    let s3_secret = cx.new(|cx| {
                                        TextInput::new("Secret Access Key (存入钥匙串)", cx)
                                            .masked(true)
                                    });
                                    this.modal = Some(ModalState::SaveBookmark {
                                        protocol,
                                        nickname,
                                        host,
                                        port,
                                        user,
                                        path,
                                        s3_region,
                                        s3_bucket,
                                        s3_secret,
                                        s3_use_tls: s3_opts.use_tls,
                                        s3_allow_invalid_certs: s3_opts.allow_invalid_certs,
                                        s3_sig: s3_opts.signature_version,
                                        s3_style: s3_opts.addressing_style,
                                        s3_list_api: s3_opts.list_api_version,
                                    });
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                // Scrollable bookmarks + ssh config list
                div()
                    .id("sidebar-hosts")
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(bookmarks.into_iter().map(|bm| {
                        let base_title = if bm.nickname.is_empty() {
                            bm.host.clone()
                        } else {
                            bm.nickname.clone()
                        };
                        let proto_tag = if bm.is_s3() { "[S3]" } else { "[SFTP]" };
                        let title = format!("{proto_tag} {base_title}");
                        let sub = if bm.is_s3() {
                            let s3 = bm.s3_options();
                            match &s3.bucket {
                                Some(b) => format!("{}/{b} · {}", bm.host, s3.region),
                                None => format!("{}:{} · {}", bm.host, bm.effective_port(), s3.region),
                            }
                        } else {
                            format!(
                                "{}@{}:{}",
                                bm.username.as_deref().unwrap_or(""),
                                bm.host,
                                bm.effective_port()
                            )
                        };
                        let bm_click = bm.clone();
                        let bm_id = bm.id;
                        div()
                            .id(SharedString::from(format!("bm-{bm_id}")))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.connect_profile(bm_click.clone(), cx);
                                }),
                            )
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(theme::text_primary())
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(theme::text_muted())
                                            .child(sub),
                                    ),
                            )
                            .child(tiny_btn(
                                SharedString::from(format!("del-bm-{bm_id}")),
                                "×",
                                cx.listener(move |this, _, _, cx| {
                                    let _ = this.bridge.delete_bookmark(bm_id);
                                    this.bookmarks = this.bridge.list_bookmarks();
                                    cx.notify();
                                }),
                            ))
                    }))
                    .when(!ssh_hosts.is_empty(), |el| {
                        el.child(
                            div()
                                .mt(px(8.))
                                .mb(px(2.))
                                .px(px(4.))
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .child("~/.ssh/config"),
                        )
                        .children(ssh_hosts.into_iter().enumerate().map(|(i, h)| {
                            let alias = h.alias.clone();
                            let sub = h.hostname.clone().unwrap_or_else(|| "SSH Alias".into());
                            div()
                                .id(("ssh-host", i))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.connect_profile(SftpProfile::new(&alias), cx);
                                    }),
                                )
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::text_primary())
                                        .child(h.alias),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(theme::text_muted())
                                        .child(sub),
                                )
                        }))
                    }),
            )
            // Active Lazy Folder Mounts section
            .child(
                div()
                    .border_t_1()
                    .border_color(theme::border())
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::accent_green())
                            .child(format!("按需编辑挂载 ({})", mounts.len())),
                    )
                    .when(mounts.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme::text_muted())
                                .child("右键文件夹选择「在本地编辑器打开」"),
                        )
                    })
                    .children(
                        mounts
                            .into_iter()
                            .map(|m| {
                                let mid = m.id;
                                let ed_opt = default_ed.clone();
                                div()
                                    .p(px(8.))
                                    .rounded(px(6.))
                                    .bg(theme::bg_surface())
                                    .border_1()
                                    .border_color(theme::border())
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child(m.label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(theme::text_secondary())
                                            .child(format!(
                                                "NFS:{} · 按需 {} 文件 ({}) · 待回传 {}",
                                                m.port,
                                                m.metrics.hydrated_files,
                                                theme::format_bytes(m.metrics.bytes_downloaded),
                                                m.metrics.pending_dirty_files
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.))
                                            .when_some(ed_opt, |el, ed| {
                                                el.child(tiny_btn(
                                                    SharedString::from(format!("open-mount-{mid}")),
                                                    "打开",
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.bridge.open_mount_in_editor(mid, &ed)
                                                        {
                                                            this.set_status(
                                                                format!("打开失败: {e}"),
                                                                true,
                                                                cx,
                                                            );
                                                        }
                                                    }),
                                                ))
                                            })
                                            .child(tiny_btn(
                                                SharedString::from(format!("flush-mount-{mid}")),
                                                "回传",
                                                cx.listener(move |this, _, _, cx| {
                                                    this.flush_mount(mid, cx);
                                                }),
                                            ))
                                            .child(tiny_btn(
                                                SharedString::from(format!("unmount-{mid}")),
                                                "卸载",
                                                cx.listener(move |this, _, _, cx| {
                                                    this.unmount_folder(mid, cx);
                                                }),
                                            )),
                                    )
                            })
                            .collect::<Vec<_>>(),
                    )
                    .when(!watches.is_empty(), |el| {
                        el.child(
                            div()
                                .mt(px(4.))
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::accent_blue())
                                .child(format!("单文件监听 ({})", watches.len())),
                        )
                        .children(watches.into_iter().map(|w| {
                            let wid = w.id;
                            let name = w
                                .remote_path
                                .file_name()
                                .unwrap_or("file")
                                .to_string();
                            div()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(5.))
                                .bg(theme::bg_surface())
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme::text_primary())
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(theme::text_muted())
                                                .child(w.status),
                                        ),
                                )
                                .child(tiny_btn(
                                    SharedString::from(format!("stop-watch-{wid}")),
                                    "停止",
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge.stop_editor_watch(wid);
                                        this.editor_watches = this.bridge.editor_watches_snapshot();
                                        cx.notify();
                                    }),
                                ))
                        }))
                    }),
            )
    }

    fn render_file_browser(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let breadcrumbs = self.browser.breadcrumbs();
        let row_count = self.browser.visible_indices.len();
        let connected = self.bridge.current_session().is_some();

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::bg_base())
            .overflow_hidden()
            // Breadcrumbs + Filter bar
            .child(
                div()
                    .h(px(38.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .overflow_hidden()
                            .children(breadcrumbs.into_iter().enumerate().map(|(i, (seg, p))| {
                                div()
                                    .id(("crumb", i))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .text_size(px(12.))
                                    .text_color(theme::text_primary())
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.navigate_to(p.clone(), cx);
                                        }),
                                    )
                                    .child(if i == 0 { seg } else { format!("/ {seg}") })
                            })),
                    )
                    .child(div().w(px(220.)).child(self.filter_input.clone())),
            )
            // Column headers
            .child(
                div()
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .bg(theme::bg_sidebar())
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_secondary())
                    .child(self.sort_header("名称", SortColumn::Name, true, cx))
                    .child(
                        div()
                            .w(px(95.))
                            .child(self.sort_header("大小", SortColumn::Size, false, cx)),
                    )
                    .child(
                        div()
                            .w(px(110.))
                            .child(self.sort_header("权限", SortColumn::Permissions, false, cx)),
                    )
                    .child(
                        div()
                            .w(px(145.))
                            .child(self.sort_header("修改时间", SortColumn::Modified, false, cx)),
                    ),
            )
            // Virtualized File List
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            if this.bridge.current_session().is_some() {
                                this.context_menu = Some(ContextMenuState {
                                    position: ev.position,
                                    target: ContextTarget::CurrentDir,
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .when(!connected, |el| {
                        el.child(
                            div()
                                .size_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(8.))
                                .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("MySftp · Metal GPU 加速 SFTP & S3 客户端"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(theme::text_secondary())
                                            .child("支持 SFTP、新老版本 S3 (SigV4/SigV2 · ListV2/V1)、以及「按需下载」本地编辑器整目录编辑"),
                                    ),
                        )
                    })
                    .when(connected, |el| {
                        el.child(
                            uniform_list(
                                "sftp-file-list",
                                row_count,
                                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                                    range
                                        .filter_map(|row_idx| {
                                            let entry = this.browser.visible_entry(row_idx)?.clone();
                                            let is_selected = this
                                                .browser
                                                .selected_path
                                                .as_ref()
                                                .is_some_and(|p| p == &entry.path);
                                            Some(this.render_file_row(row_idx, entry, is_selected, cx))
                                        })
                                        .collect()
                                }),
                            )
                            .size_full(),
                        )
                    }),
            )
    }

    fn sort_header(
        &self,
        label: &'static str,
        col: SortColumn,
        flex_grow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let arrow = if self.browser.sort_col == col {
            match self.browser.sort_order {
                SortOrder::Asc => " ▲",
                SortOrder::Desc => " ▼",
            }
        } else {
            ""
        };
        let mut d = div()
            .id(("hdr", col as usize))
            .cursor_pointer()
            .hover(|s| s.text_color(theme::text_primary()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.browser.toggle_sort(col);
                    cx.notify();
                }),
            )
            .child(format!("{label}{arrow}"));
        if flex_grow {
            d = d.flex_1();
        }
        d
    }

    fn render_file_row(
        &self,
        row_idx: usize,
        entry: FileEntry,
        is_selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_dir = entry.is_dir_or_link_to_dir();
        let (badge, badge_color) = if entry.kind == FileKind::Symlink {
            ("LNK", theme::badge_link())
        } else if is_dir {
            ("DIR", theme::badge_dir())
        } else {
            ("FILE", theme::text_muted())
        };

        let display_name = match &entry.metadata.symlink_target {
            Some(t) => format!("{} -> {t}", entry.name),
            None => entry.name.clone(),
        };
        let size_str = if is_dir {
            "--".to_string()
        } else {
            entry
                .metadata
                .size
                .map(theme::format_bytes)
                .unwrap_or_else(|| "--".into())
        };
        let perm_str = entry
            .metadata
            .permissions
            .map(|p| p.symbolic_string())
            .unwrap_or_else(|| "---------".into());
        let mtime_str = entry
            .metadata
            .mtime
            .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "--".into());

        let entry_left = entry.clone();
        let entry_right = entry.clone();
        let default_file_ed = self.default_file_editor();

        div()
            .id(("file-row", row_idx))
            .h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .cursor_pointer()
            .when(is_selected, |el| el.bg(theme::bg_selected()))
            .when(!is_selected, |el| el.hover(|s| s.bg(theme::bg_hover())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.context_menu = None;
                    this.browser.selected_path = Some(entry_left.path.clone());
                    if ev.click_count >= 2 {
                        if entry_left.is_dir_or_link_to_dir() {
                            this.navigate_to(entry_left.path.clone(), cx);
                        } else if let Some(ed) = default_file_ed.clone() {
                            this.open_file_in_editor(entry_left.path.clone(), ed, cx);
                        }
                    } else {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.browser.selected_path = Some(entry_right.path.clone());
                    this.context_menu = Some(ContextMenuState {
                        position: ev.position,
                        target: ContextTarget::Entry(entry_right.clone()),
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(3.))
                            .bg(theme::bg_elevated())
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(badge_color)
                            .child(badge),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme::text_primary())
                            .child(display_name),
                    ),
            )
            .child(
                div()
                    .w(px(95.))
                    .text_size(px(12.))
                    .text_color(theme::text_secondary())
                    .child(size_str),
            )
            .child(
                div()
                    .w(px(110.))
                    .text_size(px(11.5))
                    .text_color(theme::text_muted())
                    .child(perm_str),
            )
            .child(
                div()
                    .w(px(145.))
                    .text_size(px(11.5))
                    .text_color(theme::text_muted())
                    .child(mtime_str),
            )
            .into_any_element()
    }

    fn render_bottom_drawer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let transfers = self.transfers.clone();
        let mounts = self.mounts.clone();
        let latest_bps = *self.speed_history.last().unwrap_or(&0.0);

        div()
            .flex()
            .flex_col()
            .bg(theme::bg_sidebar())
            .border_t_1()
            .border_color(theme::border())
            // Header bar
            .child(
                div()
                    .h(px(32.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(tab_btn(
                                "tab-xfer",
                                format!("传输队列 ({})", transfers.len()),
                                self.drawer_tab == DrawerTab::Transfers,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::Transfers;
                                    this.drawer_open = true;
                                    cx.notify();
                                }),
                            ))
                            .child(tab_btn(
                                "tab-vfs",
                                format!("按需挂载动态 ({})", mounts.len()),
                                self.drawer_tab == DrawerTab::VfsActivity,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_tab = DrawerTab::VfsActivity;
                                    this.drawer_open = true;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme::text_secondary())
                                    .child(theme::format_speed(latest_bps)),
                            )
                            .child(speed_sparkline(self.speed_history.clone()))
                            .child(tiny_btn(
                                "btn-toggle-drawer",
                                if self.drawer_open { "收起" } else { "展开" },
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_open = !this.drawer_open;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when(self.drawer_open, |el| {
                el.child(
                    div()
                        .id("drawer-body")
                        .h(px(150.))
                        .overflow_y_scroll()
                        .p(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(self.drawer_tab == DrawerTab::Transfers, |el| {
                            el.when(transfers.is_empty(), |e| {
                                e.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::text_muted())
                                        .child("当前无传输任务"),
                                )
                            })
                            .children(transfers.into_iter().map(|(id, state, snap)| {
                                let pct = (snap.progress_fraction() * 100.0).round() as u32;
                                let bar_w = (snap.progress_fraction() * 160.0) as f32;
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(5.))
                                    .bg(theme::bg_surface())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(theme::text_primary())
                                            .child(format!(
                                                "{state:?} · {} / {} ({pct}%)",
                                                theme::format_bytes(snap.bytes_transferred),
                                                theme::format_bytes(snap.total_bytes),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .w(px(160.))
                                                    .h(px(6.))
                                                    .rounded(px(3.))
                                                    .bg(theme::bg_base())
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(px(bar_w))
                                                            .rounded(px(3.))
                                                            .bg(theme::accent_blue()),
                                                    ),
                                            )
                                            .when(
                                                matches!(state, TransferState::Running | TransferState::Queued),
                                                |d| {
                                                    d.child(tiny_btn(
                                                        SharedString::from(format!("cancel-xfer-{id}")),
                                                        "取消",
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.bridge.manager.cancel(id);
                                                            cx.notify();
                                                        }),
                                                    ))
                                                },
                                            ),
                                    )
                            }))
                        })
                        .when(self.drawer_tab == DrawerTab::VfsActivity, |el| {
                            let mut logs = Vec::new();
                            for m in mounts {
                                for log in m.recent_events {
                                    logs.push(log);
                                }
                            }
                            logs.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
                            el.when(logs.is_empty(), |e| {
                                e.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme::text_muted())
                                        .child("尚无按需下载/回传记录。挂载目录后，仅在打开具体文件时触发按需下载。"),
                                )
                            })
                            .children(logs.into_iter().take(40).map(|log| {
                                let ts = log.timestamp.format("%H:%M:%S").to_string();
                                let (tag, color, desc) = match log.event {
                                    VfsEvent::Mounted { remote_root, mount_point } => (
                                        "MOUNT",
                                        theme::accent_green(),
                                        format!("{remote_root} -> {mount_point}"),
                                    ),
                                    VfsEvent::Unmounted { remote_root } => (
                                        "UMOUNT",
                                        theme::text_muted(),
                                        format!("{remote_root}"),
                                    ),
                                    VfsEvent::DirListed { remote_dir, entries } => (
                                        "LIST",
                                        theme::text_secondary(),
                                        format!("{remote_dir} ({entries} 项元数据，0 文件下载)"),
                                    ),
                                    VfsEvent::FileHydrating { remote_path, size } => (
                                        "FETCHING",
                                        theme::accent_amber(),
                                        format!("{remote_path} ({})", theme::format_bytes(size)),
                                    ),
                                    VfsEvent::FileHydrated { remote_path, bytes } => (
                                        "按需下载",
                                        theme::accent_blue(),
                                        format!("{remote_path} ({})", theme::format_bytes(bytes)),
                                    ),
                                    VfsEvent::FileDirty { remote_path } => (
                                        "待回传",
                                        theme::accent_amber(),
                                        format!("{remote_path}"),
                                    ),
                                    VfsEvent::FileUploaded { remote_path, bytes } => (
                                        "自动回传",
                                        theme::accent_green(),
                                        format!("{remote_path} ({})", theme::format_bytes(bytes)),
                                    ),
                                    VfsEvent::FileUploadError { remote_path, error } => (
                                        "回传失败",
                                        theme::accent_red(),
                                        format!("{remote_path}: {error}"),
                                    ),
                                };
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(11.5))
                                    .child(
                                        div()
                                            .text_color(theme::text_muted())
                                            .child(ts),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(3.))
                                            .bg(theme::bg_elevated())
                                            .text_color(color)
                                            .child(tag),
                                    )
                                    .child(
                                        div()
                                            .text_color(theme::text_primary())
                                            .child(desc),
                                    )
                            }))
                        }),
                )
            })
    }

    fn render_context_menu(
        &self,
        menu: &ContextMenuState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vp = window.viewport_size();
        let left = menu.position.x.min((vp.width - px(260.)).max(px(8.)));
        let top = menu.position.y.min((vp.height - px(360.)).max(px(8.)));
        let editors = self.bridge.editors.clone();
        let caps = self.bridge.current_capabilities();

        let mut panel = div()
            .absolute()
            .left(left)
            .top(top)
            .w(px(250.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        match &menu.target {
            ContextTarget::Entry(entry) if entry.is_dir_or_link_to_dir() => {
                let dir_path = entry.path.clone();
                let entry_dl = entry.clone();
                let entry_zip = entry.clone();
                let entry_del = entry.clone();
                let path_chmod = entry.path.clone();
                let path_rename = entry.path.clone();
                let path_copy = entry.path.clone();
                let path_cp = entry.path.clone();
                let path_clip = entry.path.as_str().to_string();

                panel = panel.child(menu_section_title("在本地编辑器打开文件夹 (按需下载)"));
                for (i, ed) in editors
                    .iter()
                    .filter(|e| e.supports_folders)
                    .take(5)
                    .enumerate()
                {
                    let dp = dir_path.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-open-dir", i),
                        format!("用 {} 打开文件夹", ed.name),
                        Some(theme::accent_green()),
                        cx.listener(move |this, _, _, cx| {
                            this.open_folder_in_editor(dp.clone(), ed_c.clone(), cx);
                        }),
                    ));
                }
                panel = panel
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-enter-dir",
                        "进入文件夹",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.navigate_to(dir_path.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-dl-dir",
                        "下载整个文件夹到 ~/Downloads",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.download_entry(entry_dl.clone(), cx);
                        }),
                    ))
                    .when(caps.contains(Capabilities::ARCHIVE), |el| {
                        el.child(menu_item(
                            "ctx-zip-dir",
                            "远端压缩为 .tar.gz",
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.compress_entry(entry_zip.clone(), cx);
                            }),
                        ))
                    })
                    .child(menu_divider())
                    .when(caps.contains(Capabilities::POSIX_PERMS), |el| {
                        el.child(menu_item(
                            "ctx-chmod-dir",
                            "修改权限 (chmod)",
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input = cx.new(|cx| TextInput::new("755", cx).with_value("755"));
                                this.modal = Some(ModalState::Chmod {
                                    path: path_chmod.clone(),
                                    input,
                                    recursive: false,
                                    dirs_only: false,
                                    files_only: false,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "ctx-rename-dir",
                        "重命名 / 移动",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| {
                                TextInput::new("新路径", cx).with_value(path_rename.as_str())
                            });
                            this.modal = Some(ModalState::Rename {
                                from: path_rename.clone(),
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-srvcp-dir",
                        "服务端复制",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| {
                                TextInput::new("目标路径", cx)
                                    .with_value(format!("{}_copy", path_cp.as_str()))
                            });
                            this.modal = Some(ModalState::ServerCopy {
                                src: path_cp.clone(),
                                recursive: true,
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-copy-path-dir",
                        "复制远程路径",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            let _ = &path_copy;
                            cx.write_to_clipboard(ClipboardItem::new_string(path_clip.clone()));
                            this.context_menu = None;
                            this.set_status("已复制路径到剪贴板", false, cx);
                        }),
                    ))
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-del-dir",
                        "删除文件夹",
                        Some(theme::accent_red()),
                        cx.listener(move |this, _, _, cx| {
                            this.delete_entry(entry_del.clone(), cx);
                        }),
                    ));
            }
            ContextTarget::Entry(entry) => {
                let fpath = entry.path.clone();
                let entry_prev = entry.clone();
                let entry_dl = entry.clone();
                let entry_sha = entry.clone();
                let entry_zip = entry.clone();
                let entry_unzip = entry.clone();
                let entry_del = entry.clone();
                let path_chmod = entry.path.clone();
                let path_rename = entry.path.clone();
                let path_cp = entry.path.clone();
                let path_clip = entry.path.as_str().to_string();
                let lower_name = entry.name.to_lowercase();
                let is_archive = lower_name.ends_with(".tar.gz")
                    || lower_name.ends_with(".tgz")
                    || lower_name.ends_with(".zip")
                    || lower_name.ends_with(".tar");

                panel = panel.child(menu_section_title("在本地编辑器编辑 (保存自动回传)"));
                for (i, ed) in editors.iter().take(5).enumerate() {
                    let fp = fpath.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-open-file", i),
                        format!("用 {} 编辑", ed.name),
                        Some(theme::accent_blue()),
                        cx.listener(move |this, _, _, cx| {
                            this.open_file_in_editor(fp.clone(), ed_c.clone(), cx);
                        }),
                    ));
                }
                panel = panel
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-preview",
                        "快速预览 (前 64 KiB)",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.preview_file(entry_prev.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-dl-file",
                        "下载到 ~/Downloads",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.download_entry(entry_dl.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-sha",
                        "计算 SHA-256 校验和",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.compute_checksum(entry_sha.clone(), cx);
                        }),
                    ))
                    .when(caps.contains(Capabilities::ARCHIVE), |el| {
                        el.child(menu_item(
                            "ctx-zip-file",
                            "远端压缩为 .tar.gz",
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.compress_entry(entry_zip.clone(), cx);
                            }),
                        ))
                        .when(is_archive, |el| {
                            el.child(menu_item(
                                "ctx-unzip",
                                "远端解压到当前目录",
                                None,
                                cx.listener(move |this, _, _, cx| {
                                    this.uncompress_entry(entry_unzip.clone(), cx);
                                }),
                            ))
                        })
                    })
                    .child(menu_divider())
                    .when(caps.contains(Capabilities::POSIX_PERMS), |el| {
                        el.child(menu_item(
                            "ctx-chmod-file",
                            "修改权限 (chmod)",
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input = cx.new(|cx| TextInput::new("644", cx).with_value("644"));
                                this.modal = Some(ModalState::Chmod {
                                    path: path_chmod.clone(),
                                    input,
                                    recursive: false,
                                    dirs_only: false,
                                    files_only: false,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "ctx-rename-file",
                        "重命名 / 移动",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| {
                                TextInput::new("新路径", cx).with_value(path_rename.as_str())
                            });
                            this.modal = Some(ModalState::Rename {
                                from: path_rename.clone(),
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-srvcp-file",
                        "服务端复制",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| {
                                TextInput::new("目标路径", cx)
                                    .with_value(format!("{}.copy", path_cp.as_str()))
                            });
                            this.modal = Some(ModalState::ServerCopy {
                                src: path_cp.clone(),
                                recursive: false,
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-copy-path-file",
                        "复制远程路径",
                        None,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path_clip.clone()));
                            this.context_menu = None;
                            this.set_status("已复制路径到剪贴板", false, cx);
                        }),
                    ))
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-del-file",
                        "删除文件",
                        Some(theme::accent_red()),
                        cx.listener(move |this, _, _, cx| {
                            this.delete_entry(entry_del.clone(), cx);
                        }),
                    ));
            }
            ContextTarget::CurrentDir => {
                let cur_dir = self.browser.current_dir.clone();
                panel = panel.child(menu_section_title("当前文件夹操作"));
                for (i, ed) in editors
                    .iter()
                    .filter(|e| e.supports_folders)
                    .take(4)
                    .enumerate()
                {
                    let dp = cur_dir.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-cur-dir", i),
                        format!("在 {} 中打开当前文件夹 (按需下载)", ed.name),
                        Some(theme::accent_green()),
                        cx.listener(move |this, _, _, cx| {
                            this.open_folder_in_editor(dp.clone(), ed_c.clone(), cx);
                        }),
                    ));
                }
                panel = panel
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-new-dir",
                        "新建文件夹",
                        None,
                        cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| TextInput::new("新文件夹名称", cx));
                            this.modal = Some(ModalState::NewFolder { input });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-new-file",
                        "新建空文件",
                        None,
                        cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| TextInput::new("新文件名称", cx));
                            this.modal = Some(ModalState::NewFile { input });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-upload-here",
                        "上传本地文件...",
                        None,
                        cx.listener(|this, _, _, cx| this.pick_and_upload_local_file(cx)),
                    ))
                    .child(menu_item(
                        "ctx-refresh-here",
                        "刷新目录",
                        None,
                        cx.listener(|this, _, _, cx| this.refresh_current(cx)),
                    ));
            }
        }

        div()
            .id("context-overlay")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(panel)
    }

    fn render_modal(&self, modal: &ModalState, cx: &mut Context<Self>) -> impl IntoElement {
        let card = match modal {
            ModalState::HostKey { prompt, .. } => {
                let is_changed = matches!(prompt.status, HostKeyStatus::Changed { .. });
                let title = if is_changed {
                    "警告：远端主机指纹已变更！"
                } else {
                    "未知 SSH 主机指纹确认"
                };
                div()
                    .w(px(460.))
                    .p(px(18.))
                    .rounded(px(10.))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(if is_changed {
                        theme::accent_red()
                    } else {
                        theme::border_strong()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if is_changed {
                                theme::accent_red()
                            } else {
                                theme::text_primary()
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "主机: {}:{}\n算法: {}\n指纹: {}",
                                prompt.host, prompt.port, prompt.algorithm, prompt.fingerprint_sha256
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(small_btn(
                                "hk-reject",
                                "拒绝",
                                cx.listener(|this, _, _, cx| {
                                    if let Some(ModalState::HostKey {
                                        reply: Some(tx), ..
                                    }) = this.modal.take()
                                    {
                                        let _ = tx.send(HostKeyDecision::Reject);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(small_btn(
                                "hk-once",
                                "仅本次信任",
                                cx.listener(|this, _, _, cx| {
                                    if let Some(ModalState::HostKey {
                                        reply: Some(tx), ..
                                    }) = this.modal.take()
                                    {
                                        let _ = tx.send(HostKeyDecision::AcceptOnce);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(action_btn(
                                "hk-save",
                                "信任并保存到 known_hosts",
                                theme::accent_green(),
                                cx.listener(|this, _, _, cx| {
                                    if let Some(ModalState::HostKey {
                                        reply: Some(tx), ..
                                    }) = this.modal.take()
                                    {
                                        let _ = tx.send(HostKeyDecision::AcceptAndSave);
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
            }
            ModalState::Password {
                username,
                host,
                input,
                ..
            } => modal_card(
                format!("输入密码 ({username}@{host})"),
                div().child(input.clone()),
                "取消",
                "确认",
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::Password {
                        reply: Some(tx), ..
                    }) = this.modal.take()
                    {
                        let _ = tx.send(None);
                    }
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::Password { input, reply, .. }) = this.modal.take() {
                        let val = input.read(cx).value().to_string();
                        if let Some(tx) = reply {
                            let _ = tx.send(Some(val));
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::Passphrase {
                key_path, input, ..
            } => modal_card(
                format!("解锁私钥口令 ({key_path})"),
                div().child(input.clone()),
                "取消",
                "解锁",
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::Passphrase {
                        reply: Some(tx), ..
                    }) = this.modal.take()
                    {
                        let _ = tx.send(None);
                    }
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::Passphrase { input, reply, .. }) = this.modal.take() {
                        let val = input.read(cx).value().to_string();
                        if let Some(tx) = reply {
                            let _ = tx.send(Some(val));
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::KeyboardInteractive {
                name,
                instructions,
                prompts,
                inputs,
                ..
            } => modal_card(
                if name.is_empty() {
                    "多因素认证 (Keyboard-Interactive)".to_string()
                } else {
                    name.clone()
                },
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(!instructions.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::text_secondary())
                                .child(instructions.clone()),
                        )
                    })
                    .children(prompts.iter().zip(inputs.iter()).map(|(p, inp)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme::text_secondary())
                                    .child(p.prompt.clone()),
                            )
                            .child(inp.clone())
                    })),
                "取消",
                "提交",
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::KeyboardInteractive {
                        reply: Some(tx), ..
                    }) = this.modal.take()
                    {
                        let _ = tx.send(None);
                    }
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::KeyboardInteractive { inputs, reply, .. }) =
                        this.modal.take()
                    {
                        let ans: Vec<String> =
                            inputs.iter().map(|i| i.read(cx).value().to_string()).collect();
                        if let Some(tx) = reply {
                            let _ = tx.send(Some(ans));
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::NewFolder { input } => modal_card(
                "新建远端文件夹",
                div().child(input.clone()),
                "取消",
                "创建",
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::NewFolder { input }) = this.modal.take() {
                        let name = input.read(cx).value().trim().to_string();
                        if !name.is_empty() {
                            let target = this.browser.current_dir.join(name);
                            let bridge = Arc::clone(&this.bridge);
                            cx.spawn(async move |this, cx| {
                                let rt = Arc::clone(&bridge.rt);
                                let res = rt
                                    .spawn(async move { bridge.mkdir(&target).await })
                                    .await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => {
                                        app.set_status(format!("创建失败: {e}"), true, cx)
                                    }
                                    Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::NewFile { input } => modal_card(
                "新建远端空文件",
                div().child(input.clone()),
                "取消",
                "创建",
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::NewFile { input }) = this.modal.take() {
                        let name = input.read(cx).value().trim().to_string();
                        if !name.is_empty() {
                            let target = this.browser.current_dir.join(name);
                            let bridge = Arc::clone(&this.bridge);
                            cx.spawn(async move |this, cx| {
                                let rt = Arc::clone(&bridge.rt);
                                let res = rt
                                    .spawn(async move { bridge.touch(&target).await })
                                    .await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => {
                                        app.set_status(format!("创建失败: {e}"), true, cx)
                                    }
                                    Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::Rename { .. } => {
                let input = match modal {
                    ModalState::Rename { input, .. } => input.clone(),
                    _ => unreachable!(),
                };
                modal_card(
                    "重命名 / 移动",
                    div().child(input),
                    "取消",
                    "确定",
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::Rename { from, input }) = this.modal.take() {
                            let to_s = input.read(cx).value().trim().to_string();
                            if !to_s.is_empty() {
                                let to = RemotePath::new(to_s);
                                let bridge = Arc::clone(&this.bridge);
                                cx.spawn(async move |this, cx| {
                                    let rt = Arc::clone(&bridge.rt);
                                    let res = rt
                                        .spawn(async move { bridge.rename(&from, &to).await })
                                        .await;
                                    let _ = this.update(cx, |app, cx| match res {
                                        Ok(Ok(())) => app.refresh_current(cx),
                                        Ok(Err(e)) => {
                                            app.set_status(format!("重命名失败: {e}"), true, cx)
                                        }
                                        Err(e) => {
                                            app.set_status(format!("任务失败: {e}"), true, cx)
                                        }
                                    });
                                })
                                .detach();
                            }
                        }
                        cx.notify();
                    }),
                )
            }
            ModalState::ServerCopy { input, .. } => modal_card(
                "服务端直接复制",
                div().child(input.clone()),
                "取消",
                "复制",
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::ServerCopy {
                        src,
                        recursive,
                        input,
                    }) = this.modal.take()
                    {
                        let dst_s = input.read(cx).value().trim().to_string();
                        if !dst_s.is_empty() {
                            let dst = RemotePath::new(dst_s);
                            let bridge = Arc::clone(&this.bridge);
                            cx.spawn(async move |this, cx| {
                                let rt = Arc::clone(&bridge.rt);
                                let res = rt
                                    .spawn(async move {
                                        bridge.server_copy(&src, &dst, recursive).await
                                    })
                                    .await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => {
                                        app.set_status(format!("复制失败: {e}"), true, cx)
                                    }
                                    Err(e) => app.set_status(format!("任务失败: {e}"), true, cx),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::Chmod {
                path,
                input,
                recursive,
                dirs_only,
                files_only,
            } => {
                let rec = *recursive;
                let do_only = *dirs_only;
                let fo_only = *files_only;
                modal_card(
                    format!("修改权限 ({path})"),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(input.clone())
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(toggle_pill(
                                    "chk-rec",
                                    "递归子目录",
                                    rec,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::Chmod { recursive, .. }) =
                                            &mut this.modal
                                        {
                                            *recursive = !*recursive;
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(toggle_pill(
                                    "chk-dirs",
                                    "仅目录",
                                    do_only,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::Chmod {
                                            dirs_only,
                                            files_only,
                                            ..
                                        }) = &mut this.modal
                                        {
                                            *dirs_only = !*dirs_only;
                                            if *dirs_only {
                                                *files_only = false;
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(toggle_pill(
                                    "chk-files",
                                    "仅文件",
                                    fo_only,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::Chmod {
                                            dirs_only,
                                            files_only,
                                            ..
                                        }) = &mut this.modal
                                        {
                                            *files_only = !*files_only;
                                            if *files_only {
                                                *dirs_only = false;
                                            }
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                    "取消",
                    "应用",
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::Chmod {
                            path,
                            input,
                            recursive,
                            dirs_only,
                            files_only,
                        }) = this.modal.take()
                        {
                            let raw_mode = input.read(cx).value().trim().to_string();
                            match u32::from_str_radix(&raw_mode, 8) {
                                Ok(mode) => {
                                    let bridge = Arc::clone(&this.bridge);
                                    let opts = ChmodOptions {
                                        mode,
                                        recursive,
                                        dirs_only,
                                        files_only,
                                    };
                                    cx.spawn(async move |this, cx| {
                                        let rt = Arc::clone(&bridge.rt);
                                        let res = rt
                                            .spawn(async move { bridge.chmod(&path, opts).await })
                                            .await;
                                        let _ = this.update(cx, |app, cx| match res {
                                            Ok(Ok(())) => app.refresh_current(cx),
                                            Ok(Err(e)) => app.set_status(
                                                format!("chmod 失败: {e}"),
                                                true,
                                                cx,
                                            ),
                                            Err(e) => app.set_status(
                                                format!("任务失败: {e}"),
                                                true,
                                                cx,
                                            ),
                                        });
                                    })
                                    .detach();
                                }
                                Err(_) => this.set_status("无效八进制权限（如 755）", true, cx),
                            }
                        }
                        cx.notify();
                    }),
                )
            }
            ModalState::SaveBookmark {
                protocol,
                nickname,
                host,
                port,
                user,
                path,
                s3_region,
                s3_bucket,
                s3_secret,
                s3_use_tls,
                s3_allow_invalid_certs,
                s3_sig,
                s3_style,
                s3_list_api,
            } => {
                let is_s3 = *protocol == ProtocolKind::S3;
                let tls_on = *s3_use_tls;
                let insecure = *s3_allow_invalid_certs;
                let sig = *s3_sig;
                let style = *s3_style;
                let list_api = *s3_list_api;
                modal_card(
                    if is_s3 {
                        "保存 S3 书签 (支持新老版本 S3)"
                    } else {
                        "保存 SFTP 书签"
                    },
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(toggle_pill(
                                    "bm-proto-sftp",
                                    "SFTP",
                                    !is_s3,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::SaveBookmark { protocol, .. }) =
                                            &mut this.modal
                                        {
                                            *protocol = ProtocolKind::Sftp;
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(toggle_pill(
                                    "bm-proto-s3",
                                    "S3 (新/老版本)",
                                    is_s3,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::SaveBookmark { protocol, .. }) =
                                            &mut this.modal
                                        {
                                            *protocol = ProtocolKind::S3;
                                        }
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(nickname.clone())
                        .child(host.clone())
                        .child(port.clone())
                        .child(user.clone())
                        .when(is_s3, |el| {
                            el.child(s3_secret.clone())
                                .child(s3_region.clone())
                                .child(s3_bucket.clone())
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .child(toggle_pill(
                                            "bm-s3-sig-auto",
                                            "签名:Auto",
                                            sig == S3SignatureVersion::Auto,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig, ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_sig = S3SignatureVersion::Auto;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-sig-v4",
                                            "SigV4",
                                            sig == S3SignatureVersion::V4,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig, ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_sig = S3SignatureVersion::V4;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-sig-v2",
                                            "SigV2(老)",
                                            sig == S3SignatureVersion::V2,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig, ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_sig = S3SignatureVersion::V2;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-sig-anon",
                                            "匿名",
                                            sig == S3SignatureVersion::Anonymous,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig, ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_sig = S3SignatureVersion::Anonymous;
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .child(toggle_pill(
                                            "bm-s3-style-auto",
                                            "地址:Auto",
                                            style == S3AddressingStyle::Auto,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_style,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_style = S3AddressingStyle::Auto;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-style-path",
                                            "Path",
                                            style == S3AddressingStyle::Path,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_style,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_style = S3AddressingStyle::Path;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-style-vhost",
                                            "Virtual",
                                            style == S3AddressingStyle::VirtualHosted,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_style,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_style = S3AddressingStyle::VirtualHosted;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-list-auto",
                                            "List:Auto",
                                            list_api == S3ListApiVersion::Auto,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_list_api,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_list_api = S3ListApiVersion::Auto;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-list-v2",
                                            "V2",
                                            list_api == S3ListApiVersion::V2,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_list_api,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_list_api = S3ListApiVersion::V2;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-list-v1",
                                            "V1(老)",
                                            list_api == S3ListApiVersion::V1,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_list_api,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_list_api = S3ListApiVersion::V1;
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .child(toggle_pill(
                                            "bm-s3-tls",
                                            if tls_on { "HTTPS" } else { "HTTP" },
                                            tls_on,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_use_tls,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_use_tls = !*s3_use_tls;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-insecure",
                                            "允许自签证书",
                                            insecure,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_allow_invalid_certs,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_allow_invalid_certs =
                                                        !*s3_allow_invalid_certs;
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                )
                        })
                        .child(path.clone()),
                    "取消",
                    "保存",
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::SaveBookmark {
                            protocol,
                            nickname,
                            host,
                            port,
                            user,
                            path,
                            s3_region,
                            s3_bucket,
                            s3_secret,
                            s3_use_tls,
                            s3_allow_invalid_certs,
                            s3_sig,
                            s3_style,
                            s3_list_api,
                        }) = this.modal.take()
                        {
                            let host_v = host.read(cx).value().trim().to_string();
                            let ep = if host_v.is_empty() && protocol == ProtocolKind::S3 {
                                "s3.amazonaws.com".to_string()
                            } else {
                                host_v
                            };
                            if !ep.is_empty() {
                                let mut p = match protocol {
                                    ProtocolKind::Sftp => SftpProfile::new(&ep),
                                    ProtocolKind::S3 => SftpProfile::new_s3(&ep),
                                };
                                let nick_v = nickname.read(cx).value().trim().to_string();
                                p.nickname = if nick_v.is_empty() { ep } else { nick_v };
                                p.port = port.read(cx).value().trim().parse::<u16>().ok();
                                let u_v = user.read(cx).value().trim().to_string();
                                if !u_v.is_empty() {
                                    p.username = Some(u_v);
                                }
                                let path_v = path.read(cx).value().trim().to_string();
                                if !path_v.is_empty() {
                                    p.default_path = Some(path_v);
                                }
                                if protocol == ProtocolKind::S3 {
                                    let reg_v = s3_region.read(cx).value().trim().to_string();
                                    let bkt_v = s3_bucket.read(cx).value().trim().to_string();
                                    let sec_v = s3_secret.read(cx).value().trim().to_string();
                                    p.s3 = Some(S3Options {
                                        region: if reg_v.is_empty() {
                                            "us-east-1".into()
                                        } else {
                                            reg_v
                                        },
                                        bucket: (!bkt_v.is_empty()).then_some(bkt_v),
                                        use_tls: s3_use_tls,
                                        allow_invalid_certs: s3_allow_invalid_certs,
                                        signature_version: s3_sig,
                                        addressing_style: s3_style,
                                        list_api_version: s3_list_api,
                                        ..Default::default()
                                    });
                                    if !sec_v.is_empty() {
                                        let _ = this.bridge.save_s3_secret(&p, &sec_v);
                                    }
                                }
                                if let Err(e) = this.bridge.save_bookmark(&p) {
                                    this.set_status(format!("保存书签失败: {e}"), true, cx);
                                } else {
                                    this.bookmarks = this.bridge.list_bookmarks();
                                    this.set_status(format!("已保存书签 {}", p.nickname), false, cx);
                                }
                            }
                        }
                        cx.notify();
                    }),
                )
            }
            ModalState::Preview { title, content } => div()
                .w(px(640.))
                .max_h(px(480.))
                .p(px(16.))
                .rounded(px(10.))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_strong())
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .child(title.clone()),
                )
                .child(
                    div()
                        .id("preview-scroll")
                        .flex_1()
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .p(px(10.))
                        .rounded(px(6.))
                        .bg(theme::bg_base())
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(content.clone()),
                )
                .child(
                    div().flex().justify_end().child(action_btn(
                        "prev-close",
                        "关闭",
                        theme::accent_blue(),
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    )),
                ),
        };

        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .bg(theme::modal_backdrop())
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(card)
    }
}

impl Focusable for MySftpApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MySftpApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context_menu = self.context_menu.clone();

        div()
            .id("root-window")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(theme::bg_base())
            .text_color(theme::text_primary())
            .font_family(".SystemUIFont")
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_sidebar(cx))
                    .child(self.render_file_browser(cx)),
            )
            .child(self.render_bottom_drawer(cx))
            // Status bar
            .child(
                div()
                    .h(px(24.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(theme::bg_surface())
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(px(11.))
                    .child(
                        div()
                            .text_color(if self.status_is_error {
                                theme::accent_red()
                            } else {
                                theme::text_secondary()
                            })
                            .child(self.status_message.clone()),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(match &self.connected_label {
                                Some(l) => format!("已连接: {l}"),
                                None => "未连接".into(),
                            }),
                    ),
            )
            .when_some(context_menu, |el, menu| {
                el.child(self.render_context_menu(&menu, window, cx))
            })
            .when_some(self.modal.as_ref(), |el, modal| {
                el.child(self.render_modal(modal, cx))
            })
    }
}

fn action_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    bg: gpui::Rgba,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.))
        .py(px(5.))
        .rounded(px(5.))
        .bg(bg)
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(gpui::rgb(0x0d1117))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn small_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(8.))
        .py(px(4.))
        .rounded(px(5.))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border())
        .text_size(px(11.5))
        .text_color(theme::text_primary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn tiny_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(6.))
        .py(px(2.))
        .rounded(px(4.))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border())
        .text_size(px(10.5))
        .text_color(theme::text_secondary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
            cx.stop_propagation();
            on_click(ev, w, cx);
        })
        .child(label.into())
}

fn tab_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(8.))
        .py(px(3.))
        .rounded(px(4.))
        .bg(if active {
            theme::bg_elevated()
        } else {
            theme::bg_sidebar()
        })
        .text_size(px(11.5))
        .text_color(if active {
            theme::text_primary()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn toggle_pill(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(8.))
        .py(px(4.))
        .rounded(px(4.))
        .bg(if active {
            theme::accent_blue()
        } else {
            theme::bg_base()
        })
        .border_1()
        .border_color(theme::border())
        .text_size(px(11.5))
        .text_color(if active {
            gpui::rgb(0x0d1117)
        } else {
            theme::text_secondary()
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn menu_section_title(label: &'static str) -> impl IntoElement {
    div()
        .px(px(10.))
        .py(px(4.))
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .child(label)
}

fn menu_divider() -> impl IntoElement {
    div()
        .my(px(4.))
        .h(px(1.))
        .w_full()
        .bg(theme::border())
}

fn menu_item(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    accent: Option<gpui::Rgba>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.))
        .py(px(5.))
        .text_size(px(12.))
        .text_color(accent.unwrap_or_else(theme::text_primary))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn modal_card(
    title: impl Into<SharedString>,
    body: impl IntoElement,
    cancel_label: &'static str,
    ok_label: &'static str,
    on_cancel: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_ok: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    div()
        .w(px(420.))
        .p(px(18.))
        .rounded(px(10.))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_strong())
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .text_size(px(14.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(theme::text_primary())
                .child(title.into()),
        )
        .child(body)
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(small_btn("modal-cancel", cancel_label, on_cancel))
                .child(action_btn("modal-ok", ok_label, theme::accent_blue(), on_ok)),
        )
}
