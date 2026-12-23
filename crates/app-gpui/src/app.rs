use crate::bridge::{
    BackendBridge, EditorWatchInfo, GuiInteractionRequest, MountedFolderInfo, SshConfigHost,
};
use crate::browser_state::{BrowserState, SortColumn, SortOrder, is_path_address};
use crate::i18n::tr;
use crate::text_input::TextInput;
use crate::{icons::Icon, theme};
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

mod bookmark;
mod bookmark_list;
mod connection_error;
mod context_menu;
mod dialogs;
mod exchange;
mod file_list;
mod ftp;
mod groups;
mod limits;
mod object;
mod relay;
mod search;
mod synchronize;
mod transfers;
mod vault;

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
        protocol: ProtocolKind,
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
    MoveSelection {
        entries: Vec<FileEntry>,
        input: Entity<TextInput>,
    },
    Chmod {
        paths: Vec<RemotePath>,
        input: Entity<TextInput>,
        recursive: bool,
        dirs_only: bool,
        files_only: bool,
    },
    SaveBookmark(bookmark::Form),
    Preview {
        title: String,
        content: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BookmarkCategory {
    All,
    Sftp,
    Ftp,
    S3,
    SshConfig,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BookmarkTarget {
    Saved(Uuid),
    Alias(usize),
}

#[derive(Default)]
struct BookmarkGroups {
    sftp: Vec<Arc<SftpProfile>>,
    ftp: Vec<Arc<SftpProfile>>,
    s3: Vec<Arc<SftpProfile>>,
}

impl From<Vec<SftpProfile>> for BookmarkGroups {
    fn from(bookmarks: Vec<SftpProfile>) -> Self {
        let mut groups = Self::default();
        for p in bookmarks {
            let group = if p.protocol.is_ftp() {
                &mut groups.ftp
            } else if p.is_s3() {
                &mut groups.s3
            } else {
                &mut groups.sftp
            };
            group.push(Arc::new(p));
        }
        groups
    }
}

// Each visible group contributes one header followed by its rows.
fn bookmark_row(
    groups: &[(BookmarkCategory, usize)],
    mut row: usize,
) -> Option<(BookmarkCategory, usize, Option<usize>)> {
    for &(category, count) in groups {
        if row <= count {
            return Some((category, count, row.checked_sub(1)));
        }
        row -= count + 1;
    }
    None
}

pub struct BookmarksChanged;
impl gpui::EventEmitter<BookmarksChanged> for MySftpApp {}

pub struct OpenSshTerminal(pub Vec<String>, pub core_model::SftpProfile, pub RemotePath);
impl gpui::EventEmitter<OpenSshTerminal> for MySftpApp {}

pub struct MySftpApp {
    bridge: Arc<BackendBridge>,
    pub(crate) window: gpui::AnyWindowHandle,
    focus_handle: FocusHandle,
    browser: BrowserState,
    search: Option<tokio::task::AbortHandle>,
    drag_origin: Option<(Point<Pixels>, usize)>,
    quick_connect_input: Entity<TextInput>,
    path_input: Entity<TextInput>,
    filter_input: Entity<TextInput>,
    bookmarks: BookmarkGroups,
    groups: groups::Groups,
    ssh_hosts: Vec<SshConfigHost>,
    mounts: Vec<MountedFolderInfo>,
    editor_watches: Vec<EditorWatchInfo>,
    bookmarks_open: bool,
    exchange_notice: Option<(String, bool)>,
    pending_delete: Option<Uuid>,
    selected_bookmark: Option<BookmarkTarget>,
    bookmark_category: BookmarkCategory,
    bookmark_updates: Option<gpui::Task<()>>,
    navigation: usize,
    status_message: String,
    status_is_error: bool,
    s3_failure: Option<connection_error::S3Failure>,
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
            TextInput::new("sftp://user@host  ·  s3://bucket  ·  rclone://remote", cx)
                .address()
                .native_input()
                .on_submit(move |val, window, cx| {
                    let text = val.to_string();
                    let app = weak_for_submit.clone();
                    // A path submission clears this input. Release its key handler first.
                    window.defer(cx, move |window, cx| {
                        let _ = app.update(cx, |app, cx| app.connect_from_uri(&text, window, cx));
                    });
                })
        });

        // The toolbar button follows the destination entered in the address bar.
        cx.observe(&quick_connect_input, |_, _, cx| cx.notify())
            .detach();

        let path_input = cx.new(|cx| {
            let app = app_weak.clone();
            TextInput::new(tf!("输入目录路径", "Enter a folder path"), cx)
                .native_input()
                .on_submit(move |value, window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        if !app.has_overlay() {
                            window.focus(&app.focus_handle, cx);
                            app.open_path(value, cx);
                        }
                    });
                })
        });

        let filter_input = cx.new(|cx| {
            let weak_for_change = app_weak.clone();
            let search = app_weak.clone();
            TextInput::new("⌕  过滤 · 回车递归 · re: 正则", cx)
                .on_submit(move |val, _, cx| {
                    if let Some(ent) = search.upgrade() {
                        ent.update(cx, |app, cx| app.search_tree(val, cx));
                    }
                })
                .on_change(move |val, _window, cx| {
                    let f = val.to_string();
                    if let Some(ent) = weak_for_change.upgrade() {
                        ent.update(cx, |app, cx| {
                            if let Some(task) = app.search.take() {
                                task.abort();
                                app.set_status(tr("已取消"), false, cx);
                            }
                            app.browser.set_filter(f);
                            cx.notify();
                        });
                    }
                })
        });

        let focus_handle = cx.focus_handle();
        window.focus(&quick_connect_input.focus_handle(cx), cx);

        Self {
            bridge,
            window: window.window_handle(),
            focus_handle,
            browser: BrowserState::new(),
            search: None,
            drag_origin: None,
            quick_connect_input,
            path_input,
            filter_input,
            bookmarks: BookmarkGroups::default(),
            groups: groups::Groups::default(),
            ssh_hosts: Vec::new(),
            mounts: Vec::new(),
            editor_watches: Vec::new(),
            bookmarks_open: false,
            exchange_notice: None,
            pending_delete: None,
            selected_bookmark: None,
            bookmark_category: BookmarkCategory::All,
            bookmark_updates: None,
            navigation: 0,
            status_message: String::new(),
            status_is_error: false,
            s3_failure: None,
            connecting: false,
            connected_label: None,
            context_menu: None,
            modal: None,
        }
    }

    fn spawn_interaction_listener(
        mut window: gpui::AnyWindowHandle,
        host: String,
        mut rx: mpsc::UnboundedReceiver<GuiInteractionRequest>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Some(req) = rx.recv().await {
                if let GuiInteractionRequest::Conflict { ctx, upload, reply } = req {
                    // A transfer outlives its file tab. Keep the window handle for
                    // conflicts, following the live tab if it moves to a new window.
                    if let Ok(current) = this.update(cx, |s, _| s.window) {
                        window = current;
                    }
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

    pub(crate) fn new_ssh_bookmark(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.bookmarks_open && self.modal.is_none() && !self.connecting {
            self.open_bookmark_modal(w, ProtocolKind::Sftp, None, None, cx);
        }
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
        self.pending_delete = None;
        self.selected_bookmark = None;
        self.exchange_notice = None;
        self.bookmarks_open = !self.bookmarks_open;
        if self.bookmarks_open {
            self.reload_bookmarks();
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
            self.groups = groups::Groups::default();
        }
        cx.notify();
    }

    fn finish_password(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(ModalState::Password {
            input,
            reply: Some(tx),
            ..
        }) = self.modal.take()
        {
            let _ = tx.send(accept.then(|| input.read(cx).value().to_string()));
        }
        w.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn handle_interaction_request(&mut self, req: GuiInteractionRequest, cx: &mut Context<Self>) {
        self.modal = Some(match req {
            GuiInteractionRequest::VerifyHostKey { prompt, reply } => ModalState::HostKey {
                prompt,
                reply: Some(reply),
            },
            GuiInteractionRequest::Password {
                protocol,
                username,
                host,
                reply,
            } => {
                let input = cx.new(|cx| TextInput::new("密码", cx).masked(true));
                let window = self.window;
                let focus = input.clone();
                let owner = self.focus_handle.clone();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, w, cx| {
                        if owner.contains_focused(w, cx) {
                            w.focus(&focus.focus_handle(cx), cx);
                        }
                    });
                });
                ModalState::Password {
                    protocol,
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
        self.s3_failure = None;
        self.status_message = msg;
        self.status_is_error = is_error;
        cx.notify();
    }

    fn open_external(
        &mut self,
        name: String,
        mounted: Option<PathBuf>,
        root: RemotePath,
        cx: &mut Context<Self>,
    ) {
        if self.connecting {
            return;
        }
        let label = mounted
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| format!("rclone://{name}"));
        let connection = self.bridge.new_connection(&label, None);
        Self::spawn_interaction_listener(
            self.window,
            label.clone(),
            connection.take_interaction_rx().unwrap(),
            cx,
        );
        self.connecting = true;
        self.set_status(
            tf!("正在连接 {label}…", "Connecting to {label}…"),
            false,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let bridge = connection.clone();
            let dir = root.clone();
            let result = connection
                .rt
                .spawn(async move { bridge.connect_external(name, mounted, &dir).await })
                .await;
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
                        s.quick_connect_input
                            .update(cx, |input, cx| input.connected(Some(label.clone()), cx));
                        s.set_status(label, false, cx);
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn edit_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_overlay() || self.s3_failure.is_some() {
            return;
        }
        self.context_menu = None;
        if self.bridge.current_session().is_some() {
            self.path_input.update(cx, |input, cx| {
                input.focus_and_select(Some(self.browser.current_dir.as_str()), window, cx);
            });
        } else {
            self.quick_connect_input.update(cx, |input, cx| {
                input.focus_and_select(None, window, cx);
            });
        }
        cx.notify();
    }

    fn open_path(&mut self, raw: &str, cx: &mut Context<Self>) {
        let path = raw.trim();
        if path.is_empty() {
            return;
        }
        if self.bridge.current_session().is_none() {
            self.set_status(tf!("请先连接服务器", "Connect to a server first"), true, cx);
        } else if path.contains("://") && !path.starts_with('/') {
            self.set_status(
                tf!(
                    "请在顶部地址栏输入连接地址",
                    "Enter connection URLs in the address bar above"
                ),
                true,
                cx,
            );
        } else {
            self.navigate_to(self.browser.current_dir.join(path), cx);
        }
    }

    fn connect_from_uri(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_overlay() {
            return;
        }
        let trimmed = raw.trim();
        if is_path_address(trimmed) {
            if self.bridge.current_session().is_some() {
                self.quick_connect_input
                    .update(cx, |input, cx| input.clear(cx));
                window.focus(&self.focus_handle, cx);
            }
            self.open_path(trimmed, cx);
            return;
        }
        window.focus(&self.focus_handle, cx);
        if trimmed.is_empty() {
            if let Some(profile) = self.bridge.active_profile() {
                self.connect_profile(profile, cx);
                return;
            }
            match self.bridge.external_reconnect() {
                Ok(Some((name, mounted))) => {
                    self.open_external(name, mounted, self.browser.current_dir.clone(), cx)
                }
                Err(e) => self.set_status(e.to_string(), true, cx),
                Ok(None) => self.set_status(
                    tf!(
                        "请输入主机或 SFTP、FTP、FTPS、S3、rclone 地址",
                        "Enter a host or an SFTP, FTP, FTPS, S3 or rclone address"
                    ),
                    true,
                    cx,
                ),
            }
            return;
        }
        if trimmed.split_once(':').is_some_and(|(scheme, _)| {
            matches!(
                scheme.to_ascii_lowercase().as_str(),
                "ftp" | "ftps" | "ftps-implicit"
            )
        }) {
            match ftp::parse(trimmed) {
                Ok(p) => self.connect_profile(p, cx),
                Err(e) => self.set_status(e, true, cx),
            }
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
            match sftp_location(trimmed) {
                Ok(profile) => profile,
                Err(message) => {
                    self.set_status(message, true, cx);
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
        !self.connecting
            && self.bridge.current_session().is_some()
            && self
                .bridge
                .active_profile()
                .is_some_and(|p| same_endpoint(&p, target))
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
        self.set_status(
            tf!("正在连接 {label}...", "Connecting to {label}…"),
            false,
            cx,
        );

        // Keep the URI hint free of passwords, tokens and S3 access keys.
        let host = if profile.host.contains(':') && !profile.host.starts_with('[') {
            format!("[{}]", profile.host)
        } else {
            profile.host.clone()
        };
        let port = profile.effective_port();
        let address = if profile.protocol.is_ftp() {
            ftp::address(&profile)
        } else if profile.is_s3() {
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
            let path = profile.default_path.as_deref().unwrap_or("");
            // Keep a displayed address reusable, including literal "%20" in a name.
            let path = path
                .replace('%', "%25")
                .replace('?', "%3F")
                .replace('#', "%23");
            format!("{}://{user}{host}:{port}{path}", profile.protocol.scheme())
        };
        let protocol = profile.protocol;
        let key_only = profile.ssh_key_only();
        let s3_target = connection_error::S3Failure::new(&profile);
        let connection = self.bridge.new_connection(&label, Some(&profile));
        Self::spawn_interaction_listener(
            self.window,
            label.clone(),
            connection.take_interaction_rx().unwrap(),
            cx,
        );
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
                    Ok(Err(core_model::CoreError::Cancelled)) => {
                        app.set_status(tr("已取消连接"), false, cx);
                    }
                    Ok(Err(err)) => {
                        tracing::error!(target: "app_gpui::sftp", label = %label, "connection failed: {err}");
                        if let Some(target) = s3_target {
                            let failure = target.diagnose(&err);
                            let status = if app.connected_label.is_some() {
                                format!("{} · {err}", failure.hint())
                            } else {
                                format!("S3 · {err}")
                            };
                            app.set_status(status, true, cx);
                            app.s3_failure = Some(failure);
                        } else if key_only && matches!(err, core_model::CoreError::AuthFailed(_)) {
                            app.set_status(tr("密钥或证书认证失败，请检查主机别名、用户名和 SSH 配置。需要额外验证时请选择自动。"), true, cx);
                        } else if protocol.is_ftp() {
                            let hint = if protocol == ProtocolKind::Ftp {
                                tr("FTP 连接失败，请检查地址、端口、账号密码和目录权限。")
                            } else {
                                tr("FTPS 连接失败，请检查 TLS 模式、证书、端口和账号密码。未尝试明文连接。")
                            };
                            let message = match err {
                                core_model::CoreError::Protocol(_) => hint.to_owned(),
                                _ => format!("{hint} · {err}"),
                            };
                            app.set_status(message, true, cx);
                        } else {
                            app.set_status(tf!("连接失败: {err}", "Connection failed: {err}"), true, cx);
                        }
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
                        app.set_status(
                            tf!("{dir} ({count} 项)", "{dir} ({count} items)"),
                            false,
                            cx,
                        );
                    }
                    Ok(Err(e)) => app.set_status(
                        tf!("列出目录失败: {e}", "Could not list folder: {e}"),
                        true,
                        cx,
                    ),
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
            tf!(
                "正在按需挂载 {dir} 并在 {ed_name} 中打开...",
                "Mounting {dir} and opening it in {ed_name}…"
            ),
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
                        tf!(
                            "已按需挂载 {} -> {} (将在打开具体文件时按需下载)",
                            "Mounted {} at {}. Files download when opened.",
                            info.remote_root,
                            info.mount_point.display()
                        ),
                        false,
                        cx,
                    );
                }
                Ok(Err(e)) => {
                    app.set_status(tf!("按需挂载失败: {e}", "Mount failed: {e}"), true, cx)
                }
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
            tf!(
                "正在下载并在 {ed_name} 中打开 {file}...",
                "Downloading and opening {file} in {ed_name}…"
            ),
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
                        tf!(
                            "已在 {ed_name} 打开 {}（保存文件将自动静默回传）",
                            "Opened in {ed_name}: {}. Saves upload automatically.",
                            info.remote_path
                        ),
                        false,
                        cx,
                    );
                }
                Ok(Err(e)) => app.set_status(
                    tf!("打开编辑器失败: {e}", "Could not open editor: {e}"),
                    true,
                    cx,
                ),
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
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
                    app.reload_bookmarks();
                    cx.emit(BookmarksChanged);
                    app.set_status(tf!("已导入 .duck 书签: {}", "Imported .duck bookmark: {}", p.nickname), false, cx);
                }
                Err(e) => app.set_status(tf!("导入 .duck 失败: {e}", "Could not import .duck bookmark: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn confirm_delete(
        &mut self,
        entries: Vec<FileEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        cx.notify();
        if entries.is_empty() || entries.iter().any(|e| e.path.is_root()) {
            return;
        }
        let host = self.connected_label.as_deref().unwrap_or_default();
        let count = entries.len();
        let paths = entries
            .iter()
            .take(8)
            .map(|e| e.path.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let more = if count > 8 { "\n…" } else { "" };
        let detail = tf!(
            "{host}\n{paths}{more}\n将递归删除文件夹内的所有内容。此操作无法撤销。",
            "{host}\n{paths}{more}\nAll folder contents will be deleted recursively. This cannot be undone."
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tf!(
                "确认删除 {count} 个远端项目？",
                "Delete {count} remote items?"
            ),
            Some(&detail),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new(tr("删除")),
            ],
            cx,
        );
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let rt = bridge.rt.clone();
            let mut done = 0;
            for entry in entries {
                let connection = bridge.clone();
                let result = rt
                    .spawn(async move { connection.delete_entry(&entry).await })
                    .await;
                let error = match result {
                    Ok(Ok(())) => {
                        done += 1;
                        continue;
                    }
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                };
                let _ = this.update(cx, |app, cx| {
                    if Arc::ptr_eq(&bridge, &app.bridge) {
                        app.set_status(
                            tf!(
                                "已删除 {done}/{count}，操作停止：{error}",
                                "Deleted {done}/{count}, stopped: {error}"
                            ),
                            true,
                            cx,
                        );
                    }
                });
                return;
            }
            let _ = this.update(cx, |app, cx| {
                if Arc::ptr_eq(&bridge, &app.bridge) {
                    app.refresh_current(cx);
                }
            });
        })
        .detach();
    }

    fn share_link(&mut self, path: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(session) = self.bridge.current_session() else {
            return;
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tf!("复制限时下载链接", "Copy temporary download link"),
            Some(&tf!(
                "任何持有链接的人都可下载 {path}。临时凭证可能提前到期。",
                "Anyone with the link can download {path}. Temporary credentials may expire sooner."
            )),
            &[
                tr("取消"),
                &tf!("15 分钟", "15 minutes"),
                &tf!("1 小时", "1 hour"),
                &tf!("24 小时", "24 hours"),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let seconds = match answer.await {
                Ok(1) => 900,
                Ok(2) => 3600,
                Ok(3) => 86400,
                _ => return,
            };
            let _ = this.update(cx, |s, cx| match session.download_link(&path, seconds) {
                Ok(link) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(link));
                    s.set_status(
                        tf!("已复制限时下载链接", "Temporary download link copied"),
                        false,
                        cx,
                    );
                }
                Err(e) => s.set_status(e.to_string(), true, cx),
            });
        })
        .detach();
    }

    fn preview_file(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(
            tf!("正在预览 {}...", "Previewing {}…", entry.name),
            false,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let path = entry.path.clone();
            let title = tf!(
                "快速预览: {} (前 64 KiB)",
                "Quick Look: {} (first 64 KiB)",
                entry.name
            );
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
        self.set_status(
            tf!(
                "正在计算 {} SHA-256...",
                "Calculating SHA-256 for {}…",
                entry.name
            ),
            false,
            cx,
        );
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
                Ok(Err(e)) => {
                    app.set_status(tf!("计算失败: {e}", "Calculation failed: {e}"), true, cx)
                }
                Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    fn compress_entry(&mut self, entry: FileEntry, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        self.set_status(
            tf!(
                "正在远端打包 {}.tar.gz...",
                "Archiving {}.tar.gz on server…",
                entry.name
            ),
            false,
            cx,
        );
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
        self.set_status(
            tf!("正在远端解压 {}...", "Extracting {} on server…", entry.name),
            false,
            cx,
        );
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
                Ok(Err(e)) => {
                    app.set_status(tf!("解压失败: {e}", "Extraction failed: {e}"), true, cx)
                }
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
                        content: tf!(
                            "总容量: {}\n已使用: {}\n可用空间: {}",
                            "Capacity: {}\nUsed: {}\nAvailable: {}",
                            theme::format_bytes(q.total_bytes),
                            theme::format_bytes(q.used_bytes),
                            theme::format_bytes(q.available_bytes),
                        ),
                    });
                    cx.notify();
                }
                Ok(Ok(None)) => app.set_status(tr("服务端未返回磁盘配额信息"), false, cx),
                Ok(Err(e)) => app.set_status(
                    tf!("查询配额失败: {e}", "Could not read quota: {e}"),
                    true,
                    cx,
                ),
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
                Ok(Ok(n)) => app.set_status(
                    tf!("已强制回传 {n} 个修改文件", "Uploaded {n} changed files"),
                    false,
                    cx,
                ),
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
                    Ok(Err(e)) => {
                        app.set_status(tf!("卸载失败: {e}", "Unmount failed: {e}"), true, cx)
                    }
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

    fn connect_button(&self, connected: bool, cx: &Context<Self>) -> impl IntoElement {
        let (id, label) = if self.connecting {
            ("btn-connecting", tr("连接中..."))
        } else if connected && is_path_address(self.quick_connect_input.read(cx).value()) {
            ("btn-open-path", tr("前往目录"))
        } else if connected {
            ("btn-connect", tr("重新连接"))
        } else {
            ("btn-connect", tr("连接"))
        };
        action_btn(
            id,
            label,
            if connected {
                theme::bg_active()
            } else {
                theme::accent_cyan()
            },
            cx.listener(|this, _, window, cx| {
                let val = this.quick_connect_input.read(cx).value().to_string();
                this.connect_from_uri(&val, window, cx);
            }),
        )
    }

    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let caps = self.bridge.current_capabilities();
        let cur_dir = self.browser.current_dir.clone();
        let default_ed = self.default_folder_editor();
        div()
            .id("file-toolbar")
            .overflow_x_scroll()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(50.))
            .px(px(14.))
            .bg(theme::bg_surface())
            .child(
                div()
                    .flex_1()
                    .min_w(px(190.))
                    .mr(px(4.))
                    .child(self.quick_connect_input.clone()),
            )
            .child(self.connect_button(true, cx))
            .child(small_btn(
                "btn-disconnect",
                tr("断开"),
                cx.listener(|this, _, window, cx| {
                    if this.connecting {
                        return;
                    }
                    this.navigation += 1;
                    this.bridge = this.bridge.new_connection("", None);
                    this.connected_label = None;
                    this.quick_connect_input
                        .update(cx, |input, cx| input.connected(None, cx));
                    window.focus(&this.quick_connect_input.focus_handle(cx), cx);
                    this.browser.set_directory(RemotePath::root(), Vec::new());
                    this.set_status(tr("已断开连接"), false, cx);
                }),
            ))
            .child(tool_separator())
            .child(small_btn(
                "bookmarks",
                tr("书签"),
                cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus_handle, cx);
                    s.toggle_bookmarks(cx);
                }),
            ))
            .child(small_btn(
                "btn-mkdir",
                tr("文件夹"),
                cx.listener(|this, _, _, cx| {
                    let input = cx.new(|cx| TextInput::new("新文件夹名称", cx));
                    this.modal = Some(ModalState::NewFolder { input });
                    cx.notify();
                }),
            ))
            .child(small_btn(
                "btn-upload",
                tr("上传"),
                cx.listener(|this, _, _, cx| this.pick_and_upload_local_file(cx)),
            ))
            .when(caps.contains(Capabilities::REMOTE_EXEC), |el| {
                el.child(small_btn(
                    "btn-term",
                    tr("终端"),
                    cx.listener(|this, _, _, cx| {
                        let dir = this.browser.current_dir.clone();
                        match this.bridge.terminal_args(&dir) {
                            Ok(args) => {
                                if let Some(profile) = this.bridge.active_profile() {
                                    cx.emit(OpenSshTerminal(args, profile, dir))
                                }
                            }
                            Err(e) => this.set_status(
                                tf!("打开终端失败: {e}", "Could not open terminal: {e}"),
                                true,
                                cx,
                            ),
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
                el.child(small_btn(
                    "btn-edit-cur-folder",
                    tf!("按需编辑文件夹 ({})", "Edit Folder ({})", tr(&ed.name)),
                    cx.listener(move |this, _, _, cx| {
                        this.open_folder_in_editor(d.clone(), ed.clone(), cx);
                    }),
                ))
            })
    }
}

impl Focusable for MySftpApp {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.connected_label.is_none()
            && !self.has_overlay()
            && self.s3_failure.is_none()
            && !self.connecting
        {
            self.quick_connect_input.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl Render for MySftpApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context_menu = self.context_menu.clone();
        let connected = self.bridge.current_session().is_some();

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
                if e.keystroke.key == "escape" && !s.has_overlay() {
                    let path = s.path_input.focus_handle(cx).is_focused(window);
                    let address = s.quick_connect_input.focus_handle(cx).is_focused(window);
                    if path || address {
                        let input = if path {
                            &s.path_input
                        } else {
                            &s.quick_connect_input
                        };
                        if input.read(cx).composing() {
                            return;
                        }
                        if address && s.connected_label.is_some() {
                            input.update(cx, |input, cx| input.clear(cx));
                        }
                        window.focus(&s.focus_handle, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                if matches!(s.modal, Some(ModalState::Password { .. }))
                    && matches!(e.keystroke.key.as_str(), "escape" | "enter")
                {
                    s.finish_password(e.keystroke.key == "enter", window, cx);
                    cx.stop_propagation();
                    return;
                }
                if let Some(ModalState::SaveBookmark(form)) = &s.modal {
                    match e.keystroke.key.as_str() {
                        "escape" => s.dismiss_bookmark(window, cx),
                        "enter" => s.save_bookmark_form(window, cx),
                        "tab" => form.focus_next(e.keystroke.modifiers.shift, window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    return;
                }
                if e.keystroke.key == "enter"
                    && s.bookmarks_open
                    && s.modal.is_none()
                    && s.pending_delete.is_none()
                    && s.selected_bookmark.is_some()
                    && s.focus_handle.is_focused(window)
                {
                    s.connect_selected(cx);
                    cx.stop_propagation();
                    return;
                }
                if e.keystroke.key == "escape" && s.pending_delete.take().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if e.keystroke.key == "escape"
                    && let Some(task) = s.search.take()
                {
                    task.abort();
                    s.set_status(tr("已取消"), false, cx);
                    cx.stop_propagation();
                    return;
                }
                if !s.has_overlay() && s.focus_handle.is_focused(window) {
                    let mods = e.keystroke.modifiers;
                    let plain_cmd = mods.platform && !mods.control && !mods.alt && !mods.shift;
                    if plain_cmd && e.keystroke.key == "a" {
                        s.browser.select_all();
                    } else if plain_cmd && e.keystroke.key == "c" {
                        s.copy_selection(cx);
                    } else if plain_cmd && e.keystroke.key == "v" {
                        s.paste_selection(window, cx);
                    } else if !mods.platform && e.keystroke.key == "space" {
                        s.quick_look(cx);
                    } else if e.keystroke.key == "escape" {
                        s.browser.clear_selection();
                        s.context_menu = None;
                    } else {
                        return;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
                if e.keystroke.key == "escape" && s.bookmarks_open && s.modal.is_none() {
                    s.toggle_bookmarks(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|s, event: &gpui::MouseMoveEvent, window, _| {
                let Some((origin, _)) = s.drag_origin else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) || s.has_overlay() {
                    s.drag_origin = None;
                } else if (event.position.x - origin.x).abs() + (event.position.y - origin.y).abs()
                    >= px(5.)
                {
                    s.drag_origin = None;
                    #[cfg(target_os = "macos")]
                    crate::finder::start(window, s.bridge.clone(), s.browser.selected_entries());
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    if let Some((_, row)) = s.drag_origin.take()
                        && s.browser.selected.len() > 1
                    {
                        s.browser.select(row, false, false);
                        cx.notify();
                    }
                }),
            )
            .when(connected, |d| d.child(self.render_toolbar(cx)))
            .child(
                div().flex_1().min_h_0().flex().relative().child(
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
                                .when(connected, |d| {
                                    d.min_w(px(600.))
                                        .child(self.render_file_browser(window, cx))
                                })
                                .when(!connected, |d| d.child(self.connection_start(cx))),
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
                    .text_size(px(12.))
                    .gap(px(6.))
                    .when(!connected, |d| {
                        d.child(tiny_btn(
                            "open-volume",
                            tf!("挂载卷…", "Mounted Folder…"),
                            cx.listener(|s, _, _, cx| s.pick_volume(false, cx)),
                        ))
                        .child(tiny_btn(
                            "open-cryptomator",
                            "Cryptomator…",
                            cx.listener(|s, _, window, cx| s.cryptomator(window, cx)),
                        ))
                        .when(!self.status_message.is_empty(), |d| {
                            d.child(tool_separator())
                        })
                    })
                    .when(!self.browser.selected.is_empty(), |d| {
                        d.child(
                            div()
                                .mr(px(12.))
                                .text_color(theme::accent_cyan())
                                .child(tf!(
                                    "已选 {} 项",
                                    "{} selected",
                                    self.browser.selected.len()
                                )),
                        )
                    })
                    .child(
                        div()
                            .text_color(if self.status_is_error {
                                theme::accent_red()
                            } else {
                                theme::text_secondary()
                            })
                            .id("transfer-status-message")
                            .when(!self.status_message.is_empty(), |d| {
                                d.tooltip(crate::terminal::hint(
                                    tr(&self.status_message).to_owned(),
                                ))
                            })
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(tr(&self.status_message).to_owned()),
                    )
                    .child({
                        let label = match &self.connected_label {
                            _ if self.connecting => tr("连接中…").to_owned(),
                            Some(l) => tf!("已连接 · {l}", "Connected · {l}"),
                            None => tr("未连接").to_owned(),
                        };
                        div()
                            .id("transfer-connection")
                            .flex_none()
                            .flex()
                            .items_center()
                            .ml(px(12.))
                            .gap(px(6.))
                            .tooltip(crate::terminal::hint(label.clone()))
                            .child(
                                theme::dot(self.connected_label.is_some())
                                    .flex_none()
                                    .when(self.connecting, |d| d.bg(theme::accent_amber())),
                            )
                            .child(
                                div()
                                    .max_w(px(210.))
                                    .truncate()
                                    .text_color(theme::text_primary())
                                    .child(label),
                            )
                    }),
            )
            .when(
                self.bookmarks_open && !matches!(self.modal, Some(ModalState::SaveBookmark(_))),
                |el| el.child(self.render_bookmarks(window, cx)),
            )
            .when_some(context_menu, |el, menu| {
                el.child(self.render_context_menu(&menu, window, cx))
            })
            .when_some(self.modal.as_ref(), |el, modal| {
                el.child(self.render_modal(modal, window, cx))
            })
    }
}

fn ftp_notice(protocol: ProtocolKind) -> gpui::Div {
    let plain = protocol == ProtocolKind::Ftp;
    let color = if plain {
        theme::accent_amber()
    } else {
        theme::accent_green()
    };
    let message = match protocol {
        ProtocolKind::Ftp => tr("FTP 不加密，用户名、密码和文件均明文传输。建议使用 FTPS。"),
        ProtocolKind::FtpsImplicit => {
            tr("隐式 FTPS · 从连接开始使用 TLS，校验证书。默认端口 990。")
        }
        _ => tr("显式 FTPS · 登录前要求 TLS，校验证书。默认端口 21。"),
    };
    div()
        .flex()
        .gap(px(8.))
        .items_center()
        .p(px(9.))
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(color)
        .bg(theme::tint(color, 0.08))
        .child(
            if plain { Icon::Globe } else { Icon::Lock }
                .view(15.)
                .text_color(color),
        )
        .child(div().flex_1().child(message))
}

fn tool_separator() -> gpui::Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(16.))
        .mx(px(6.))
        .bg(theme::border())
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
    id: &'static str,
    label: impl Into<SharedString>,
    bg: gpui::Rgba,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let text = label.into();
    let disabled = id == "btn-connecting";
    let foreground = if bg == theme::accent_cyan() {
        theme::on_accent()
    } else {
        theme::text_primary()
    };
    let icon = match id {
        "btn-connect" | "btn-connecting" => Some(Icon::Connect),
        "btn-open-path" => Some(Icon::Folder),
        "edit-failed-s3" => Some(Icon::Edit),
        "bookmark-save" => Some(Icon::Check),
        "btn-add-bm" => Some(Icon::Plus),
        _ => None,
    };
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .gap(px(6.))
        .bg(bg)
        .text_color(foreground)
        .when_some(icon, |d, icon| {
            d.child(icon.view(15.).text_color(foreground))
        })
        .when(disabled, |d| d.opacity(0.42))
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.opacity(0.88))
                .active(|s| s.opacity(0.75))
                .on_mouse_down(MouseButton::Left, on_click)
        })
        .child(text)
}

fn small_btn(
    id: &'static str,
    label: impl Into<SharedString>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let icon = match id {
        "bookmarks" | "empty-open-bookmarks" => Some(Icon::Bookmark),
        "btn-quota" => Some(Icon::Drive),
        "btn-disconnect" => Some(Icon::Disconnect),
        "btn-up" => Some(Icon::Up),
        "btn-refresh" => Some(Icon::Refresh),
        "btn-mkdir" => Some(Icon::NewFolder),
        "btn-upload" => Some(Icon::Upload),
        "btn-term" => Some(Icon::Terminal),
        "btn-edit-cur-folder" => Some(Icon::Edit),
        _ => None,
    };
    let label = label.into();
    let compact = icon.is_some() && id != "empty-open-bookmarks";
    let highlight = if id == "btn-disconnect" {
        theme::accent_red()
    } else {
        theme::accent_cyan()
    };
    div()
        .id(id)
        .group("file-tool")
        .flex_none()
        .whitespace_nowrap()
        .h(px(32.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text_primary())
        .cursor_pointer()
        .hover(move |s| s.bg(theme::bg_hover()).text_color(highlight))
        .active(|s| s.opacity(0.8))
        .on_mouse_down(MouseButton::Left, on_click)
        .gap(px(6.))
        .when_some(icon, |d, icon| {
            d.child(
                icon.view(17.)
                    .group_hover("file-tool", move |i| i.text_color(highlight)),
            )
        })
        .when(compact, |d| {
            d.w(px(32.))
                .px(px(0.))
                .tooltip(crate::terminal::hint(label.clone()))
        })
        .when(!compact, |d| d.child(label))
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
        .rounded(px(5.))
        .bg(theme::tint(theme::text_primary(), 0.055))
        .text_size(px(12.))
        .text_color(theme::text_secondary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_selected()).text_color(theme::accent_cyan()))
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
        .text_size(px(13.))
        .text_color(theme::text_secondary())
        .border_b_2()
        .border_color(gpui::transparent_black())
        .when(active, |d| {
            d.border_color(theme::accent_cyan())
                .text_color(theme::text_primary())
                .font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .hover(|s| s.text_color(theme::accent_cyan()))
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
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(theme::text_secondary())
        .when(active, |d| {
            d.bg(theme::bg_selected())
                .text_color(theme::accent_cyan())
                .font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .when(!active, |d| {
            d.hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn menu_section_title(label: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px(px(10.))
        .py(px(4.))
        .text_size(px(12.))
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
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(accent.unwrap_or_else(theme::text_primary))
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn field(icon: Icon, label: &'static str, input: &Entity<TextInput>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_color(theme::text_secondary())
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(icon.view(14.).text_color(theme::text_muted()))
                .child(label),
        )
        .child(input.clone())
}

fn modal_header(
    title: impl Into<SharedString>,
    close_id: &'static str,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let title = title.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .text_color(theme::text_primary())
        .child(
            div()
                .id("modal-title")
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .tooltip(crate::terminal::hint(title.clone()))
                .child(title),
        )
        .child(crate::icons::popup_close(close_id).on_mouse_down(MouseButton::Left, on_close))
}

fn modal_card(
    title: impl Into<SharedString>,
    body: impl IntoElement,
    cancel_label: &'static str,
    ok_label: &'static str,
    on_cancel: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_ok: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    // Both controls must also resolve pending authentication requests.
    let cancel = std::rc::Rc::new(on_cancel);
    let close = cancel.clone();
    div()
        .w(px(460.))
        .p(px(20.))
        .rounded(px(14.))
        .shadow_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_strong())
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(modal_header(title, "modal-close", move |ev, w, cx| {
            close(ev, w, cx)
        }))
        .child(body)
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(small_btn("modal-cancel", cancel_label, move |ev, w, cx| {
                    cancel(ev, w, cx)
                }))
                .child(action_btn(
                    "modal-ok",
                    ok_label,
                    theme::accent_cyan(),
                    on_ok,
                )),
        )
}

fn sftp_location(raw: &str) -> Result<SftpProfile, String> {
    let url = Url::parse(raw).map_err(|e| tf!("无效 URI: {e}", "Invalid URI: {e}"))?;
    let host = url
        .host_str()
        .ok_or_else(|| tr("URI 缺少主机名").to_owned())?;
    let mut profile = SftpProfile::new(host);
    profile.port = url.port();
    if !url.username().is_empty() {
        profile.username = Some(url.username().to_owned());
    }
    if !url.path().is_empty() && url.path() != "/" {
        // Url percent-encodes even unescaped Unicode and spaces. SFTP expects
        // the literal remote file name. Never decode a plain directory entry.
        let invalid = || tf!("无效的目录路径", "Invalid folder path");
        let path = percent_encoding::percent_decode_str(url.path())
            .decode_utf8()
            .map_err(|_| invalid())?;
        if path.chars().any(char::is_control) {
            return Err(invalid());
        }
        profile.default_path = Some(path.into_owned());
    }
    Ok(profile)
}

fn same_endpoint(current: &SftpProfile, target: &SftpProfile) -> bool {
    current.protocol == ProtocolKind::Sftp
        && target.protocol == ProtocolKind::Sftp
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
    fn sftp_address_decodes_a_typed_or_pasted_directory_once() {
        for uri in [
            "sftp://alice@host:2222/发布 资料",
            "ssh://alice@host:2222/发布%20资料",
        ] {
            let profile = sftp_location(uri).unwrap();
            assert_eq!(profile.host, "host");
            assert_eq!(profile.port, Some(2222));
            assert_eq!(profile.username.as_deref(), Some("alice"));
            assert_eq!(profile.default_path.as_deref(), Some("/发布 资料"));
        }
        assert_eq!(
            sftp_location("sftp://host/a%2520b")
                .unwrap()
                .default_path
                .as_deref(),
            Some("/a%20b")
        );
        assert!(sftp_location("sftp://host/%00").is_err());
        assert!(sftp_location("sftp://host/%FF").is_err());
    }

    #[test]
    fn bookmark_rows_follow_filtered_group_headers() {
        use BookmarkCategory::*;
        let groups = [(Sftp, 2), (S3, 1), (SshConfig, 3)];
        assert_eq!(bookmark_row(&groups, 0), Some((Sftp, 2, None)));
        assert_eq!(bookmark_row(&groups, 3), Some((S3, 1, None)));
        assert_eq!(bookmark_row(&groups, 4), Some((S3, 1, Some(0))));
        assert_eq!(bookmark_row(&groups, 8), Some((SshConfig, 3, Some(2))));
        assert_eq!(bookmark_row(&groups, 9), None);
        assert_eq!(bookmark_row(&groups[2..], 1), Some((SshConfig, 3, Some(0))));
    }

    #[test]
    fn bookmark_ranges_survive_jumps_between_list_ends() {
        use BookmarkCategory::*;
        let groups = [(Sftp, 1000), (S3, 1), (SshConfig, 1000)];
        for row in [2003, 0, 1003, 1001, 1000, 1002, 1, 2003] {
            let (category, count, index) = bookmark_row(&groups, row).unwrap();
            let start = match category {
                Sftp => 0,
                S3 => 1001,
                SshConfig => 1003,
                All | Ftp => unreachable!(),
            };
            assert_eq!(index, (row - start).checked_sub(1));
            assert!(index.is_none_or(|i| i < count));
        }
        assert_eq!(
            bookmark_row(&groups, 2003),
            Some((SshConfig, 1000, Some(999)))
        );
        assert_eq!(bookmark_row(&groups, 2004), None);
    }

    #[test]
    fn partition_bookmarks_splits_sftp_and_s3() {
        let mut sftp = SftpProfile::new("web.example.com");
        sftp.nickname = "Web".into();
        let mut s3 = SftpProfile::new_s3("s3.amazonaws.com");
        s3.nickname = "Assets".into();
        let ftp = ftp::parse("ftps://user@localhost").unwrap();
        let groups = BookmarkGroups::from(vec![sftp.clone(), s3.clone(), ftp.clone()]);
        assert_eq!(*groups.ftp[0], ftp);
        assert_eq!(groups.sftp.len(), 1);
        assert_eq!(*groups.sftp[0], sftp);
        assert_eq!(*groups.s3[0], s3);
    }
}
