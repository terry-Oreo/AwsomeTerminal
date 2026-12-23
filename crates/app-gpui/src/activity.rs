use crate::i18n::tr;
use crate::{
    app::{tab_btn, tiny_btn},
    bridge::BackendBridge,
    icons::Icon,
    sparkline::speed_sparkline,
    theme,
};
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

type Row = (Arc<str>, TransferRecord, TransferSnapshot);

pub struct Activity {
    rows: Vec<Row>,
    recovered: Vec<Row>,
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
        // The panel can reopen mid-transfer. Never treat a live job as interrupted.
        let recovered = bridge
            .store
            .list_transfers(true)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|mut record| {
                if bridge.manager.snapshot(record.id).is_some() {
                    return None;
                }
                let id = record.bookmark_id?;
                let profile = bridge.store.get_bookmark(id).ok()??;
                record.state = TransferState::Failed;
                let metrics = core_proto::TransferMetrics::new(record.total_bytes);
                metrics.set_bytes_transferred(record.transferred_bytes);
                Some((Arc::from(profile.nickname), record, metrics.snapshot()))
            })
            .collect();
        let mut panel = Self {
            recovered,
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
        panel
    }

    fn sample(&mut self) {
        self.rows = self.bridge.manager.activity(40);
        self.recovered
            .retain(|(_, r, _)| self.bridge.manager.snapshot(r.id).is_none());
        self.rows.extend(self.recovered.iter().cloned());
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
        let Some(id) = record.bookmark_id else { return };
        let Some(connection) = self.bridge.retry_connection(id) else {
            self.retry_message = Some(tf!(
                "请先重新打开原连接的书签，再重试。",
                "Reconnect using the original bookmark first."
            ));
            cx.notify();
            return;
        };
        let Some(profile) = connection.active_profile() else {
            return;
        };
        let host = format!(
            "{}:{}  {}",
            profile.host,
            profile.effective_port(),
            if profile.is_s3() {
                profile.s3_options().bucket.unwrap_or_default()
            } else {
                profile.username.unwrap_or_default()
            }
        );
        let arrow = if record.direction.is_download() {
            "←"
        } else {
            "→"
        };
        let note = if record.direction.is_directory() {
            tf!(
                "重新扫描整个目录，包含新文件和未扫描的子目录。遇到重名文件时会询问。",
                "Rescan the entire folder, including new files and unvisited subfolders. Ask before replacing files."
            )
        } else {
            tf!(
                "续传会校验已有部分，无法续传时将从头覆盖。",
                "Resume checks existing data and may replace the destination."
            )
        };
        let detail = format!(
            "{} {arrow} {host}  {}\n{note}",
            record.local_path.display(),
            record.remote_path
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tf!("重试传输？", "Retry transfer?"),
            Some(&detail),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new(tr("继续")),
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
                    rt.spawn(async move { connection.retry_file(record).await })
                        .await,
                )
            } else {
                None
            };
            let _ = this.update(cx, |s, cx| {
                s.retrying.remove(&job);
                s.retry_message = match result {
                    Some(Ok(Ok(()))) => {
                        s.recovered.retain(|(_, r, _)| r.id != job);
                        Some(tf!("重试成功", "Retry completed"))
                    }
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

    fn transfer_row(
        &self,
        (source, rec, snap): Row,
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
        let speed = self.speeds.get(&id).copied().unwrap_or_default();
        let eta = if speed > 0. && snap.total_bytes > snap.bytes_transferred {
            let secs = ((snap.total_bytes - snap.bytes_transferred) as f64 / speed).ceil() as u64;
            format!(" · {}:{:02}", secs / 60, secs % 60)
        } else {
            String::new()
        };
        let upload_folder = tf!("↑ 上传目录", "↑ Upload folder");
        let download_folder = tf!("↓ 下载目录", "↓ Download folder");
        let direction = match rec.direction {
            TransferDirection::UploadDirectory => upload_folder.as_str(),
            TransferDirection::DownloadDirectory => download_folder.as_str(),
            TransferDirection::Upload => tr("↑ 上传"),
            TransferDirection::Download => tr("↓ 下载"),
            TransferDirection::ServerCopy => tr("复制"),
            TransferDirection::Sync => tr("同步"),
        };
        let fraction = snap.progress_fraction();
        let pct = (fraction * 100.).floor() as u32;
        let progress = if rec.direction.is_directory() {
            tf!(
                "已处理 {} 个文件 · {}",
                "{} files processed · {}",
                snap.files_completed,
                theme::format_bytes(snap.bytes_transferred)
            )
        } else if rec.state == TransferState::Completed || snap.total_bytes == 0 {
            theme::format_bytes(snap.bytes_transferred)
        } else {
            format!(
                "{} / {}   {pct}%",
                theme::format_bytes(snap.bytes_transferred),
                theme::format_bytes(snap.total_bytes)
            )
        };
        let title = rec
            .remote_path
            .file_name()
            .unwrap_or(rec.remote_path.as_str())
            .to_owned();
        let location = format!("{source}   {}", rec.remote_path);
        div()
            .flex_none()
            .py(px(10.))
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme::text_secondary())
                            .child(direction.to_string()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("transfer-{id}")))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .tooltip(crate::terminal::hint(location.clone()))
                            .child(title),
                    )
                    .child(div().flex_none().text_color(color).child(status))
                    .when(
                        matches!(rec.state, TransferState::Failed | TransferState::Cancelled)
                            && rec.bookmark_id.is_some()
                            && !self.retrying.contains(&id),
                        |d| {
                            let record = rec.clone();
                            d.child(tiny_btn(
                                SharedString::from(format!("retry-{id}")),
                                tf!("重试", "Retry"),
                                cx.listener(move |s, _, w, cx| s.retry(record.clone(), w, cx)),
                            ))
                        },
                    )
                    .when(
                        rec.state == TransferState::Failed && !self.retrying.contains(&id),
                        |d| {
                            d.child(tiny_btn(
                                SharedString::from(format!("dismiss-{id}")),
                                tf!("移除", "Dismiss"),
                                cx.listener(move |s, _, _, cx| {
                                    match s.bridge.manager.retire_interrupted(id) {
                                        Ok(()) => {
                                            s.recovered.retain(|(_, r, _)| r.id != id);
                                            s.sample();
                                        }
                                        Err(error) => s.retry_message = Some(error.to_string()),
                                    }
                                    cx.notify();
                                }),
                            ))
                        },
                    )
                    .when(
                        rec.direction.is_download() && rec.state == TransferState::Completed,
                        |d| {
                            let path = rec.local_path.clone();
                            d.child(tiny_btn(
                                SharedString::from(format!("reveal-{id}")),
                                "Finder",
                                move |_, _, cx| cx.reveal_path(&path),
                            ))
                        },
                    )
                    .when(
                        !rec.direction.is_directory()
                            && matches!(rec.state, TransferState::Running | TransferState::Paused),
                        |d| {
                            d.child(tiny_btn(
                                SharedString::from(format!("pause-{id}")),
                                if snap.paused {
                                    tr("继续")
                                } else {
                                    tr("暂停")
                                },
                                cx.listener(move |s, _, _, cx| {
                                    s.bridge.manager.pause(id, !snap.paused);
                                    s.sample();
                                    cx.notify()
                                }),
                            ))
                        },
                    )
                    .when(
                        matches!(
                            rec.state,
                            TransferState::Running | TransferState::Queued | TransferState::Paused
                        ),
                        |d| {
                            d.child(tiny_btn(
                                SharedString::from(format!("cancel-{id}")),
                                tr("取消"),
                                cx.listener(move |s, _, _, cx| {
                                    s.bridge.manager.cancel(id);
                                    cx.notify()
                                }),
                            ))
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_color(theme::text_secondary())
                    .child(div().flex_1().min_w_0().truncate().child(location))
                    .child(div().flex_none().child(progress))
                    .when(
                        rec.state == TransferState::Running && !rec.direction.is_directory(),
                        |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .child(format!("{}{eta}", theme::format_speed(speed))),
                            )
                        },
                    ),
            )
            .when(
                !rec.direction.is_directory()
                    && snap.total_bytes > 0
                    && matches!(rec.state, TransferState::Running | TransferState::Paused),
                |d| {
                    d.child(
                        div().h(px(4.)).rounded(px(2.)).bg(theme::border()).child(
                            div()
                                .h_full()
                                .w(gpui::relative(fraction as f32))
                                .rounded(px(2.))
                                .bg(color),
                        ),
                    )
                },
            )
            .when_some(rec.error, |d, msg| {
                d.child(
                    div()
                        .id(SharedString::from(format!("error-{id}")))
                        .truncate()
                        .tooltip(crate::terminal::hint(msg.clone()))
                        .text_color(color)
                        .child(msg),
                )
            })
    }

    fn mount_activity(&self) -> impl IntoElement + use<> {
        let mounts = self.bridge.mounted_folders_snapshot();
        let mut logs = Vec::new();
        for m in mounts {
            for log in m.recent_events {
                logs.push(log);
            }
        }
        logs.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(logs.is_empty(), |e| {
                e.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(tr(
                            "尚无按需下载/回传记录。挂载目录后，仅在打开具体文件时触发按需下载。",
                        )),
                )
            })
            .children(logs.into_iter().take(40).map(|log| {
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
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .child(div().text_color(theme::text_muted()).child(ts))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(color)
                            .child(tag),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme::text_primary())
                            .child(desc),
                    )
            }))
    }
}

impl Render for Activity {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.samples.len()
            + self
                .rows
                .iter()
                .filter(|(_, r, _)| r.state == TransferState::Paused)
                .count();
        div()
            .id("activity")
            .absolute()
            .right(px(14.))
            .bottom(px(36.))
            .occlude()
            .w(px(520.))
            .max_w(gpui::relative(0.94))
            .rounded(px(14.))
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .bg(theme::bg_surface())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(44.))
                    .border_b_1()
                    .border_color(theme::border())
                    .flex_none()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(Icon::Transfer.view(17.).text_color(theme::accent_cyan()))
                    .child(tab_btn(
                        "tab-xfer",
                        tf!("传输队列 ({running})", "Transfers ({running})"),
                        !self.mounts_view,
                        cx.listener(|s, _, _, cx| {
                            s.mounts_view = false;
                            cx.notify()
                        }),
                    ))
                    .child(tab_btn(
                        "tab-vfs",
                        tf!(
                            "挂载动态 ({})",
                            "Mounts ({})",
                            self.bridge.mounted_folders_snapshot().len()
                        ),
                        self.mounts_view,
                        cx.listener(|s, _, _, cx| {
                            s.mounts_view = true;
                            cx.notify()
                        }),
                    ))
                    .child(div().flex_1())
                    .child(tiny_btn(
                        "collapse",
                        if self.collapsed {
                            tr("展开")
                        } else {
                            tr("收起")
                        },
                        cx.listener(|s, _, _, cx| {
                            s.collapsed = !s.collapsed;
                            cx.notify()
                        }),
                    ))
                    .child(tiny_btn(
                        "hide-activity",
                        tr("隐藏"),
                        cx.listener(|_, _, _, cx| cx.emit(HideActivity)),
                    )),
            )
            .when_some(self.retry_message.clone(), |d, message| {
                d.child(
                    div()
                        .px(px(10.))
                        .text_size(px(12.))
                        .text_color(theme::accent_amber())
                        .child(message),
                )
            })
            .when(!self.collapsed, |d| {
                d.child(
                    div()
                        .id("activity-list")
                        .h(px(if self.rows.is_empty() && !self.mounts_view {
                            122.
                        } else {
                            206.
                        }))
                        .bg(theme::bg_sidebar())
                        .when(self.mounts_view, |d| d.py(px(12.)))
                        .overflow_y_scroll()
                        .px(px(14.))
                        .flex()
                        .flex_col()
                        .when(!self.mounts_view, |el| {
                            el.when(self.rows.is_empty(), |d| {
                                d.child(
                                    div()
                                        .size_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(10.))
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::Transfer
                                                .view(24.)
                                                .text_color(theme::text_muted()),
                                        )
                                        .text_color(theme::text_secondary())
                                        .text_size(px(13.))
                                        .child(tr("所有标签的上传和下载会显示在这里")),
                                )
                            })
                            .children(
                                self.rows
                                    .iter()
                                    .cloned()
                                    .map(|row| self.transfer_row(row, cx)),
                            )
                        })
                        .when(self.mounts_view, |el| el.child(self.mount_activity())),
                )
            })
            .when(
                !self.collapsed && !self.rows.is_empty() && !self.mounts_view,
                |d| {
                    d.child(
                        div()
                            .h(px(36.))
                            .border_t_1()
                            .border_color(theme::border())
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(12.))
                            .text_color(theme::text_secondary())
                            .child(div().font_family(theme::mono_font()).child(tf!(
                                "总速率   {}",
                                "Total   {}",
                                theme::format_speed(*self.history.last().unwrap())
                            )))
                            .child(speed_sparkline(self.history.clone())),
                    )
                },
            )
    }
}
