use crate::i18n::tr;
use crate::{app::tiny_btn, bridge::BackendBridge, icons::Icon, sparkline::speed_sparkline, theme};
use core_model::{TransferDirection, TransferId, TransferRecord, TransferState};
use core_proto::TransferSnapshot;
use core_vfs::VfsEvent;
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct HideActivity;
impl gpui::EventEmitter<HideActivity> for Activity {}

pub struct ReconnectTransfer {
    pub record: TransferRecord,
    pub profile: Option<core_model::SftpProfile>,
}
impl gpui::EventEmitter<ReconnectTransfer> for Activity {}

pub(crate) fn retry_detail(
    record: &TransferRecord,
    profile: Option<&core_model::SftpProfile>,
) -> String {
    let identity = profile
        .map(|p| {
            // S3 usernames may be access keys. Identify the endpoint and bucket instead.
            let account = if p.is_s3() {
                p.s3_options().bucket.unwrap_or_default()
            } else {
                p.username.clone().unwrap_or_default()
            };
            format!(
                "{}  {}:{}  {account}",
                p.protocol.scheme().to_uppercase(),
                p.host,
                p.effective_port()
            )
        })
        .unwrap_or_else(|| {
            tf!(
                "原书签不存在或临时连接已关闭",
                "Bookmark missing or temporary connection closed"
            )
        });
    let local = record.local_path.display().to_string();
    let remote = format!("{identity}  {}", record.remote_path);
    let (source, target) = if record.direction.is_download() {
        (remote, local)
    } else {
        (local, remote)
    };
    let note = if record.direction.is_directory() {
        tf!(
            "将重新扫描整个目录，包含新增文件。替换前会询问。",
            "Rescan the folder including new files. Ask before replacing."
        )
    } else {
        tf!(
            "重名时询问，无法续传时需另行确认覆盖。",
            "Ask on conflict. Replacement requires confirmation if resume fails."
        )
    };
    tf!(
        "来源  {source}\n目标  {target}\n{note}",
        "From  {source}\nTo  {target}\n{note}"
    )
}

type Row = (Arc<str>, TransferRecord, TransferSnapshot);

fn active(state: TransferState) -> bool {
    matches!(
        state,
        TransferState::Running | TransferState::Queued | TransferState::Paused
    )
}

fn pausable(direction: TransferDirection, state: TransferState) -> bool {
    !direction.is_directory() && matches!(state, TransferState::Running | TransferState::Paused)
}

fn progress(
    direction: TransferDirection,
    state: TransferState,
    snapshot: TransferSnapshot,
) -> Option<f64> {
    (pausable(direction, state) && snapshot.total_bytes > 0).then(|| snapshot.progress_fraction())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransferCommand {
    Tasks,
    Mounts,
    Collapse,
    Previous,
    Next,
    Pause,
    Cancel,
    Retry,
    Reveal,
    Dismiss,
}

impl TransferCommand {
    fn available(self, direction: TransferDirection, state: TransferState, retrying: bool) -> bool {
        use TransferState::*;
        match self {
            Self::Pause => pausable(direction, state),
            Self::Cancel => active(state),
            Self::Retry => matches!(state, Failed | Cancelled) && !retrying,
            Self::Reveal => state == Completed && direction.is_download(),
            Self::Dismiss => state == Failed && !retrying,
            _ => false,
        }
    }
}

pub struct Activity {
    focus: gpui::FocusHandle,
    selected: Option<TransferId>,
    scroll: gpui::ScrollHandle,
    mount_scroll: gpui::ScrollHandle,
    rows: Vec<Row>,
    retrying: std::collections::HashSet<TransferId>,
    retry_message: Option<String>,
    bridge: Arc<BackendBridge>,
    mounts_view: bool,
    samples: HashMap<TransferId, u64>,
    speeds: HashMap<TransferId, f64>,
    collapsed: bool,
    last: Instant,
    history: Vec<f64>,
}

impl gpui::Focusable for Activity {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl Activity {
    pub fn new(bridge: Arc<BackendBridge>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        s.sample();
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut panel = Self {
            focus: cx.focus_handle(),
            selected: None,
            scroll: gpui::ScrollHandle::new(),
            mount_scroll: gpui::ScrollHandle::new(),
            retrying: Default::default(),
            retry_message: None,
            rows: vec![],
            bridge,
            mounts_view: false,
            samples: HashMap::new(),
            speeds: HashMap::new(),
            collapsed: false,
            last: Instant::now(),
            history: vec![0.; 32],
        };
        panel.sample();
        if let Some(index) = panel
            .rows
            .iter()
            .position(|(_, r, _)| r.state == TransferState::Failed)
        {
            panel.selected = Some(panel.rows[index].1.id);
            panel.scroll.scroll_to_item(index);
        }
        panel
    }

    fn sample(&mut self) {
        self.rows = self.bridge.manager.activity(40);
        // Transfer order changes while jobs run. Keep the user's selected ID.
        if !self
            .rows
            .iter()
            .any(|(_, r, _)| Some(r.id) == self.selected)
        {
            self.selected = self.rows.first().map(|(_, r, _)| r.id);
        }
        let dt = self.last.elapsed().as_secs_f64();
        self.speeds.clear();
        let mut samples = HashMap::new();
        for (_, rec, snap) in &self.rows {
            if !rec.direction.is_directory()
                && let Some(prev) = self.samples.get(&rec.id)
            {
                self.speeds.insert(
                    rec.id,
                    snap.bytes_transferred.saturating_sub(*prev) as f64 / dt.max(0.001),
                );
            }
            if matches!(rec.state, TransferState::Running | TransferState::Queued) {
                samples.insert(rec.id, snap.bytes_transferred);
            }
        }
        self.history.rotate_left(1);
        *self.history.last_mut().unwrap() = self.speeds.values().fold(0., |total, s| total + s);
        self.last = Instant::now();
        self.samples = samples;
    }

    fn retry(&mut self, record: TransferRecord, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = record
            .bookmark_id
            .and_then(|id| self.bridge.retry_connection(id))
        else {
            let profile = record
                .bookmark_id
                .and_then(|id| self.bridge.store.get_bookmark(id).ok().flatten());
            let detail = retry_detail(&record, profile.as_ref());
            let (title, action) = if profile.is_some() {
                (
                    tf!(
                        "原连接已断开，重新连接后核对任务？",
                        "Reconnect and review this transfer?"
                    ),
                    tf!("重连并重试…", "Reconnect and Retry…"),
                )
            } else {
                (
                    tf!(
                        "请选择连接，认证后再次核对目标。",
                        "Choose a connection and verify the destination after signing in."
                    ),
                    tf!("重新选择连接…", "Choose Connection…"),
                )
            };
            let answer = window.prompt(
                gpui::PromptLevel::Warning,
                &title,
                Some(&detail),
                &[
                    gpui::PromptButton::cancel(tr("取消")),
                    gpui::PromptButton::new(action),
                ],
                cx,
            );
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(1) {
                    let _ = this.update(cx, |_, cx| cx.emit(ReconnectTransfer { record, profile }));
                }
            })
            .detach();
            return;
        };
        let Some(profile) = connection.active_profile() else {
            return;
        };
        let detail = retry_detail(&record, Some(&profile));
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tf!("重试传输？", "Retry transfer?"),
            Some(&detail),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new(tf!("重试", "Retry")),
            ],
            cx,
        );
        let job = record.id;
        self.retrying.insert(job);
        self.retry_message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = if answer.await == Ok(1) {
                let rt = connection.rt.clone();
                Some(
                    rt.spawn(async move { connection.retry_file(record, profile.id).await })
                        .await,
                )
            } else {
                None
            };
            let _ = this.update(cx, |s, cx| {
                s.retrying.remove(&job);
                s.retry_message = match result {
                    Some(Ok(Ok(()))) => Some(tf!("重试成功", "Retry completed")),
                    Some(Ok(Err(e))) => Some(e.to_string()),
                    Some(Err(e)) => Some(e.to_string()),
                    None => None,
                };
                s.sample();
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel(&self, id: TransferId, w: &mut Window, cx: &mut Context<Self>) {
        let Some((source, rec, _)) = self
            .rows
            .iter()
            .find(|(_, r, _)| r.id == id && active(r.state))
        else {
            return;
        };
        let detail = format!(
            "{source}  {}\n{}",
            rec.remote_path,
            rec.local_path.display()
        );
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            &tf!("取消这项传输？", "Cancel this transfer?"),
            Some(&detail),
            &[
                gpui::PromptButton::cancel(tf!("继续传输", "Keep Transferring")),
                gpui::PromptButton::new(tf!("停止传输", "Stop Transfer")),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, |s, cx| {
                    s.bridge.manager.cancel(id);
                    s.sample();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pause(&mut self, id: TransferId, paused: bool, cx: &mut Context<Self>) {
        self.bridge.manager.pause(id, paused);
        self.sample();
        cx.notify();
    }

    fn dismiss_record(&mut self, id: TransferId, cx: &mut Context<Self>) {
        match self.bridge.manager.retire_interrupted(id) {
            Ok(()) => self.sample(),
            Err(error) => self.retry_message = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(crate) fn run_command(
        &mut self,
        cmd: TransferCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use TransferCommand::*;
        if !self.focus.is_focused(w) {
            return;
        }
        let row = self
            .rows
            .iter()
            .position(|(_, r, _)| Some(r.id) == self.selected);
        match cmd {
            Tasks | Mounts => {
                self.collapsed = false;
                self.mounts_view = cmd == Mounts;
            }
            Collapse => self.collapsed = !self.collapsed,
            Previous | Next => {
                self.collapsed = false;
                if self.mounts_view {
                    let mut offset = self.mount_scroll.offset();
                    offset.y += px(if cmd == Previous { 36. } else { -36. });
                    self.mount_scroll.set_offset(offset);
                } else if let Some(index) = row {
                    let next = if cmd == Previous {
                        index.saturating_sub(1)
                    } else {
                        (index + 1).min(self.rows.len() - 1)
                    };
                    self.selected = Some(self.rows[next].1.id);
                    self.scroll.scroll_to_item(next);
                }
            }
            _ if self.mounts_view || self.collapsed => return,
            _ => {
                let Some(index) = row else { return };
                let (_, r, snap) = &self.rows[index];
                if !cmd.available(r.direction, r.state, self.retrying.contains(&r.id)) {
                    return;
                }
                match cmd {
                    Pause => self.pause(r.id, !snap.paused, cx),
                    Cancel => self.cancel(r.id, w, cx),
                    Reveal => cx.reveal_path(&r.local_path),
                    Retry => self.retry(r.clone(), w, cx),
                    Dismiss => self.dismiss_record(r.id, cx),
                    _ => return,
                }
            }
        }
        cx.notify();
    }

    fn handle_key(&mut self, event: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        use TransferCommand::*;
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return;
        }
        let cmd = match ks.key.as_str() {
            "escape" => {
                cx.emit(HideActivity);
                None
            }
            "tab" if self.mounts_view => Some(Tasks),
            "tab" | "right" => Some(Mounts),
            "left" => Some(Tasks),
            "up" => Some(Previous),
            "down" => Some(Next),
            "enter" | "space" if self.collapsed => Some(Collapse),
            "space" => Some(Pause),
            "backspace" | "delete" => Some(Cancel),
            "enter" => self
                .rows
                .iter()
                .find(|(_, r, _)| Some(r.id) == self.selected)
                .map(|(_, r, _)| {
                    if r.state == TransferState::Completed {
                        Reveal
                    } else {
                        Retry
                    }
                }),
            _ => return,
        };
        if let Some(cmd) = cmd
            && (!event.is_held || matches!(cmd, Previous | Next))
        {
            self.run_command(cmd, w, cx);
        }
        w.prevent_default();
        cx.stop_propagation();
    }

    fn transfer_row(
        &self,
        (source, rec, snap): &Row,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = rec.id;
        let (status, color) = match rec.state {
            TransferState::Completed => (tr("已完成"), theme::accent_green()),
            TransferState::Running => (tr("传输中"), theme::accent_cyan()),
            TransferState::Failed => (tr("失败"), theme::accent_red()),
            TransferState::Cancelled => (tr("已取消"), theme::text_secondary()),
            TransferState::Queued => (tr("等待中"), theme::text_secondary()),
            TransferState::Paused => (tr("已暂停"), theme::accent_amber()),
        };
        let (direction, route, icon) = match rec.direction {
            TransferDirection::Upload | TransferDirection::UploadDirectory => (
                tr("↑ 上传"),
                tf!("本机 → {source}", "Local → {source}"),
                Icon::Upload,
            ),
            TransferDirection::Download | TransferDirection::DownloadDirectory => (
                tr("↓ 下载"),
                tf!("{source} → 本机", "{source} → Local"),
                Icon::Download,
            ),
            TransferDirection::ServerCopy => (tr("复制"), source.to_string(), Icon::Transfer),
            TransferDirection::Sync => (tr("同步"), source.to_string(), Icon::Transfer),
        };
        let icon = match rec.state {
            TransferState::Completed => Icon::Check,
            TransferState::Failed => Icon::Warning,
            TransferState::Cancelled => Icon::Close,
            TransferState::Paused => Icon::Pause,
            _ => icon,
        };
        let fraction = progress(rec.direction, rec.state, *snap);
        let badge = match (rec.state, fraction.map(|f| (f * 100.).floor() as u32)) {
            (TransferState::Running, Some(pct)) => format!("{pct}%"),
            (TransferState::Paused, Some(pct)) => format!("{status} {pct}%"),
            _ => status.to_string(),
        };
        let bytes = theme::format_bytes(snap.bytes_transferred);
        let size = if rec.direction.is_directory() {
            tf!(
                "已处理 {} 个文件 · {bytes}",
                "{} files processed · {bytes}",
                snap.files_completed
            )
        } else if fraction.is_some() {
            format!("{bytes} / {}", theme::format_bytes(snap.total_bytes))
        } else {
            bytes
        };
        let transfer = if rec.state == TransferState::Running && !rec.direction.is_directory() {
            let speed = self.speeds.get(&id).copied().unwrap_or_default();
            let eta = if speed > 0. && snap.total_bytes > snap.bytes_transferred {
                let secs =
                    ((snap.total_bytes - snap.bytes_transferred) as f64 / speed).ceil() as u64;
                format!(" · {}:{:02}", secs / 60, secs % 60)
            } else {
                String::new()
            };
            format!("{}{eta}", theme::format_speed(speed))
        } else {
            size.clone()
        };
        let title = rec
            .remote_path
            .file_name()
            .unwrap_or(rec.remote_path.as_str())
            .to_owned();
        let detail = format!(
            "{direction} · {status} · {size}\n{source}  {}\n{}",
            rec.remote_path,
            rec.local_path.display()
        );
        let selected = self.selected == Some(id);
        let action = |name: &'static str, label: String, icon: Icon| {
            div()
                .id(SharedString::from(format!("{name}-{id}")))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .tooltip(crate::terminal::hint(label))
                .flex_none()
                .size(px(24.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|d| d.bg(theme::bg_active()))
                .child(icon.view(15.).text_color(theme::text_primary()))
        };
        div()
            .id(SharedString::from(format!("transfer-{id}")))
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!("{title} · {detail}"))
            .aria_selected(selected)
            .flex_none()
            .py(px(6.))
            .px(px(6.))
            .rounded(px(6.))
            .when(selected && focused, |d| d.bg(theme::bg_selected()))
            .when(!selected || !focused, |d| {
                d.hover(|s| s.bg(theme::bg_hover()))
            })
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(12.))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |s, _, w, cx| {
                    s.selected = Some(id);
                    w.focus(&s.focus, cx);
                    cx.notify();
                }),
            )
            .child(icon.view(16.).flex_none().text_color(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(SharedString::from(format!("transfer-name-{id}")))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .tooltip(crate::terminal::hint(detail))
                                    .child(title.clone()),
                            )
                            .child(div().flex_none().text_color(color).child(badge)),
                    )
                    .when_some(fraction, |d, value| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("transfer-progress-{id}")))
                                .role(gpui::Role::ProgressIndicator)
                                .aria_label(title)
                                .aria_min_numeric_value(0.)
                                .aria_max_numeric_value(100.)
                                .aria_numeric_value(value * 100.)
                                .h(px(4.))
                                .rounded_full()
                                .bg(theme::border())
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(value as f32))
                                        .rounded_full()
                                        .bg(color),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(theme::text_secondary())
                            .text_size(px(11.5))
                            .child(div().flex_1().min_w_0().truncate().child(route))
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(theme::mono_font())
                                    .child(transfer),
                            ),
                    )
                    .when_some(rec.error.clone(), |d, msg| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("error-{id}")))
                                .truncate()
                                .tooltip(crate::terminal::hint(msg.clone()))
                                .text_color(color)
                                .child(msg),
                        )
                    }),
            )
            .when(
                matches!(rec.state, TransferState::Failed | TransferState::Cancelled)
                    && !self.retrying.contains(&id),
                |d| {
                    let record = rec.clone();
                    d.child(tiny_btn(
                        SharedString::from(format!("retry-{id}")),
                        tf!("重试…", "Retry…"),
                        cx.listener(move |s, _, w, cx| s.retry(record.clone(), w, cx)),
                    ))
                },
            )
            .when(
                rec.state == TransferState::Failed && !self.retrying.contains(&id),
                |d| {
                    d.child(
                        action("dismiss", tf!("移除记录", "Dismiss record"), Icon::Close)
                            .on_click(cx.listener(move |s, _, _, cx| s.dismiss_record(id, cx))),
                    )
                },
            )
            .when(
                rec.direction.is_download() && rec.state == TransferState::Completed,
                |d| {
                    let path = rec.local_path.clone();
                    d.child(
                        action(
                            "reveal",
                            tf!("在 Finder 中显示", "Show in Finder"),
                            Icon::Folder,
                        )
                        .on_click(move |_, _, cx| cx.reveal_path(&path)),
                    )
                },
            )
            .when(pausable(rec.direction, rec.state), |d| {
                let paused = snap.paused;
                let (label, icon) = if paused {
                    (tr("继续"), Icon::Play)
                } else {
                    (tr("暂停"), Icon::Pause)
                };
                d.child(
                    action("pause", label.to_owned(), icon)
                        .on_click(cx.listener(move |s, _, _, cx| s.pause(id, !paused, cx))),
                )
            })
            .when(active(rec.state), |d| {
                d.child(
                    action("cancel", tf!("取消传输…", "Cancel transfer…"), Icon::Close)
                        .on_click(cx.listener(move |s, _, w, cx| s.cancel(id, w, cx))),
                )
            })
    }

    fn mount_activity(mounts: Vec<crate::bridge::MountedFolderInfo>) -> impl IntoElement + use<> {
        let mut logs: Vec<_> = mounts.into_iter().flat_map(|m| m.recent_events).collect();
        logs.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
        div().flex_none().flex().flex_col().gap(px(6.)).children(
            logs.into_iter().take(40).enumerate().map(|(i, log)| {
                let ts = log.timestamp.format("%H:%M:%S").to_string();
                let (tag, color, desc) = match log.event {
                    VfsEvent::Mounted {
                        remote_root,
                        mount_point,
                    } => (
                        "MOUNT",
                        theme::accent_green(),
                        format!("{remote_root} -> {mount_point}"),
                    ),
                    VfsEvent::Unmounted { remote_root } => {
                        ("UMOUNT", theme::text_muted(), format!("{remote_root}"))
                    }
                    VfsEvent::DirListed {
                        remote_dir,
                        entries,
                    } => (
                        "LIST",
                        theme::text_secondary(),
                        tf!(
                            "{remote_dir} ({entries} 项元数据，0 文件下载)",
                            "{remote_dir} ({entries} entries, 0 files downloaded)"
                        ),
                    ),
                    VfsEvent::FileHydrating { remote_path, size } => (
                        "FETCHING",
                        theme::accent_amber(),
                        format!("{remote_path} ({})", theme::format_bytes(size)),
                    ),
                    VfsEvent::FileHydrated { remote_path, bytes } => (
                        tr("按需下载"),
                        theme::accent_blue(),
                        format!("{remote_path} ({})", theme::format_bytes(bytes)),
                    ),
                    VfsEvent::FileDirty { remote_path } => (
                        tr("待回传"),
                        theme::accent_amber(),
                        format!("{remote_path}"),
                    ),
                    VfsEvent::FileUploaded { remote_path, bytes } => (
                        tr("自动回传"),
                        theme::accent_green(),
                        format!("{remote_path} ({})", theme::format_bytes(bytes)),
                    ),
                    VfsEvent::FileUploadError { remote_path, error } => (
                        tr("回传失败"),
                        theme::accent_red(),
                        format!("{remote_path}: {error}"),
                    ),
                };
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .child(div().flex_none().text_color(theme::text_muted()).child(ts))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(color)
                            .child(tag),
                    )
                    .child(
                        div()
                            .id(("mount-log", i))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .tooltip(crate::terminal::hint(desc.clone()))
                            .text_color(theme::text_primary())
                            .child(desc),
                    )
            }),
        )
    }
}

fn counted(label: String, count: usize) -> String {
    if count == 0 {
        label
    } else {
        format!("{label}  {count}")
    }
}

// Leave room for the title bar, status bar, panel header and optional rows
// so the collapse and hide buttons remain reachable in short windows.
fn list_height(viewport: gpui::Pixels, message: bool, rate: bool) -> gpui::Pixels {
    let reserved = 128. + if message { 66. } else { 0. } + if rate { 28. } else { 0. };
    (viewport - px(reserved)).clamp(px(42.), px(256.))
}

impl Render for Activity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.rows.iter().filter(|(_, r, _)| active(r.state)).count();
        let focused = self.focus.is_focused(window) && window.is_window_active();
        let mounts = self.bridge.mounted_folders_snapshot();
        let mounts_empty = mounts.iter().all(|m| m.recent_events.is_empty());
        let empty = if self.mounts_view {
            mounts_empty
        } else {
            self.rows.is_empty()
        };
        // Keep both tabs at the same horizontal position when switching views.
        let compact = self.collapsed || (mounts_empty && self.rows.is_empty());
        let rate = self.history.last().copied().unwrap_or_default();
        let show_rate = running > 0 && !self.mounts_view;
        let message = self.retry_message.clone().filter(|_| !self.mounts_view);
        let height = list_height(window.viewport_size().height, message.is_some(), show_rate);
        let title = tr("传输进度");
        let mut tabs = div()
            .id("activity-tabs")
            .role(gpui::Role::TabList)
            .flex()
            .items_center()
            .gap(px(2.));
        for (mount, id, label) in [
            (
                false,
                "tab-xfer",
                counted(tf!("传输", "Transfers"), running),
            ),
            (
                true,
                "tab-vfs",
                counted(tf!("挂载", "Mounts"), mounts.len()),
            ),
        ] {
            let selected = self.mounts_view == mount;
            tabs = tabs.child(
                div()
                    .id(id)
                    .role(gpui::Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(selected)
                    .h(px(26.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .text_color(theme::text_secondary())
                    .when(selected, |s| {
                        s.bg(if focused {
                            theme::bg_selected()
                        } else {
                            theme::bg_active().into()
                        })
                        .text_color(theme::text_primary())
                        .font_weight(gpui::FontWeight::MEDIUM)
                    })
                    .when(!selected, |s| {
                        s.cursor_pointer().hover(|s| s.bg(theme::bg_hover()))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.mounts_view = mount;
                        w.focus(&s.focus, cx);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let (collapse, chevron) = if self.collapsed {
            (tr("展开"), Icon::ChevronUp)
        } else {
            (tr("收起"), Icon::ChevronDown)
        };
        let pause_hint = tf!(
            "↑↓ 选择   空格 暂停或继续   ⌫ 取消",
            "↑↓ Select   Space Pause or resume   ⌫ Cancel"
        );
        let panel = div()
            .id("activity")
            .role(gpui::Role::Group)
            .aria_label(title)
            .aria_description(pause_hint.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::handle_key))
            .absolute()
            .right(px(12.))
            .bottom(px(34.))
            .occlude()
            .w(px(if compact { 304. } else { 372. }))
            .max_w(gpui::relative(0.94))
            .rounded(px(9.))
            .border_1()
            .border_color(theme::border())
            .shadow_md()
            .bg(theme::bg_surface())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .h(px(38.))
                    .flex_none()
                    .px(px(8.))
                    .bg(theme::bg_sidebar())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(!self.collapsed, |d| d.child(tabs))
                    .when(self.collapsed, |d| {
                        d.child(
                            div()
                                .pl(px(6.))
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(counted(title.to_string(), running)),
                        )
                    })
                    .child(div().flex_1())
                    .when(self.collapsed && show_rate && rate > 0., |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(theme::text_secondary())
                                .font_family(theme::mono_font())
                                .text_size(px(12.))
                                .child(theme::format_speed(rate)),
                        )
                    })
                    .child(
                        div()
                            .id("collapse")
                            .role(gpui::Role::Button)
                            .aria_label(collapse)
                            .aria_expanded(!self.collapsed)
                            .tooltip(crate::terminal::hint(collapse))
                            .size(px(24.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::bg_hover()))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.collapsed = !s.collapsed;
                                cx.notify();
                            }))
                            .child(chevron.view(14.)),
                    )
                    .child(
                        div()
                            .id("hide-activity")
                            .role(gpui::Role::Button)
                            .aria_label(tr("隐藏"))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::accent_cyan())
                            .h(px(25.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .hover(|s| s.bg(theme::bg_selected()))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(HideActivity)))
                            .child(tr("隐藏")),
                    ),
            );
        if self.collapsed {
            return panel;
        }
        panel
            .when_some(message, |d, message| {
                d.child(
                    div()
                        .id("retry-message")
                        .mx(px(14.))
                        .mb(px(6.))
                        .role(gpui::Role::Status)
                        .aria_label(message.clone())
                        .max_h(px(60.))
                        .overflow_y_scroll()
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(message),
                )
            })
            .child(
                div()
                    .id(if self.mounts_view {
                        "mount-activity"
                    } else {
                        "transfer-activity"
                    })
                    .role(if self.mounts_view {
                        gpui::Role::Log
                    } else {
                        gpui::Role::ListBox
                    })
                    .max_h(height)
                    .min_h(px(if empty { 42. } else { 36. }))
                    .overflow_y_scroll()
                    .track_scroll(if self.mounts_view {
                        &self.mount_scroll
                    } else {
                        &self.scroll
                    })
                    .mx(px(8.))
                    .mb(px(6.))
                    .flex()
                    .flex_col()
                    .when(empty, |d| {
                        d.child(
                            div()
                                .h(px(42.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_secondary())
                                .text_size(px(13.))
                                .child(if self.mounts_view {
                                    tf!("暂无挂载动态", "No mount activity")
                                } else {
                                    tf!("暂无传输任务", "No transfers")
                                }),
                        )
                    })
                    .when(!self.mounts_view, |el| {
                        el.children(
                            self.rows
                                .iter()
                                .map(|row| self.transfer_row(row, focused, cx)),
                        )
                    })
                    .when(self.mounts_view && !empty, |el| {
                        el.p(px(6.)).child(Self::mount_activity(mounts))
                    }),
            )
            .when(show_rate, |d| {
                d.child(
                    div()
                        .id("activity-rate")
                        .tooltip(crate::terminal::hint(pause_hint))
                        .h(px(28.))
                        .border_t_1()
                        .border_color(theme::border())
                        .flex_none()
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(div().font_family(theme::mono_font()).child(tf!(
                            "总速率   {}",
                            "Total   {}",
                            theme::format_speed(rate)
                        )))
                        .child(speed_sparkline(self.history.clone())),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_scrolls_instead_of_losing_its_controls_in_short_windows() {
        assert_eq!(list_height(px(820.), true, true), px(256.));
        let normal = list_height(px(350.), false, false);
        let with_rate = list_height(px(350.), false, true);
        let with_message = list_height(px(350.), true, true);
        assert!(normal > with_rate && with_rate > with_message);
        assert_eq!(list_height(px(190.), true, true), px(42.));
    }
    #[test]
    fn transfer_commands_require_compatible_job_state_and_direction() {
        use TransferCommand::*;
        use TransferDirection::*;
        use TransferState::*;
        assert!(Pause.available(Download, Running, false));
        assert!(Pause.available(Upload, Paused, false));
        assert!(!Pause.available(DownloadDirectory, Running, false));
        assert!(Cancel.available(Upload, Queued, false));
        assert!(!Cancel.available(Download, Completed, false));
        assert!(Retry.available(Upload, Failed, false));
        assert!(Retry.available(Upload, Cancelled, false));
        assert!(!Retry.available(Upload, Failed, true));
        assert!(Dismiss.available(Download, Failed, false));
        assert!(!Dismiss.available(Download, Cancelled, false));
        assert!(!Dismiss.available(Upload, Failed, true));
        assert!(Reveal.available(Download, Completed, false));
        assert!(!Reveal.available(Upload, Completed, false));
        assert!(!Reveal.available(Download, Running, false));
    }

    #[test]
    fn idle_tabs_hide_zero_counts() {
        assert_eq!(counted("传输".into(), 0), "传输");
        assert_eq!(counted("Transfers".into(), 12), "Transfers  12");
    }

    #[test]
    fn percentages_only_apply_to_active_files_with_a_total() {
        use TransferDirection::{Download, UploadDirectory};
        use TransferState::{Completed, Failed, Paused, Running};
        let metrics = core_proto::TransferMetrics::new(40);
        metrics.set_bytes_transferred(25);
        let snapshot = metrics.snapshot();
        assert_eq!(progress(Download, Running, snapshot), Some(0.625));
        assert_eq!(progress(Download, Paused, snapshot), Some(0.625));
        assert_eq!(progress(UploadDirectory, Running, snapshot), None);
        assert_eq!(
            progress(
                Download,
                Running,
                TransferSnapshot {
                    total_bytes: 0,
                    ..snapshot
                }
            ),
            None
        );
        assert_eq!(progress(Download, Completed, snapshot), None);
        assert_eq!(progress(Download, Failed, snapshot), None);
    }
}
