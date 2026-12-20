use crate::i18n::tr;
use crate::bridge::{
    BackendBridge, EditorWatchInfo, GuiInteractionRequest, MountedFolderInfo, SshConfigHost,
};
use crate::browser_state::{BrowserState, SortColumn, SortOrder};
use crate::text_input::TextInput;
use crate::theme;
use core_model::{
    Capabilities, ChecksumAlgo, FileEntry, FileKind, ProtocolKind, RemotePath, S3AddressingStyle,
    S3ListApiVersion, S3Options, S3SignatureVersion, SftpProfile,
};
use core_proto::{
    ChmodOptions, HostKeyDecision, HostKeyPrompt, HostKeyStatus, KeyboardInteractivePrompt,
};
use core_vfs::LocalEditor;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString,
    Styled, Window, div, prelude::*, px, uniform_list,
};
use proto_s3::{S3Credentials, parse_s3_uri};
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

mod synchronize;
mod relay;
mod limits;
mod object;
mod search;

enum ModalState {
    Object(Box<object::Object>),
    Search(Vec<FileEntry>),
    Limits(limits::Limits),
    Sync(synchronize::Review),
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
    MoveSelection { entries: Vec<FileEntry>, input: Entity<TextInput> },
    Chmod {
        paths: Vec<RemotePath>,
        input: Entity<TextInput>,
        recursive: bool,
        dirs_only: bool,
        files_only: bool,
    },
    SaveBookmark {
        editing_id: Option<Uuid>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BookmarkCategory {
    All,
    Sftp,
    S3,
    SshConfig,
}

fn partition_bookmarks(bookmarks: &[SftpProfile]) -> (Vec<SftpProfile>, Vec<SftpProfile>) {
    let mut sftp = Vec::new();
    let mut s3 = Vec::new();
    for bm in bookmarks {
        if bm.is_s3() {
            s3.push(bm.clone());
        } else {
            sftp.push(bm.clone());
        }
    }
    (sftp, s3)
}

pub struct BookmarksChanged;
impl gpui::EventEmitter<BookmarksChanged> for MySftpApp {}

pub struct OpenSshTerminal(pub Vec<String>, pub core_model::SftpProfile, pub RemotePath);
impl gpui::EventEmitter<OpenSshTerminal> for MySftpApp {}

pub struct MySftpApp {
    bridge: Arc<BackendBridge>,
    window: gpui::AnyWindowHandle,
    focus_handle: FocusHandle,
    browser: BrowserState,
    search: Option<tokio::task::AbortHandle>,
    drag_origin: Option<(Point<Pixels>, usize)>,
    quick_connect_input: Entity<TextInput>,
    filter_input: Entity<TextInput>,
    bookmarks: Vec<SftpProfile>,
    ssh_hosts: Vec<SshConfigHost>,
    mounts: Vec<MountedFolderInfo>,
    editor_watches: Vec<EditorWatchInfo>,
    bookmarks_open: bool,
    bookmark_category: BookmarkCategory,
    bookmark_updates: Option<gpui::Task<()>>,
    navigation: usize,
    status_message: String,
    status_is_error: bool,
    connecting: bool,
    connected_label: Option<String>,
    context_menu: Option<ContextMenuState>,
    modal: Option<ModalState>,
}

impl MySftpApp {
    pub fn new(bridge: Arc<BackendBridge>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_weak = cx.entity().downgrade();

        let quick_connect_input = cx.new(|cx| {
            let weak_for_submit = app_weak.clone();
            TextInput::new(
                "sftp://user@host  ·  s3://bucket  ·  rclone://remote",
                cx,
            )
            .address()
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
            let search = app_weak.clone();
            TextInput::new("⌕  过滤 · 回车递归 · re: 正则", cx).on_submit(move |val, _, cx| {
                if let Some(ent) = search.upgrade() {
                    ent.update(cx, |app, cx| app.search_tree(val, cx));
                }
            }).on_change(move |val, _window, cx| {
                let f = val.to_string();
                if let Some(ent) = weak_for_change.upgrade() {
                    ent.update(cx, |app, cx| {
                        if let Some(task) = app.search.take() { task.abort(); }
                        app.browser.set_filter(f);
                        cx.notify();
                    });
                }
            })
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            bridge,
            window: window.window_handle(),
            focus_handle,
            browser: BrowserState::new(),
            search: None,
            drag_origin: None,
            quick_connect_input,
            filter_input,
            bookmarks: Vec::new(),
            ssh_hosts: Vec::new(),
            mounts: Vec::new(),
            editor_watches: Vec::new(),
            bookmarks_open: false,
            bookmark_category: BookmarkCategory::All,
            bookmark_updates: None,
            navigation: 0,
            status_message: "选择书签或输入 SFTP / S3 地址连接".into(),
            status_is_error: false,
            connecting: false,
            connected_label: None,
            context_menu: None,
            modal: None,
        }
    }

    fn spawn_interaction_listener(
        window: gpui::AnyWindowHandle,
        host: String,
        mut rx: mpsc::UnboundedReceiver<GuiInteractionRequest>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Some(req) = rx.recv().await {
                if let GuiInteractionRequest::Conflict { ctx, upload, reply } = req {
                    let _ = reply.send(crate::conflicts::ask(window, &host, upload, ctx, cx).await);
                    continue;
                }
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

    pub fn has_overlay(&self) -> bool {
        self.bookmarks_open || self.modal.is_some()
    }

    pub fn tab_title(&self) -> String {
        if self.connecting {
            return if self.modal.is_some() {
                tr("等待认证")
            } else {
                tr("连接中…")
            }
            .into();
        }
        self.connected_label
            .clone()
            .unwrap_or_else(|| tr("新连接").into())
    }

    pub(crate) fn manage_ssh(&mut self, cx: &mut Context<Self>) {
        self.bookmark_category = BookmarkCategory::Sftp;
        if !self.bookmarks_open {
            self.toggle_bookmarks(cx);
        }
        cx.notify();
    }

    pub fn toggle_bookmarks(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        self.context_menu = None;
        self.bookmarks_open = !self.bookmarks_open;
        if self.bookmarks_open {
            self.bookmarks = self.bridge.list_bookmarks();
            self.ssh_hosts = self.bridge.discover_ssh_config_hosts();
            self.mounts = self.bridge.mounted_folders_snapshot();
            self.editor_watches = self.bridge.editor_watches_snapshot();
            self.bookmark_updates = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this
                        .update(cx, |s, cx| {
                            s.mounts = s.bridge.mounted_folders_snapshot();
                            s.editor_watches = s.bridge.editor_watches_snapshot();
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        } else {
            self.bookmark_updates = None;
        }
        cx.notify();
    }

    fn handle_interaction_request(&mut self, req: GuiInteractionRequest, cx: &mut Context<Self>) {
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
            GuiInteractionRequest::Conflict { .. } => return,
        });
        cx.notify();
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        let msg = msg.into();
        if is_error {
            tracing::warn!(target: "app_gpui::sftp", "{msg}");
        } else {
            tracing::debug!(target: "app_gpui::sftp", "{msg}");
        }
        self.status_message = msg;
        self.status_is_error = is_error;
        cx.notify();
    }

    fn open_external(&mut self, name: String, mounted: Option<PathBuf>, root: RemotePath, cx: &mut Context<Self>) {
        if self.connecting { return; }
        let label = mounted.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| format!("rclone://{name}"));
        let connection = self.bridge.new_connection(&label, None);
        Self::spawn_interaction_listener(self.window, label.clone(), connection.take_interaction_rx().unwrap(), cx);
        self.connecting = true;
        self.set_status(tf!("正在连接 {label}…", "Connecting to {label}…"), false, cx);
        cx.spawn(async move |this, cx| {
            let bridge = connection.clone();
            let dir = root.clone();
            let result = connection.rt.spawn(async move { bridge.connect_external(name, mounted, &dir).await }).await;
            let _ = this.update(cx, |s, cx| {
                s.connecting = false;
                match result {
                    Ok(Ok(entries)) => {
                        s.navigation += 1;
                        s.context_menu = None;
                        s.modal = None;
                        s.bridge = connection;
                        s.connected_label = Some(label.clone());
                        s.browser.set_directory(root, entries);
                        s.quick_connect_input.update(cx, |input, cx| input.connected(Some(label.clone()), cx));
                        s.set_status(label, false, cx);
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        }).detach();
    }

    fn pick_volume(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false, directories: true, multiple: false,
            prompt: Some(tf!("打开已挂载的目录", "Open Mounted Folder").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picker.await && let Some(path) = paths.pop() {
                let _ = this.update(cx, |s, cx| s.open_external(String::new(), Some(path), RemotePath::root(), cx));
            }
        }).detach();
    }

    fn connect_from_uri(&mut self, raw: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if let Some(profile) = self.bridge.active_profile() {
                self.connect_profile(profile, cx);
                return;
            }
            self.set_status(tr("请输入目标主机或 sftp:// / s3:// URI"), true, cx);
            return;
        }
        if let Some(address) = trimmed.strip_prefix("rclone://") {
            let (name, path) = address.split_once('/').unwrap_or((address, ""));
            if let Err(e) = proto_sftp::rclone::remote_name(name) {
                self.set_status(e.to_string(), true, cx);
                return;
            }
            self.open_external(name.into(), None, RemotePath::root().join(path), cx);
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
                    self.set_status(tf!("无效 S3 URI: {e}", "Invalid S3 URI: {e}"), true, cx);
                }
            }
            return;
        }
        let profile = if trimmed.starts_with("sftp://") || trimmed.starts_with("ssh://") {
            match Url::parse(trimmed) {
                Ok(url) => {
                    let Some(host) = url.host_str() else {
                        self.set_status(tr("URI 缺少主机名"), true, cx);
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
                    self.set_status(tf!("无效 URI: {e}", "Invalid URI: {e}"), true, cx);
                    return;
                }
            }
        } else {
            SftpProfile::new(trimmed)
        };
        self.connect_profile_with_creds(profile, None, cx);
    }

    pub(crate) fn connect_profile(&mut self, profile: SftpProfile, cx: &mut Context<Self>) {
        self.connect_profile_with_creds(profile, None, cx);
    }

    pub(crate) fn matches_remote(&self, target: &SftpProfile) -> bool {
        !self.connecting && self.bridge.current_session().is_some()
            && self.bridge.active_profile().is_some_and(|p| same_endpoint(&p, target))
    }

    pub(crate) fn upload_local_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.upload_to(paths, self.browser.current_dir.clone(), cx);
    }

    pub(crate) fn upload_to(&mut self, paths: Vec<PathBuf>, target_dir: RemotePath, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if self.bridge.current_session().is_none() {
            self.set_status(tr("请先连接服务器后再拖入上传"), true, cx);
            return;
        }
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        let count = paths.len();
        self.set_status(tf!("正在上传 {count} 个项目到 {target_dir}...", "Uploading {count} items to {target_dir}…"), false, cx);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(crate::conflicts::batch(true, async move {
                    let mut uploaded = 0usize;
                    let mut last_err: Option<core_model::CoreError> = None;
                    let jobs: Vec<_> = paths.into_iter().map(|local| bridge.upload_local_path(local, &target_dir)).collect();
                    for job in jobs {
                        match job.await {
                            Ok(()) => uploaded += 1,
                            Err(e @ core_model::CoreError::Cancelled) => return (uploaded, Some(e)),
                            Err(e) => last_err = Some(e),
                        }
                    }
                    (uploaded, last_err)
                }))
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok((uploaded, None)) => {
                    app.set_status(tf!("上传已处理 {uploaded} 项", "Processed {uploaded} upload items"), false, cx);
                    app.refresh_current(cx);
                }
                Ok((uploaded, Some(e))) => {
                    app.set_status(tf!("上传已处理 {uploaded} 项，失败: {e}", "Processed {uploaded} upload items. Error: {e}"), true, cx);
                    if uploaded > 0 {
                        app.refresh_current(cx);
                    }
                }
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn connect_profile_with_creds(
        &mut self,
        profile: SftpProfile,
        s3_creds: Option<S3Credentials>,
        cx: &mut Context<Self>,
    ) {
        self.connect_and_upload(profile, s3_creds, Vec::new(), cx);
    }

    // The upload belongs to this connection attempt. Dropping the future,
    // cancelling authentication or failing to list the directory discards it.
    pub(crate) fn connect_and_upload(
        &mut self,
        profile: SftpProfile,
        s3_creds: Option<S3Credentials>,
        uploads: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.connecting {
            return;
        }
        if self.bookmarks_open {
            self.toggle_bookmarks(cx);
        }
        self.connecting = true;
        self.context_menu = None;
        let label = if profile.nickname.is_empty() {
            profile.host.clone()
        } else {
            profile.nickname.clone()
        };
        tracing::info!(
            target: "app_gpui::sftp",
            label = %label,
            host = %profile.host,
            port = profile.effective_port(),
            s3 = profile.is_s3(),
            "connecting"
        );
        self.set_status(tf!("正在连接 {label}...", "Connecting to {label}…"), false, cx);

        // Keep the URI hint free of passwords, tokens and S3 access keys.
        let host = if profile.host.contains(':') && !profile.host.starts_with('[') {
            format!("[{}]", profile.host)
        } else {
            profile.host.clone()
        };
        let port = profile.effective_port();
        let address = if profile.is_s3() {
            let opts = profile.s3_options();
            format!(
                "s3+{}://{host}:{port}/{}",
                if opts.use_tls { "https" } else { "http" },
                opts.bucket.unwrap_or_default()
            )
        } else {
            let user = profile
                .username
                .as_deref()
                .map(|u| format!("{u}@"))
                .unwrap_or_default();
            format!(
                "sftp://{user}{host}:{port}{}",
                profile.default_path.as_deref().unwrap_or("")
            )
        };
        let connection = self.bridge.new_connection(&label, Some(profile.id));
        Self::spawn_interaction_listener(self.window, label.clone(), connection.take_interaction_rx().unwrap(), cx);
        cx.spawn(async move |this, cx| {
            let bridge = Arc::clone(&connection);
            let join = connection
                .rt
                .spawn(async move { bridge.connect_async(profile, s3_creds).await });
            let result = join.await;
            let _ = this.update(cx, |app, cx| {
                app.connecting = false;
                match result {
                    Ok(Ok((dir, entries))) => {
                        app.navigation += 1;
                        app.context_menu = None;
                        app.modal = None;
                        app.bridge = connection;
                        app.connected_label = Some(label.clone());
                        app.browser.set_directory(dir.clone(), entries);
                        app.quick_connect_input
                            .update(cx, |input, cx| input.connected(Some(address), cx));
                        app.set_status(
                            tf!("{dir} ({} 项)", "{dir} ({} items)", app.browser.entries.len()),
                            false,
                            cx,
                        );
                        tracing::info!(
                            target: "app_gpui::sftp",
                            label = %label,
                            dir = %dir,
                            entries = app.browser.entries.len(),
                            "connected"
                        );
                        if !uploads.is_empty() {
                            app.upload_to(uploads, dir, cx);
                        }
                    }
                    Ok(Err(err)) => {
                        tracing::error!(target: "app_gpui::sftp", label = %label, "connection failed: {err}");
                        app.set_status(tf!("连接失败: {err}", "Connection failed: {err}"), true, cx);
                    }
                    Err(e) => {
                        tracing::error!(target: "app_gpui::sftp", label = %label, "connection task error: {e}");
                        app.set_status(tf!("内部任务异常: {e}", "Internal task failed: {e}"), true, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn navigate_to(&mut self, dir: RemotePath, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.navigation += 1;
        let navigation = self.navigation;
        self.set_status(tf!("正在加载 {dir}...", "Loading {dir}…"), false, cx);
        cx.spawn(async move |this, cx| {
            let dir_c = dir.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt.spawn(async move { bridge.list_dir(&dir_c).await }).await;
            let _ = this.update(cx, |app, cx| {
                if app.navigation != navigation {
                    return;
                }
                match res {
                    Ok(Ok(entries)) => {
                        let count = entries.len();
                        app.browser.set_directory(dir.clone(), entries);
                        app.set_status(tf!("{dir} ({count} 项)", "{dir} ({count} items)"), false, cx);
                    }
                    Ok(Err(e)) => app.set_status(tf!("列出目录失败: {e}", "Could not list folder: {e}"), true, cx),
                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
                }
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
        let ed_name = tr(&editor.name).to_owned();
        self.set_status(
            tf!("正在按需挂载 {dir} 并在 {ed_name} 中打开...", "Mounting {dir} and opening it in {ed_name}…"),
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
                    app.mounts = app.bridge.mounted_folders_snapshot();
                    app.set_status(
                        tf!("已按需挂载 {} -> {} (将在打开具体文件时按需下载)", "Mounted {} at {}. Files download when opened.",
                            info.remote_root,
                            info.mount_point.display()
                        ),
                        false,
                        cx,
                    );
                }
                Ok(Err(e)) => app.set_status(tf!("按需挂载失败: {e}", "Mount failed: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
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
        let ed_name = tr(&editor.name).to_owned();
        self.set_status(
            tf!("正在下载并在 {ed_name} 中打开 {file}...", "Downloading and opening {file} in {ed_name}…"),
            false,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.edit_file_locally(file, editor).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(info)) => {
                    app.editor_watches = app.bridge.editor_watches_snapshot();
                    app.set_status(
                        tf!("已在 {ed_name} 打开 {}（保存文件将自动静默回传）", "Opened in {ed_name}: {}. Saves upload automatically.",
                            info.remote_path
                        ),
                        false,
                        cx,
                    );
                }
                Ok(Err(e)) => app.set_status(tf!("打开编辑器失败: {e}", "Could not open editor: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn download_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.download_entries(vec![entry], None, cx);
    }

    fn choose_download(&mut self, entries: Vec<FileEntry>, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = self.bridge.clone();
        if entries.len() == 1 && !entries[0].is_dir_or_link_to_dir() {
            let picker = cx.prompt_for_new_path(&BackendBridge::download_folder(), Some(&entries[0].name));
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(path))) = picker.await {
                    let _ = this.update(cx, |s, cx| {
                        if Arc::ptr_eq(&bridge, &s.bridge) { s.download_entries(entries, Some(path), cx); }
                    });
                }
            }).detach();
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false, directories: true, multiple: false, prompt: Some(tf!("选择下载目录", "Select download folder").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picker.await && let Some(folder) = paths.pop() {
                let _ = this.update(cx, |s, cx| {
                    if entries.is_empty() {
                        match BackendBridge::set_download_folder(&folder) {
                            Ok(()) => s.set_status(tf!("下载目录 {}", "Download folder {}", folder.display()), false, cx),
                            Err(e) => s.set_status(e.to_string(), true, cx),
                        }
                    } else if Arc::ptr_eq(&bridge, &s.bridge) {
                        s.download_entries(entries, Some(folder), cx);
                    }
                });
            }
        }).detach();
    }

    fn download_entries(&mut self, entries: Vec<FileEntry>, destination: Option<PathBuf>, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = self.bridge.clone();
        let count = entries.len();
        self.set_status(tf!("正在下载 {count} 项…", "Downloading {count} items…"), false, cx);
        cx.spawn(async move |this, cx| {
            let rt = bridge.rt.clone();
            let res = rt.spawn(crate::conflicts::batch(false, async move {
                let mut last = None;
                let save_as = count == 1 && !entries[0].is_dir_or_link_to_dir() && destination.is_some();
                let base = destination.unwrap_or_else(BackendBridge::download_folder);
                let jobs: Vec<_> = entries.iter().map(|entry| {
                    let dest = if save_as { base.clone() } else { base.join(&entry.name) };
                    bridge.download_to(entry, dest)
                }).collect();
                for job in jobs {
                    last = Some(job.await?);
                }
                Ok::<_, core_model::CoreError>(last)
            })).await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(Some(dest))) if count == 1 => app.set_status(tf!("下载处理完毕: {}", "Download processed: {}", dest.display()), false, cx),
                Ok(Ok(_)) => app.set_status(tf!("已处理 {count} 项", "Processed {count} items"), false, cx),
                Ok(Err(e)) => app.set_status(tf!("下载停止: {e}", "Download stopped: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        }).detach();
    }

    fn pick_and_upload_local_file(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let target = self.browser.current_dir.clone();
        let bridge = self.bridge.clone();
        let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true, directories: true, multiple: true, prompt: Some(tr("上传").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = selection.await {
                let _ = this.update(cx, |app, cx| {
                    if Arc::ptr_eq(&app.bridge, &bridge) { app.upload_to(paths, target, cx); }
                });
            }
        }).detach();
    }

    fn pick_and_import_duck(&mut self, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let pick = bridge
                .rt
                .spawn_blocking(|| {
                    let out = std::process::Command::new("/usr/bin/osascript")
                        .arg("-e")
                        .arg(tr("POSIX path of (choose file with prompt \"选择 Cyberduck .duck 书签文件\")"))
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
                    cx.emit(BookmarksChanged);
                    app.set_status(tf!("已导入 .duck 书签: {}", "Imported .duck bookmark: {}", p.nickname), false, cx);
                }
                Err(e) => app.set_status(tf!("导入 .duck 失败: {e}", "Could not import .duck bookmark: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn confirm_delete(&mut self, entries: Vec<FileEntry>, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        cx.notify();
        if entries.is_empty() || entries.iter().any(|e| e.path.is_root()) {
            return;
        }
        let host = self.connected_label.as_deref().unwrap_or_default();
        let count = entries.len();
        let paths = entries.iter().take(8).map(|e| e.path.as_str()).collect::<Vec<_>>().join("\n");
        let more = if count > 8 { "\n…" } else { "" };
        let detail = tf!("{host}\n{paths}{more}\n将递归删除文件夹内的所有内容。此操作无法撤销。",
                         "{host}\n{paths}{more}\nAll folder contents will be deleted recursively. This cannot be undone.");
        let answer = window.prompt(gpui::PromptLevel::Warning,
            &tf!("确认删除 {count} 个远端项目？", "Delete {count} remote items?"), Some(&detail),
            &[gpui::PromptButton::cancel(tr("取消")), gpui::PromptButton::new(tr("删除"))], cx);
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) { return; }
            let rt = bridge.rt.clone();
            let mut done = 0;
            for entry in entries {
                let connection = bridge.clone();
                let result = rt.spawn(async move { connection.delete_entry(&entry).await }).await;
                let error = match result {
                    Ok(Ok(())) => { done += 1; continue; }
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                };
                let _ = this.update(cx, |app, cx| {
                    if Arc::ptr_eq(&bridge, &app.bridge) {
                        app.set_status(tf!("已删除 {done}/{count}，操作停止：{error}", "Deleted {done}/{count}, stopped: {error}"), true, cx);
                    }
                });
                return;
            }
            let _ = this.update(cx, |app, cx| {
                if Arc::ptr_eq(&bridge, &app.bridge) { app.refresh_current(cx); }
            });
        }).detach();
    }

    fn share_link(&mut self, path: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(session) = self.bridge.current_session() else { return };
        let answer = window.prompt(gpui::PromptLevel::Warning,
            &tf!("复制限时下载链接", "Copy temporary download link"),
            Some(&tf!("任何持有链接的人都可下载 {path}。临时凭证可能提前到期。",
                "Anyone with the link can download {path}. Temporary credentials may expire sooner.")),
            &[tr("取消"), &tf!("15 分钟","15 minutes"), &tf!("1 小时","1 hour"), &tf!("24 小时","24 hours")], cx);
        cx.spawn(async move |this, cx| {
            let seconds = match answer.await {
                Ok(1) => 900, Ok(2) => 3600, Ok(3) => 86400, _ => return,
            };
            let _ = this.update(cx, |s, cx| match session.download_link(&path, seconds) {
                Ok(link) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(link));
                    s.set_status(tf!("已复制限时下载链接","Temporary download link copied"), false, cx);
                }
                Err(e) => s.set_status(e.to_string(), true, cx),
            });
        }).detach();
    }

    fn preview_file(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(tf!("正在预览 {}...", "Previewing {}…", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let title = tf!("快速预览: {} (前 64 KiB)", "Quick Look: {} (first 64 KiB)", entry.name);
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.preview_head(&path, 64 * 1024).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(content)) => {
                    app.modal = Some(ModalState::Preview { title, content });
                    app.set_status(tr("预览已加载"), false, cx);
                }
                Ok(Err(e)) => app.set_status(tf!("预览失败: {e}", "Preview failed: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn compute_checksum(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(tf!("正在计算 {} SHA-256...", "Calculating SHA-256 for {}…", entry.name), false, cx);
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
                        title: tf!("SHA-256 校验和: {name}", "SHA-256 checksum: {name}"),
                        content: hash,
                    });
                    app.set_status(tr("SHA-256 计算完成"), false, cx);
                }
                Ok(Err(e)) => app.set_status(tf!("计算失败: {e}", "Calculation failed: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn compress_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(tf!("正在远端打包 {}.tar.gz...", "Archiving {}.tar.gz on server…", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.compress_tar_gz(&path).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(arc)) => {
                    app.set_status(tf!("已生成归档 {arc}", "Created archive {arc}"), false, cx);
                    app.refresh_current(cx);
                }
                Ok(Err(e)) => app.set_status(tf!("压缩失败: {e}", "Archive failed: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn uncompress_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        let dest = self.browser.current_dir.clone();
        self.set_status(tf!("正在远端解压 {}...", "Extracting {} on server…", entry.name), false, cx);
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.uncompress(&path, &dest).await })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(())) => {
                    app.set_status(tr("解压完成"), false, cx);
                    app.refresh_current(cx);
                }
                Ok(Err(e)) => app.set_status(tf!("解压失败: {e}", "Extraction failed: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn show_quota(&mut self, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        let dir = self.browser.current_dir.clone();
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt.spawn(async move { bridge.quota(&dir).await }).await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Ok(Some(q))) => {
                    app.modal = Some(ModalState::Preview {
                        title: tr("远端文件系统配额").into(),
                        content: tf!("总容量: {}\n已使用: {}\n可用空间: {}", "Capacity: {}\nUsed: {}\nAvailable: {}",
                            theme::format_bytes(q.total_bytes),
                            theme::format_bytes(q.used_bytes),
                            theme::format_bytes(q.available_bytes),
                        ),
                    });
                    cx.notify();
                }
                Ok(Ok(None)) => app.set_status(tr("服务端未返回磁盘配额信息"), false, cx),
                Ok(Err(e)) => app.set_status(tf!("查询配额失败: {e}", "Could not read quota: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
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
                Ok(Ok(n)) => app.set_status(tf!("已强制回传 {n} 个修改文件", "Uploaded {n} changed files"), false, cx),
                Ok(Err(e)) => app.set_status(tf!("回传失败: {e}", "Upload failed: {e}"), true, cx),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn unmount_folder(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let bridge = Arc::clone(&self.bridge);
        self.set_status(tr("正在回传并卸载按需挂载目录..."), false, cx);
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let res = rt
                .spawn(async move { bridge.unmount_folder(id).await })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.mounts = app.bridge.mounted_folders_snapshot();
                match res {
                    Ok(Ok(())) => app.set_status(tr("已卸载按需挂载目录"), false, cx),
                    Ok(Err(e)) => app.set_status(tf!("卸载失败: {e}", "Unmount failed: {e}"), true, cx),
                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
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
            .id("file-toolbar")
            .overflow_x_scroll()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .h(px(48.))
            .px(px(12.))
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
                            .flex_1()
                            .min_w(px(280.))
                            .child(self.quick_connect_input.clone()),
                    )
                    .child(small_btn(
                        "bookmarks",
                        tr("书签"),
                        cx.listener(|s, _, w, cx| {
                            w.focus(&s.focus_handle, cx);
                            s.toggle_bookmarks(cx);
                        }),
                    ))
                    .when(!connected, |el| el.child(small_btn(
                        "open-volume", tf!("挂载卷…","Mounted Folder…"),
                        cx.listener(|s, _, _, cx| s.pick_volume(cx)),
                    )))
                    .child(action_btn(
                        "btn-connect",
                        if self.connecting {
                            tr("连接中...")
                        } else if connected {
                            tr("重新连接")
                        } else {
                            tr("连接")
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
                            tr("断开"),
                            cx.listener(|this, _, _, cx| {
                                if this.connecting {
                                    return;
                                }
                                this.navigation += 1;
                                this.bridge = this.bridge.new_connection("", None);
                                this.connected_label = None;
                                this.quick_connect_input
                                    .update(cx, |input, cx| input.connected(None, cx));
                                this.browser.set_directory(RemotePath::root(), Vec::new());
                                this.set_status(tr("已断开连接"), false, cx);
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
                            tr("↑ 上级"),
                            cx.listener(|this, _, _, cx| this.go_up_dir(cx)),
                        ))
                        .child(small_btn(
                            "btn-refresh",
                            tr("↻ 刷新"),
                            cx.listener(|this, _, _, cx| this.refresh_current(cx)),
                        ))
                        .child(small_btn(
                            "btn-mkdir",
                            tr("＋ 文件夹"),
                            cx.listener(|this, _, _, cx| {
                                let input = cx.new(|cx| TextInput::new("新文件夹名称", cx));
                                this.modal = Some(ModalState::NewFolder { input });
                                cx.notify();
                            }),
                        ))
                        .child(small_btn(
                            "btn-upload",
                            tr("⇧ 上传"),
                            cx.listener(|this, _, _, cx| this.pick_and_upload_local_file(cx)),
                        ))
                        .when(caps.contains(Capabilities::REMOTE_EXEC), |el| {
                            el.child(small_btn(
                                "btn-term",
                                tr(">_ 终端"),
                                cx.listener(|this, _, _, cx| {
                                    let dir = this.browser.current_dir.clone();
                                    match this.bridge.terminal_args(&dir) {
                                        Ok(args) => {
                                            if let Some(profile) = this.bridge.active_profile() {
                                                cx.emit(OpenSshTerminal(args, profile, dir))
                                            }
                                        }
                                        Err(e) => {
                                            this.set_status(tf!("打开终端失败: {e}", "Could not open terminal: {e}"), true, cx)
                                        }
                                    }
                                }),
                            ))
                        })
                        .when(caps.contains(Capabilities::QUOTA), |el| {
                            el.child(small_btn(
                                "btn-quota",
                                tr("配额"),
                                cx.listener(|this, _, _, cx| this.show_quota(cx)),
                            ))
                        })
                        .when_some(default_ed, |el, ed| {
                            let d = cur_dir.clone();
                            el.child(action_btn(
                                "btn-edit-cur-folder",
                                tf!("✦ 按需编辑文件夹 ({})", "✦ Edit Folder ({})", tr(&ed.name)),
                                theme::accent_green(),
                                cx.listener(move |this, _, _, cx| {
                                    this.open_folder_in_editor(d.clone(), ed.clone(), cx);
                                }),
                            ))
                        })
                    }),
            )
    }

    fn open_bookmark_modal(
        &mut self,
        preset_protocol: ProtocolKind,
        editing: Option<&SftpProfile>,
        prefill_ssh: Option<&SshConfigHost>,
        cx: &mut Context<Self>,
    ) {
        let active = self.bridge.active_profile();
        let (
            editing_id,
            protocol,
            nick_v,
            host_v,
            port_v,
            user_v,
            path_v,
            s3_opts,
            secret_placeholder,
        ) = if let Some(bm) = editing {
            (
                Some(bm.id),
                bm.protocol,
                bm.nickname.clone(),
                bm.host.clone(),
                bm.port.map(|p| p.to_string()).unwrap_or_default(),
                bm.username.clone().unwrap_or_default(),
                bm.default_path.clone().unwrap_or_default(),
                bm.s3_options(),
                "Secret Access Key (留空保留原密钥)",
            )
        } else if let Some(h) = prefill_ssh {
            (
                None,
                ProtocolKind::Sftp,
                h.alias.clone(),
                h.alias.clone(),
                h.port.map(|p| p.to_string()).unwrap_or_default(),
                h.user.clone().unwrap_or_default(),
                String::new(),
                S3Options::default(),
                "Secret Access Key (存入钥匙串)",
            )
        } else {
            let matching = active.as_ref().filter(|p| p.protocol == preset_protocol);
            (
                None,
                preset_protocol,
                matching.map(|p| p.nickname.clone()).unwrap_or_default(),
                matching.map(|p| p.host.clone()).unwrap_or_default(),
                matching
                    .and_then(|p| p.port)
                    .map(|p| p.to_string())
                    .unwrap_or_default(),
                matching
                    .and_then(|p| p.username.clone())
                    .unwrap_or_default(),
                matching
                    .map(|_| self.browser.current_dir.as_str().to_string())
                    .unwrap_or_default(),
                matching.map(|p| p.s3_options()).unwrap_or_default(),
                "Secret Access Key (存入钥匙串)",
            )
        };

        let nickname = cx.new(|cx| TextInput::new("书签名称", cx).with_value(nick_v));
        let host = cx.new(|cx| TextInput::new("主机 / S3 Endpoint", cx).with_value(host_v));
        let port = cx.new(|cx| TextInput::new("端口 (22 / 443 / 9000)", cx).with_value(port_v));
        let user = cx.new(|cx| TextInput::new("用户名 / Access Key ID", cx).with_value(user_v));
        let path = cx.new(|cx| TextInput::new("默认远程目录", cx).with_value(path_v));
        let s3_region = cx
            .new(|cx| TextInput::new("Region (如 us-east-1)", cx).with_value(s3_opts.region.clone()));
        let s3_bucket = cx.new(|cx| {
            TextInput::new("Bucket (可选，留空列全部桶)", cx)
                .with_value(s3_opts.bucket.clone().unwrap_or_default())
        });
        let s3_secret = cx.new(|cx| TextInput::new(secret_placeholder, cx).masked(true));

        self.modal = Some(ModalState::SaveBookmark {
            editing_id,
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
    }

    fn render_protocol_header(
        &self,
        id: &'static str,
        title: &'static str,
        count: usize,
        color: gpui::Rgba,
        add_protocol: Option<ProtocolKind>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .mt(px(4.))
            .mb(px(2.))
            .px(px(6.))
            .h(px(26.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(color))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child(format!("{title} ({count})")),
                    ),
            )
            .when_some(add_protocol, |el, proto| {
                el.child(tiny_btn(
                    id,
                    tr("+ 新建"),
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_bookmark_modal(proto, None, None, cx);
                    }),
                ))
            })
    }

    fn render_bookmark_row(
        &self,
        bm: SftpProfile,
        current_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let base_title = if bm.nickname.is_empty() {
            bm.host.clone()
        } else {
            bm.nickname.clone()
        };
        let (tag, color) = if bm.is_s3() {
            ("S3", theme::accent_cyan())
        } else {
            ("SFTP", theme::badge_dir())
        };
        let active = current_id == Some(bm.id);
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
        let bm_edit = bm.clone();
        let bm_id = bm.id;
        div()
            .id(SharedString::from(format!("bm-{bm_id}")))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .flex_none()
            .relative()
            .when(active, |d| {
                d.bg(theme::bg_selected()).child(selection_bar())
            })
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
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_primary())
                            .flex()
                            .gap(px(6.))
                            .items_center()
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(color)
                                    .child(tag),
                            )
                            .child(div().min_w_0().truncate().child(base_title)),
                    )
                    .child(
                        div()
                            .text_color(theme::text_secondary())
                            .font_family(theme::mono_font())
                            .text_size(px(11.))
                            .truncate()
                            .child(sub),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(tiny_btn(
                        SharedString::from(format!("edit-bm-{bm_id}")),
                        tr("编辑"),
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_bookmark_modal(bm_edit.protocol, Some(&bm_edit), None, cx);
                        }),
                    ))
                    .child(theme::ghost_danger_btn(
                        SharedString::from(format!("del-bm-{bm_id}")),
                        "×",
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let _ = this.bridge.delete_bookmark(bm_id);
                            this.bookmarks = this.bridge.list_bookmarks();
                            cx.emit(BookmarksChanged);
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_ssh_host_row(
        &self,
        i: usize,
        h: SshConfigHost,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let alias = h.alias.clone();
        let host_for_save = h.clone();
        let sub = match (&h.user, &h.hostname) {
            (Some(u), Some(hn)) => format!("{u}@{hn}"),
            (_, Some(hn)) => hn.clone(),
            (Some(u), None) => format!("{u}@{}", h.alias),
            (None, None) => "SSH Alias".into(),
        };
        div()
            .id(("ssh-host", i))
            .px(px(10.))
            .h(px(44.))
            .flex_none()
            .relative()
            .pl(px(23.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::bg_hover()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.connect_profile(SftpProfile::new(&alias), cx);
                }),
            )
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .top(px(18.))
                    .child(theme::dot(active)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::text_primary())
                            .truncate()
                            .child(h.alias),
                    )
                    .child(
                        div()
                            .text_color(theme::text_secondary())
                            .font_family(theme::mono_font())
                            .text_size(px(11.))
                            .truncate()
                            .child(sub),
                    ),
            )
            .child(tiny_btn(
                SharedString::from(format!("save-ssh-{i}")),
                tr("收藏"),
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_bookmark_modal(ProtocolKind::Sftp, None, Some(&host_for_save), cx);
                }),
            ))
    }

    fn render_bookmarks(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (sftp_bookmarks, s3_bookmarks) = partition_bookmarks(&self.bookmarks);
        let ssh_hosts = self.ssh_hosts.clone();
        let mounts = self.mounts.clone();
        let watches = self.editor_watches.clone();
        let default_ed = self.default_folder_editor();
        let popup_height = (window.viewport_size().height - px(140.)).clamp(px(340.), px(580.));

        let current = self.bridge.active_profile();
        let current_id = current.as_ref().map(|p| p.id);
        let current_host = current.as_ref().map(|p| p.host.clone());
        let category = self.bookmark_category;
        let total_count = sftp_bookmarks.len() + s3_bookmarks.len() + ssh_hosts.len();
        let add_default_proto = match category {
            BookmarkCategory::S3 => ProtocolKind::S3,
            BookmarkCategory::Sftp | BookmarkCategory::SshConfig => ProtocolKind::Sftp,
            BookmarkCategory::All => current
                .as_ref()
                .map(|p| p.protocol)
                .unwrap_or(ProtocolKind::Sftp),
        };

        let mut list = div()
            .id("sidebar-hosts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.));

        match category {
            BookmarkCategory::All => {
                if total_count == 0 {
                    list = list.child(
                        div()
                            .p(px(18.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme::text_secondary())
                                    .child(tr("还没有书签。按协议添加连接，或导入 .duck 文件。")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(small_btn(
                                        "empty-add-sftp",
                                        tr("+ 新建 SFTP 书签"),
                                        cx.listener(|this, _, _, cx| {
                                            this.open_bookmark_modal(
                                                ProtocolKind::Sftp,
                                                None,
                                                None,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(small_btn(
                                        "empty-add-s3",
                                        tr("+ 新建 S3 书签"),
                                        cx.listener(|this, _, _, cx| {
                                            this.open_bookmark_modal(
                                                ProtocolKind::S3,
                                                None,
                                                None,
                                                cx,
                                            );
                                        }),
                                    )),
                            ),
                    );
                } else {
                    if !sftp_bookmarks.is_empty() {
                        list = list
                            .child(self.render_protocol_header(
                                "add-sftp-bm",
                                tr("SFTP 书签"),
                                sftp_bookmarks.len(),
                                theme::badge_dir(),
                                Some(ProtocolKind::Sftp),
                                cx,
                            ))
                            .children(
                                sftp_bookmarks
                                    .into_iter()
                                    .map(|bm| self.render_bookmark_row(bm, current_id, cx)),
                            );
                    }
                    if !s3_bookmarks.is_empty() {
                        list = list
                            .child(self.render_protocol_header(
                                "add-s3-bm",
                                tr("S3 对象存储"),
                                s3_bookmarks.len(),
                                theme::accent_cyan(),
                                Some(ProtocolKind::S3),
                                cx,
                            ))
                            .children(
                                s3_bookmarks
                                    .into_iter()
                                    .map(|bm| self.render_bookmark_row(bm, current_id, cx)),
                            );
                    }
                    if !ssh_hosts.is_empty() {
                        list = list
                            .child(self.render_protocol_header(
                                "ssh-config-hdr",
                                "~/.ssh/config",
                                ssh_hosts.len(),
                                theme::accent_green(),
                                None,
                                cx,
                            ))
                            .children(ssh_hosts.into_iter().enumerate().map(|(i, h)| {
                                let active = current_host.as_deref() == Some(h.alias.as_str());
                                self.render_ssh_host_row(i, h, active, cx)
                            }));
                    }
                }
            }
            BookmarkCategory::Sftp => {
                list = list.child(self.render_protocol_header(
                    "add-sftp-bm",
                    tr("SFTP 书签"),
                    sftp_bookmarks.len(),
                    theme::badge_dir(),
                    Some(ProtocolKind::Sftp),
                    cx,
                ));
                if sftp_bookmarks.is_empty() {
                    list = list.child(
                        div()
                            .p(px(14.))
                            .text_size(px(12.5))
                            .text_color(theme::text_secondary())
                            .child(tr("暂无 SFTP 书签。点击右上角「+ 新建」添加，或从 SSH Config 收藏。")),
                    );
                } else {
                    list = list.children(
                        sftp_bookmarks
                            .into_iter()
                            .map(|bm| self.render_bookmark_row(bm, current_id, cx)),
                    );
                }
            }
            BookmarkCategory::S3 => {
                list = list.child(self.render_protocol_header(
                    "add-s3-bm",
                    tr("S3 对象存储"),
                    s3_bookmarks.len(),
                    theme::accent_cyan(),
                    Some(ProtocolKind::S3),
                    cx,
                ));
                if s3_bookmarks.is_empty() {
                    list = list.child(
                        div()
                            .p(px(14.))
                            .text_size(px(12.5))
                            .text_color(theme::text_secondary())
                            .child(tr("暂无 S3 书签。点击右上角「+ 新建」配置 AWS S3 或兼容对象存储。")),
                    );
                } else {
                    list = list.children(
                        s3_bookmarks
                            .into_iter()
                            .map(|bm| self.render_bookmark_row(bm, current_id, cx)),
                    );
                }
            }
            BookmarkCategory::SshConfig => {
                list = list.child(self.render_protocol_header(
                    "ssh-config-hdr",
                    "~/.ssh/config",
                    ssh_hosts.len(),
                    theme::accent_green(),
                    None,
                    cx,
                ));
                if ssh_hosts.is_empty() {
                    list = list.child(
                        div()
                            .p(px(14.))
                            .text_size(px(12.5))
                            .text_color(theme::text_secondary())
                            .child(tr("未在 ~/.ssh/config 中发现可用主机别名。")),
                    );
                } else {
                    list = list.children(ssh_hosts.into_iter().enumerate().map(|(i, h)| {
                        let active = current_host.as_deref() == Some(h.alias.as_str());
                        self.render_ssh_host_row(i, h, active, cx)
                    }));
                }
            }
        }

        let card = div()
            .id("bookmarks-popup")
            .w(px(520.))
            .h(popup_height)
            .rounded(px(12.))
            .bg(theme::bg_sidebar())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                // Bookmarks header
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .h(px(40.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(tr("书签与连接")),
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
                                tr("+保存"),
                                cx.listener(move |this, _, _, cx| {
                                    this.open_bookmark_modal(add_default_proto, None, None, cx);
                                }),
                            ))
                            .child(tiny_btn(
                                "close-bookmarks",
                                "×",
                                cx.listener(|s, _, _, cx| s.toggle_bookmarks(cx)),
                            )),
                    ),
            )
            .child(
                // Protocol category tabs
                div()
                    .h(px(34.))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(tab_btn(
                        "bm-cat-all",
                        tf!("全部 ({total_count})", "All ({total_count})"),
                        category == BookmarkCategory::All,
                        cx.listener(|this, _, _, cx| {
                            this.bookmark_category = BookmarkCategory::All;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-sftp",
                        format!("SFTP ({})", self.bookmarks.iter().filter(|b| !b.is_s3()).count()),
                        category == BookmarkCategory::Sftp,
                        cx.listener(|this, _, _, cx| {
                            this.bookmark_category = BookmarkCategory::Sftp;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-s3",
                        format!("S3 ({})", self.bookmarks.iter().filter(|b| b.is_s3()).count()),
                        category == BookmarkCategory::S3,
                        cx.listener(|this, _, _, cx| {
                            this.bookmark_category = BookmarkCategory::S3;
                            cx.notify();
                        }),
                    ))
                    .child(tab_btn(
                        "bm-cat-ssh",
                        format!("SSH Config ({})", self.ssh_hosts.len()),
                        category == BookmarkCategory::SshConfig,
                        cx.listener(|this, _, _, cx| {
                            this.bookmark_category = BookmarkCategory::SshConfig;
                            cx.notify();
                        }),
                    )),
            )
            .child(list)
            // Active Lazy Folder Mounts section
            .child(
                div()
                    .id("mounts")
                    .max_h(gpui::relative(0.45))
                    .overflow_y_scroll()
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
                            .child(tf!("按需编辑挂载 ({})", "Mounted Folders ({})", mounts.len())),
                    )
                    .when(mounts.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme::text_muted())
                                .child(tr("右键文件夹选择「在本地编辑器打开」")),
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
                                            .child(tf!("NFS:{} · 按需 {} 文件 ({}) · 待回传 {}", "NFS:{} · {} files ({}) · {} pending",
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
                                                    tr("打开"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) = this
                                                            .bridge
                                                            .open_mount_in_editor(mid, &ed)
                                                        {
                                                            this.set_status(
                                                                tf!("打开失败: {e}", "Could not open: {e}"),
                                                                true,
                                                                cx,
                                                            );
                                                        }
                                                    }),
                                                ))
                                            })
                                            .child(tiny_btn(
                                                SharedString::from(format!("flush-mount-{mid}")),
                                                tr("回传"),
                                                cx.listener(move |this, _, _, cx| {
                                                    this.flush_mount(mid, cx);
                                                }),
                                            ))
                                            .child(tiny_btn(
                                                SharedString::from(format!("unmount-{mid}")),
                                                tr("卸载"),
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
                                .child(tf!("单文件监听 ({})", "Watched Files ({})", watches.len())),
                        )
                        .children(watches.into_iter().map(|w| {
                            let wid = w.id;
                            let name = w.remote_path.file_name().unwrap_or("file").to_string();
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
                                    tr("停止"),
                                    cx.listener(move |this, _, _, cx| {
                                        this.bridge.stop_editor_watch(wid);
                                        this.editor_watches = this.bridge.editor_watches_snapshot();
                                        cx.notify();
                                    }),
                                ))
                        }))
                    }),
            );

        div()
            .id("bookmarks-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(theme::modal_backdrop())
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.toggle_bookmarks(cx)),
            )
            .child(card)
    }

    fn render_file_browser(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let breadcrumbs = self.browser.breadcrumbs();
        let depth = breadcrumbs.len();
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
                    .h(px(40.))
                    .flex_none()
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
                                    .when(i + 1 == depth, |d| {
                                        d.font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .child(if i < 2 { seg } else { format!("/ {seg}") })
                            })),
                    )
                    .child(
                        div()
                            .w(px(220.))
                            .flex_none()
                            .relative()
                            .child(self.filter_input.clone())
                            .when(!self.browser.filter.is_empty(), |d| {
                                d.child(div().absolute().top(px(3.)).right(px(4.)).child(tiny_btn(
                                    "clear-filter",
                                    "×",
                                    cx.listener(|s, _, _, cx| {
                                        s.filter_input.update(cx, |f, cx| f.clear(cx));
                                        s.browser.set_filter(String::new());
                                        cx.notify()
                                    }),
                                )))
                            }),
                    ),
            )
            // Column headers
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_secondary())
                    .child(self.sort_header(tr("名称"), SortColumn::Name, true, cx))
                    .child(
                        div()
                            .flex_none()
                            .w(px(110.))
                            .pr(px(16.))
                            .text_right()
                            .child(self.sort_header(tr("大小"), SortColumn::Size, false, cx)),
                    )
                    .child(div().flex_none().w(px(110.)).child(self.sort_header(
                        tr("权限"),
                        SortColumn::Permissions,
                        false,
                        cx,
                    )))
                    .child(
                        div()
                            .flex_none()
                            .w(px(160.))
                            .text_right()
                            .child(self.sort_header(tr("修改时间"), SortColumn::Modified, false, cx)),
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
                                        .child(tr("连接到服务器")),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(theme::text_secondary())
                                        .child(
                                            tr("在上方输入 SFTP 或 S3 地址，也可以从书签选择主机。"),
                                        ),
                                )
                                .child(
                                    div().mt(px(4.)).child(small_btn(
                                        "empty-open-bookmarks",
                                        tr("打开书签"),
                                        cx.listener(|this, _, window, cx| {
                                            window.focus(&this.focus_handle, cx);
                                            this.toggle_bookmarks(cx);
                                        }),
                                    )),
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
                                            let entry =
                                                this.browser.visible_entry(row_idx)?.clone();
                                            let is_selected = this.browser.is_selected(row_idx);
                                            Some(this.render_file_row(
                                                row_idx,
                                                entry,
                                                is_selected,
                                                cx,
                                            ))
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
            .when(!arrow.is_empty(), |d| d.text_color(theme::accent_cyan()))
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
            ("LINK", theme::badge_link())
        } else if is_dir {
            ("DIR", theme::badge_dir())
        } else {
            ("FILE", theme::text_secondary())
        };

        let display_name = match &entry.metadata.symlink_target {
            Some(t) => format!("{} -> {t}", entry.name),
            None => entry.name.clone(),
        };
        let size_str = if is_dir {
            "—".to_string()
        } else {
            entry
                .metadata
                .size
                .map(theme::format_bytes)
                .unwrap_or_else(|| "—".into())
        };
        let perm_str = entry
            .metadata
            .permissions
            .map(|p| p.symbolic_string())
            .unwrap_or_else(|| "—".into());
        let mtime_str = entry
            .metadata
            .mtime
            .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "—".into());

        let entry_left = entry.clone();
        let entry_right = entry.clone();
        let default_file_ed = self.default_file_editor();

        div()
            .id(("file-row", row_idx))
            .w_full()
            .h(px(34.))
            .relative()
            .px(px(12.))
            .flex()
            .items_center()
            .cursor_pointer()
            .when(is_selected, |el| {
                el.bg(theme::bg_selected()).child(selection_bar())
            })
            .when(!is_selected, |el| el.hover(|s| s.bg(theme::bg_hover())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.context_menu = None;
                    let keep_group = this.browser.is_selected(row_idx)
                        && this.browser.selected.len() > 1 && !ev.modifiers.platform && !ev.modifiers.shift;
                    if !keep_group {
                        this.browser.select(row_idx, ev.modifiers.platform, ev.modifiers.shift);
                    }
                    this.drag_origin = (ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift)
                        .then_some((ev.position, row_idx));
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
                    if !this.browser.is_selected(row_idx) {
                        this.browser.select(row_idx, false, false);
                    }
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
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .flex_none()
                            .border_1()
                            .bg(gpui::Rgba {
                                a: if badge == "FILE" { 0.12 } else { 0.14 },
                                ..badge_color
                            })
                            .border_color(gpui::Rgba {
                                a: if badge == "FILE" { 0.25 } else { 0.35 },
                                ..badge_color
                            })
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(badge_color)
                            .child(badge),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .min_w_0()
                            .text_color(theme::text_primary())
                            .truncate()
                            .when(!self.browser.filter.trim().is_empty(), |d| {
                                d.text_color(theme::accent_cyan())
                            })
                            .child(display_name),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(110.))
                    .pr(px(16.))
                    .text_right()
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_secondary())
                    .child(size_str),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(110.))
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_secondary())
                    .when(entry.metadata.permissions.is_none(), |d| {
                        d.text_color(theme::text_muted())
                    })
                    .child(perm_str),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(160.))
                    .text_right()
                    .text_size(px(12.))
                    .font_family(theme::mono_font())
                    .text_color(theme::text_muted())
                    .child(mtime_str),
            )
            .into_any_element()
    }

    fn render_context_menu(
        &self,
        menu: &ContextMenuState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vp = window.viewport_size();
        let left = menu.position.x.min((vp.width - px(260.)).max(px(8.)));
        let top = (menu.position.y - px(38.)).min((vp.height - px(403.)).max(px(8.)));
        let editors = self.bridge.editors.clone();
        let caps = self.bridge.current_capabilities();

        let mut panel = div()
            .absolute()
            .left(left)
            .top(top)
            .id("file-actions")
            .max_h(vp.height - top - px(54.))
            .overflow_y_scroll()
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

        if let ContextTarget::Entry(entry) = &menu.target {
            let save_as = self.browser.selected.len() == 1 && !entry.is_dir_or_link_to_dir();
            panel = panel.child(menu_item("save-as", if save_as { tf!("另存为…", "Save As…") }
                else { tf!("下载到…","Download to…") }, None, cx.listener(|s, _, _, cx| {
                    s.choose_download(s.browser.selected_entries(), cx);
                })));
        }
        panel = panel.child(menu_item("limits", tf!("传输设置…","Transfer Settings…"), None,
            cx.listener(|s, _, _, cx| limits::Limits::open(s, cx))));
        panel = panel.child(menu_item("download-default", tf!("设置默认下载目录…","Set Download Folder…"),
            None, cx.listener(|s, _, _, cx| s.choose_download(Vec::new(), cx)))).child(menu_divider());

        if let ContextTarget::Entry(entry) = &menu.target {
            if entry.is_file() && self.browser.selected.len() == 1 {
                if self.bridge.active_profile().is_some_and(|p| p.is_s3()) {
                    let path = entry.path.clone();
                    panel = panel.child(menu_item("object-s3", tf!("对象属性与版本…","Object Properties and Versions…"), None,
                        cx.listener(move |s, _, _, cx| object::Object::open(s, path.clone(), cx))));
                    let path = entry.path.clone();
                    panel = panel.child(menu_item("share-s3", tf!("复制限时下载链接…","Copy Temporary Download Link…"), None,
                        cx.listener(move |s, _, w, cx| s.share_link(path.clone(), w, cx))));
                }
                panel = panel.child(menu_item("quick-look", tf!("快速查看    空格","Quick Look    Space"), None,
                    cx.listener(|s, _, _, cx| s.quick_look(cx))));
            }
            panel = panel.child(menu_item("copy-across", tf!("复制到其他标签    ⌘C","Copy to Other Tab    ⌘C"), None,
                cx.listener(|s, _, _, cx| s.copy_selection(cx))));
        }
        if cx.try_global::<relay::Clipboard>().is_some() {
            panel = panel.child(menu_item("paste-across", tf!("粘贴到当前目录    ⌘V","Paste in Current Folder    ⌘V"), None,
                cx.listener(|s, _, w, cx| s.paste_selection(w, cx))));
        }
        let sync_dir = match &menu.target {
            ContextTarget::CurrentDir => Some(self.browser.current_dir.clone()),
            ContextTarget::Entry(e) if self.browser.selected.len() == 1 && e.kind == FileKind::Directory => Some(e.path.clone()),
            _ => None,
        };
        if let Some(dir) = sync_dir {
            panel = panel.child(menu_item("sync-folder", tf!("同步目录…","Synchronize Folder…"), None,
                cx.listener(move |s, _, w, cx| s.sync_folder(dir.clone(), w, cx))));
        }
        match &menu.target {
            ContextTarget::Entry(_) if self.browser.selected.len() > 1 => {
                let count = self.browser.selected.len();
                panel = panel.child(menu_section_title(tf!("已选 {count} 项", "{count} selected")))
                    .child(menu_item("batch-download", tf!("下载","Download"), None, cx.listener(|s, _, _, cx| {
                        s.download_entries(s.browser.selected_entries(), None, cx);
                    })))
                    .child(menu_item("batch-move", tf!("移动到…", "Move to…"), None, cx.listener(|s, _, _, cx| {
                        s.context_menu = None;
                        let input = cx.new(|cx| TextInput::new("/path", cx));
                        s.modal = Some(ModalState::MoveSelection { entries: s.browser.selected_entries(), input });
                        cx.notify();
                    })))
                    .when(caps.contains(Capabilities::POSIX_PERMS), |d| d.child(menu_item(
                        "batch-chmod", tr("修改权限 (chmod)"), None, cx.listener(|s, _, _, cx| {
                            s.context_menu = None;
                            s.modal = Some(ModalState::Chmod {
                                paths: s.browser.selected_entries().into_iter().map(|e| e.path).collect(),
                                input: cx.new(|cx| TextInput::new("755", cx)), recursive: false,
                                dirs_only: false, files_only: false,
                            });
                            cx.notify();
                        }))))
                    .child(menu_item("batch-delete", tr("删除"), Some(theme::accent_red()), cx.listener(|s, _, w, cx| {
                        s.confirm_delete(s.browser.selected_entries(), w, cx);
                    })));
            }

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

                panel = panel.child(menu_section_title(tr("在本地编辑器打开文件夹 (按需下载)")));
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
                        tf!("用 {} 打开文件夹", "Open Folder in {}", tr(&ed.name)),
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
                        tr("进入文件夹"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.navigate_to(dir_path.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-dl-dir",
                        tf!("下载整个文件夹","Download Folder"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.download_entry(entry_dl.clone(), cx);
                        }),
                    ))
                    .when(caps.contains(Capabilities::ARCHIVE), |el| {
                        el.child(menu_item(
                            "ctx-zip-dir",
                            tr("远端压缩为 .tar.gz"),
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
                            tr("修改权限 (chmod)"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input =
                                    cx.new(|cx| TextInput::new("755", cx).with_value("755"));
                                this.modal = Some(ModalState::Chmod {
                                    paths: vec![path_chmod.clone()],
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
                        tr("重命名 / 移动"),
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
                    .when(caps.contains(Capabilities::SERVER_COPY), |d| d.child(menu_item(
                        "ctx-srvcp-dir",
                        tr("服务端复制"),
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
                    )))
                    .child(menu_item(
                        "ctx-copy-path-dir",
                        tr("复制远程路径"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            let _ = &path_copy;
                            cx.write_to_clipboard(ClipboardItem::new_string(path_clip.clone()));
                            this.context_menu = None;
                            this.set_status(tr("已复制路径到剪贴板"), false, cx);
                        }),
                    ))
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-del-dir",
                        tr("删除文件夹"),
                        Some(theme::accent_red()),
                        cx.listener(move |this, _, window, cx| {
                            this.confirm_delete(vec![entry_del.clone()], window, cx);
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

                panel = panel.child(menu_section_title(tr("在本地编辑器编辑 (保存自动回传)")));
                for (i, ed) in editors.iter().take(5).enumerate() {
                    let fp = fpath.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-open-file", i),
                        tf!("用 {} 编辑", "Edit in {}", tr(&ed.name)),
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
                        tr("快速预览 (前 64 KiB)"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.preview_file(entry_prev.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-dl-file",
                        tf!("下载","Download"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.download_entry(entry_dl.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-sha",
                        tr("计算 SHA-256 校验和"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.compute_checksum(entry_sha.clone(), cx);
                        }),
                    ))
                    .when(caps.contains(Capabilities::ARCHIVE), |el| {
                        el.child(menu_item(
                            "ctx-zip-file",
                            tr("远端压缩为 .tar.gz"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.compress_entry(entry_zip.clone(), cx);
                            }),
                        ))
                        .when(is_archive, |el| {
                            el.child(menu_item(
                                "ctx-unzip",
                                tr("远端解压到当前目录"),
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
                            tr("修改权限 (chmod)"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input =
                                    cx.new(|cx| TextInput::new("644", cx).with_value("644"));
                                this.modal = Some(ModalState::Chmod {
                                    paths: vec![path_chmod.clone()],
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
                        tr("重命名 / 移动"),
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
                    .when(caps.contains(Capabilities::SERVER_COPY), |d| d.child(menu_item(
                        "ctx-srvcp-file",
                        tr("服务端复制"),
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
                    )))
                    .child(menu_item(
                        "ctx-copy-path-file",
                        tr("复制远程路径"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path_clip.clone()));
                            this.context_menu = None;
                            this.set_status(tr("已复制路径到剪贴板"), false, cx);
                        }),
                    ))
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-del-file",
                        tr("删除文件"),
                        Some(theme::accent_red()),
                        cx.listener(move |this, _, window, cx| {
                            this.confirm_delete(vec![entry_del.clone()], window, cx);
                        }),
                    ));
            }
            ContextTarget::CurrentDir => {
                let cur_dir = self.browser.current_dir.clone();
                panel = panel.child(menu_section_title(tr("当前文件夹操作")));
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
                        tf!("在 {} 中打开当前文件夹 (按需下载)", "Open Folder in {} (On Demand)", tr(&ed.name)),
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
                        tr("新建文件夹"),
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
                        tr("新建空文件"),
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
                        tr("上传本地文件..."),
                        None,
                        cx.listener(|this, _, _, cx| this.pick_and_upload_local_file(cx)),
                    ))
                    .child(menu_item(
                        "ctx-refresh-here",
                        tr("刷新目录"),
                        None,
                        cx.listener(|this, _, _, cx| this.refresh_current(cx)),
                    ));
            }
        }

        div()
            .id("context-overlay")
            .occlude()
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
            ModalState::Limits(l) => l.render(cx),
            ModalState::Search(entries) => Self::search_results(entries.len(), cx),
            ModalState::Object(o) => o.render(cx),
            ModalState::Sync(r) => r.render(cx),
            ModalState::HostKey { prompt, .. } => {
                let is_changed = matches!(prompt.status, HostKeyStatus::Changed { .. });
                let title = if is_changed {
                    tr("警告：远端主机指纹已变更！")
                } else {
                    tr("未知 SSH 主机指纹确认")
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
                            .child(tf!("主机: {}:{}\n算法: {}\n指纹: {}", "Host: {}:{}\nAlgorithm: {}\nFingerprint: {}",
                                prompt.host,
                                prompt.port,
                                prompt.algorithm,
                                prompt.fingerprint_sha256
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(small_btn(
                                "hk-reject",
                                tr("拒绝"),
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
                                tr("仅本次信任"),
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
                                tr("信任并保存到 known_hosts"),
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
                tf!("输入密码 ({username}@{host})", "Password for {username}@{host}"),
                div().child(input.clone()),
                tr("取消"),
                tr("确认"),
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
                tf!("解锁私钥口令 ({key_path})", "Unlock Private Key ({key_path})"),
                div().child(input.clone()),
                tr("取消"),
                tr("解锁"),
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
                    tr("多因素认证 (Keyboard-Interactive)").to_string()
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
                tr("取消"),
                tr("提交"),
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
                        let ans: Vec<String> = inputs
                            .iter()
                            .map(|i| i.read(cx).value().to_string())
                            .collect();
                        if let Some(tx) = reply {
                            let _ = tx.send(Some(ans));
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::NewFolder { input } => modal_card(
                tr("新建远端文件夹"),
                div().child(input.clone()),
                tr("取消"),
                tr("创建"),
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
                                let res =
                                    rt.spawn(async move { bridge.mkdir(&target).await }).await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => {
                                        app.set_status(tf!("创建失败: {e}", "Could not create: {e}"), true, cx)
                                    }
                                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::NewFile { input } => modal_card(
                tr("新建远端空文件"),
                div().child(input.clone()),
                tr("取消"),
                tr("创建"),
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
                                let res =
                                    rt.spawn(async move { bridge.touch(&target).await }).await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => {
                                        app.set_status(tf!("创建失败: {e}", "Could not create: {e}"), true, cx)
                                    }
                                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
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
                    tr("重命名 / 移动"),
                    div().child(input),
                    tr("取消"),
                    tr("确定"),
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
                                            app.set_status(tf!("重命名失败: {e}", "Rename failed: {e}"), true, cx)
                                        }
                                        Err(e) => {
                                            app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx)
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
                tr("服务端直接复制"),
                div().child(input.clone()),
                tr("取消"),
                tr("复制"),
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
                                        app.set_status(tf!("复制失败: {e}", "Copy failed: {e}"), true, cx)
                                    }
                                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::MoveSelection { entries, input } => modal_card(
                tf!("移动 {} 项到远端目录", "Move {} items to remote folder", entries.len()), input.clone(),
                tr("取消"), tr("确定"),
                cx.listener(|s, _, _, cx| { s.modal = None; cx.notify(); }),
                cx.listener(|s, _, _, cx| {
                    let Some(ModalState::MoveSelection { entries, input }) = s.modal.take() else { return };
                    let target = RemotePath::new(input.read(cx).value().trim());
                    if !target.is_absolute() {
                        s.set_status(tf!("请输入绝对目录路径", "Enter an absolute folder path"), true, cx);
                        return;
                    }
                    let bridge = s.bridge.clone();
                    cx.spawn(async move |this, cx| {
                        let rt = bridge.rt.clone();
                        let result = rt.spawn(async move { bridge.move_entries(&entries, &target).await }).await;
                        let _ = this.update(cx, |app, cx| match result {
                            Ok(Ok(())) => app.refresh_current(cx),
                            Ok(Err(e)) => app.set_status(e.to_string(), true, cx),
                            Err(e) => app.set_status(e.to_string(), true, cx),
                        });
                    }).detach();
                    cx.notify();
                }),
            ),
            ModalState::Chmod {
                paths,
                input,
                recursive,
                dirs_only,
                files_only,
            } => {
                let rec = *recursive;
                let do_only = *dirs_only;
                let fo_only = *files_only;
                modal_card(
                    tf!("修改权限（{} 项）", "Permissions ({} items)", paths.len()),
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
                                    tr("递归子目录"),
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
                                    tr("仅目录"),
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
                                    tr("仅文件"),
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
                    tr("取消"),
                    tr("应用"),
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::Chmod {
                            paths,
                            input,
                            recursive,
                            dirs_only,
                            files_only,
                        }) = this.modal.take()
                        {
                            let raw_mode = input.read(cx).value().trim().to_string();
                            match u32::from_str_radix(&raw_mode, 8) {
                                Ok(mode @ 0..=0o7777) => {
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
                                            .spawn(async move {
                                                for path in paths {
                                                    bridge.chmod(&path, opts).await?;
                                                }
                                                Ok::<_, core_model::CoreError>(())
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| match res {
                                            Ok(Ok(())) => app.refresh_current(cx),
                                            Ok(Err(e)) => {
                                                app.set_status(tf!("chmod 失败: {e}", "chmod failed: {e}"), true, cx)
                                            }
                                            Err(e) => {
                                                app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx)
                                            }
                                        });
                                    })
                                    .detach();
                                }
                                _ => this.set_status(tr("无效八进制权限（如 755）"), true, cx),
                            }
                        }
                        cx.notify();
                    }),
                )
            }
            ModalState::SaveBookmark {
                editing_id,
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
                let is_editing = editing_id.is_some();
                let tls_on = *s3_use_tls;
                let insecure = *s3_allow_invalid_certs;
                let sig = *s3_sig;
                let style = *s3_style;
                let list_api = *s3_list_api;
                modal_card(
                    match (is_editing, is_s3) {
                        (true, true) => tr("编辑 S3 书签"),
                        (true, false) => tr("编辑 SFTP 书签"),
                        (false, true) => tr("保存 S3 书签 (支持新老版本 S3)"),
                        (false, false) => tr("保存 SFTP 书签"),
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
                                    tr("S3 (新/老版本)"),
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
                                            tr("签名:Auto"),
                                            sig == S3SignatureVersion::Auto,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig,
                                                    ..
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
                                                    s3_sig,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_sig = S3SignatureVersion::V4;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-sig-v2",
                                            tr("SigV2(老)"),
                                            sig == S3SignatureVersion::V2,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig,
                                                    ..
                                                }) = &mut this.modal
                                                {
                                                    *s3_sig = S3SignatureVersion::V2;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(toggle_pill(
                                            "bm-s3-sig-anon",
                                            tr("匿名"),
                                            sig == S3SignatureVersion::Anonymous,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(ModalState::SaveBookmark {
                                                    s3_sig,
                                                    ..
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
                                            tr("地址:Auto"),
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
                                            tr("V1(老)"),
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
                                            tr("允许自签证书"),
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
                    tr("取消"),
                    tr("保存"),
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::SaveBookmark {
                            editing_id,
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
                                if let Some(id) = editing_id {
                                    p.id = id;
                                }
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
                                        if let Err(e) = this.bridge.save_s3_secret(&p, &sec_v) {
                                            this.set_status(tf!("保存密钥失败: {e}", "Could not save key: {e}"), true, cx);
                                            return;
                                        }
                                    }
                                }
                                if let Err(e) = this.bridge.save_bookmark(&p) {
                                    this.set_status(tf!("保存书签失败: {e}", "Could not save bookmark: {e}"), true, cx);
                                } else {
                                    this.bookmarks = this.bridge.list_bookmarks();
                                    cx.emit(BookmarksChanged);
                                    let expected_cat = match p.protocol {
                                        ProtocolKind::Sftp => BookmarkCategory::Sftp,
                                        ProtocolKind::S3 => BookmarkCategory::S3,
                                    };
                                    if this.bookmark_category != BookmarkCategory::All
                                        && this.bookmark_category != expected_cat
                                    {
                                        this.bookmark_category = expected_cat;
                                    }
                                    this.set_status(
                                        tf!("已保存书签 {}", "Saved bookmark {}", p.nickname),
                                        false,
                                        cx,
                                    );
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
                .child(div().flex().justify_end().child(action_btn(
                    "prev-close",
                    tr("关闭"),
                    theme::accent_blue(),
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                ))),
        };

        div()
            .id("modal-backdrop")
            .occlude()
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
            .id(("file-browser", cx.entity_id()))
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(theme::bg_base())
            .text_color(theme::text_primary())
            .font_family(".SystemUIFont")
            .on_key_down(cx.listener(|s, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && let Some(task) = s.search.take() {
                    task.abort();
                    s.set_status(tr("已取消"), false, cx);
                    cx.stop_propagation();
                    return;
                }
                if !s.has_overlay() && s.focus_handle.is_focused(window) {
                    if e.keystroke.modifiers.platform && e.keystroke.key == "a" {
                        s.browser.select_all();
                    } else if e.keystroke.modifiers.platform && e.keystroke.key == "c" {
                        s.copy_selection(cx);
                    } else if e.keystroke.modifiers.platform && e.keystroke.key == "v" {
                        s.paste_selection(window, cx);
                    } else if e.keystroke.key == "space" {
                        s.quick_look(cx);
                    } else if e.keystroke.key == "escape" {
                        s.browser.clear_selection();
                        s.context_menu = None;
                    } else { return; }
                    cx.stop_propagation();
                    cx.notify();
                }
                if e.keystroke.key == "escape" && s.bookmarks_open && s.modal.is_none() {
                    s.toggle_bookmarks(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|s, event: &gpui::MouseMoveEvent, window, _| {
                let Some((origin, _)) = s.drag_origin else { return };
                if event.pressed_button != Some(MouseButton::Left) || s.has_overlay() {
                    s.drag_origin = None;
                } else if (event.position.x - origin.x).abs() + (event.position.y - origin.y).abs() >= px(5.) {
                    s.drag_origin = None;
                    #[cfg(target_os = "macos")]
                    crate::finder::start(window, s.bridge.clone(), s.browser.selected_entries());
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|s, _, _, cx| {
                if let Some((_, row)) = s.drag_origin.take() && s.browser.selected.len() > 1 {
                    s.browser.select(row, false, false);
                    cx.notify();
                }
            }))
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .relative()
                    .child(
                        div()
                            .id("file-viewport")
                            .flex_1()
                            .min_w_0()
                            .overflow_x_scroll()
                            .drag_over::<gpui::ExternalPaths>(|s, _, _, _| {
                                s.border_2().border_color(theme::accent_cyan())
                            })
                            .on_drop(cx.listener(|s, paths: &gpui::ExternalPaths, _, cx| {
                                s.upload_local_paths(paths.paths().to_vec(), cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .size_full()
                                    .min_w(px(644.))
                                    .child(self.render_file_browser(cx)),
                            ),
                    ),
            )
            // Status bar
            .child(
                div()
                    .h(px(28.))
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(theme::bg_surface())
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(px(11.))
                    .when(!self.browser.selected.is_empty(), |d| d.child(
                        div().mr(px(12.)).text_color(theme::accent_cyan())
                            .child(tf!("已选 {} 项","{} selected", self.browser.selected.len()))))
                    .child(
                        div()
                            .text_color(if self.status_is_error {
                                theme::accent_red()
                            } else {
                                theme::text_secondary()
                            })
                            .flex_1()
                            .truncate()
                            .child(tr(&self.status_message).to_owned()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(theme::text_secondary())
                            .child(theme::dot(self.connected_label.is_some()))
                            .child(match &self.connected_label {
                                Some(l) => tf!("已连接: {l}", "Connected: {l}"),
                                None => tr("未连接").into(),
                            }),
                    ),
            )
            .when(self.bookmarks_open, |el| {
                el.child(self.render_bookmarks(window, cx))
            })
            .when_some(context_menu, |el, menu| {
                el.child(self.render_context_menu(&menu, window, cx))
            })
            .when_some(self.modal.as_ref(), |el, modal| {
                el.child(self.render_modal(modal, cx))
            })
    }
}

fn selection_bar() -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(2.))
        .bg(theme::accent_cyan())
}
fn action_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    bg: gpui::Rgba,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let text = label.into();
    let disabled = text.as_ref() == tr("连接中...");
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(bg)
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(gpui::rgb(0xffffff))
        .when(bg == theme::accent_green(), |d| {
            d.bg(gpui::rgba(0x10b98129))
                .border_1()
                .border_color(gpui::rgba(0x10b9818c))
                .text_color(gpui::rgb(0x34d399))
                .hover(|s| s.bg(gpui::rgba(0x10b98145)))
                .active(|s| s.bg(gpui::rgba(0x10b98159)))
        })
        .when(bg == theme::accent_blue(), |d| {
            d.hover(|s| s.bg(gpui::rgb(0x2563eb)))
                .active(|s| s.bg(gpui::rgb(0x1d4ed8)))
        })
        .when(disabled, |d| d.opacity(0.42))
        .when(!disabled, |d| d.cursor_pointer())
        .on_mouse_down(MouseButton::Left, on_click)
        .child(text)
}

fn small_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .h(px(32.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_strong())
        .text_size(px(12.))
        .text_color(theme::text_primary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.opacity(0.85))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

pub(crate) fn tiny_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(4.))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_strong())
        .text_size(px(10.5))
        .text_color(theme::text_secondary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|s| s.opacity(0.8))
        .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
            cx.stop_propagation();
            on_click(ev, w, cx);
        })
        .child(label.into())
}

pub(crate) fn tab_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .px(px(8.))
        .py(px(3.))
        .h_full()
        .flex()
        .items_center()
        .when(active, |d| {
            d.border_b_2().border_color(theme::accent_cyan())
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

fn menu_section_title(label: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px(px(10.))
        .py(px(4.))
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .child(label.into())
}

fn menu_divider() -> impl IntoElement {
    div().my(px(4.)).h(px(1.)).w_full().bg(theme::border())
}

fn menu_item(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    accent: Option<gpui::Rgba>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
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
                .child(action_btn(
                    "modal-ok",
                    ok_label,
                    theme::accent_blue(),
                    on_ok,
                )),
        )
}

fn same_endpoint(current: &SftpProfile, target: &SftpProfile) -> bool {
    !current.is_s3() && !target.is_s3()
        && current.host.eq_ignore_ascii_case(&target.host)
        && current.port == target.port
        && current.username == target.username
        && current.use_ssh_config == target.use_ssh_config
        && current.ssh_config_path == target.ssh_config_path
        && current.proxy_jump == target.proxy_jump
        && current.proxy_command == target.proxy_command
        && (current.id == target.id
            || (target.port.is_some() && target.username.as_ref().is_some_and(|u| !u.is_empty())))
}

#[test]
fn upload_destination_never_treats_missing_identity_as_a_wildcard() {
    let mut current = SftpProfile::new("host");
    current.port = Some(2222);
    current.username = Some("alice".into());
    let mut target = SftpProfile::new("host");
    assert!(!same_endpoint(&current, &target));
    target.username = current.username.clone();
    assert!(!same_endpoint(&current, &target));
    target.port = current.port;
    assert!(same_endpoint(&current, &target));
    target.proxy_jump = Some("another-gateway".into());
    assert!(!same_endpoint(&current, &target));
    target.proxy_jump = None;
    target.username = Some("bob".into());
    assert!(!same_endpoint(&current, &target));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_bookmarks_splits_sftp_and_s3() {
        let mut sftp = SftpProfile::new("web.example.com");
        sftp.nickname = "Web".into();
        let mut s3 = SftpProfile::new_s3("s3.amazonaws.com");
        s3.nickname = "Assets".into();
        let (sftp_list, s3_list) = partition_bookmarks(&[sftp.clone(), s3.clone()]);
        assert_eq!(sftp_list, vec![sftp]);
        assert_eq!(s3_list, vec![s3]);
    }
}
