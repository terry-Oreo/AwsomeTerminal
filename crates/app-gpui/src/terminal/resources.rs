//! Sample visible machines off the UI thread. Never use shell output as an SSH destination.
use super::*;
use status::Probe;
#[cfg(unix)]
use std::process::Stdio;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::OnceLock,
    time::{Duration, Instant},
};
#[cfg(unix)]
use tokio::{io::AsyncReadExt, process::Command};
use uuid::Uuid;

#[cfg(windows)]
mod windows;
#[cfg(unix)]
const PROBE: &str = include_str!("probe.sh");
const PERIOD: Duration = Duration::from_secs(3);
const POINTS: usize = 40;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Target {
    Local,
    Ssh { session: Uuid, remote: Uuid },
}

impl Pane {
    fn target(&self) -> Target {
        match self.active_remote() {
            Some(r) => Target::Ssh {
                session: self.session.id,
                remote: r.id,
            },
            None => Target::Local,
        }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    busy: f64,
    total: f64,
    ram: f64,
    swap: f64,
    rx: f64,
    tx: f64,
    disk: Option<Disk>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Disk {
    total: u64,
    available: u64,
}

impl Disk {
    #[cfg(any(unix, test))]
    fn parse(total: &str, available: &str) -> Option<Self> {
        let total = total.parse().ok()?;
        let available = available.parse().ok()?;
        (total > 0 && available <= total).then_some(Self { total, available })
    }

    fn percentage(self) -> f64 {
        100. * self.used() as f64 / self.total as f64
    }

    fn detail(self) -> String {
        tf!(
            "系统盘   已用 {}   可用 {}   共 {}",
            "System disk   Used {}   Available {}   Total {}",
            theme::format_bytes(self.used()),
            theme::format_bytes(self.available),
            theme::format_bytes(self.total)
        )
    }

    fn used(self) -> u64 {
        self.total - self.available
    }
}

impl Sample {
    #[cfg(any(unix, test))]
    fn parse(output: &str) -> Option<Self> {
        let mut fields = output
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("oreo "))?
            .split_whitespace();
        let mut next = || {
            fields
                .next()?
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0. && *v < 1e21)
        };
        let (busy, total, used, mem, swap, capacity, rx, tx) = (
            next()?,
            next()?,
            next()?,
            next()?,
            next()?,
            next()?,
            next()?,
            next()?,
        );
        let disk = fields
            .next()
            .zip(fields.next())
            .and_then(|(total, free)| Disk::parse(total, free));
        if fields.next().is_some()
            || mem == 0.
            || used > mem
            || swap > capacity
            || busy > if total == 0. { 100. } else { total }
        {
            return None;
        }
        Some(Self {
            at: Instant::now(),
            busy,
            total,
            ram: 100. * used / mem,
            swap: if capacity == 0. {
                0.
            } else {
                100. * swap / capacity
            },
            rx,
            tx,
            disk,
        })
    }

    fn rates(self, last: Self) -> [f64; 5] {
        let secs = self.at.duration_since(last.at).as_secs_f64().max(0.001);
        let cpu = if self.total == 0. {
            self.busy
        } else {
            100. * (self.busy - last.busy) / (self.total - last.total).max(1.)
        };
        [
            cpu.clamp(0., 100.),
            self.ram,
            self.swap,
            (self.rx - last.rx).max(0.) / secs,
            (self.tx - last.tx).max(0.) / secs,
        ]
    }
}

#[cfg(unix)]
fn local_ticks() -> Option<(u64, u64)> {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // Reuse one host port. HOST_CPU_LOAD_INFO writes exactly four integer ticks.
    let port = *HOST.get_or_init(|| unsafe { mach2::mach_init::mach_host_self() });
    let mut ticks = [0i32; 4];
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    let rc = unsafe {
        libc::host_statistics(
            port,
            libc::HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr(),
            &mut count,
        )
    };
    if rc != 0 || count != 4 {
        return None;
    }
    let total = ticks.iter().map(|v| *v as u32 as u64).sum::<u64>();
    Some((
        total - ticks[libc::CPU_STATE_IDLE as usize] as u32 as u64,
        total,
    ))
}

enum Reading {
    Full(Sample),
    Disk(Disk),
}

#[cfg(windows)]
async fn collect(target: &Target, probe: Probe) -> Option<Reading> {
    // Windows OpenSSH does not expose the multiplexed control socket.
    // Never start a new SSH connection or show local readings for a remote pane.
    if !matches!(target, Target::Local) {
        return None;
    }
    tokio::task::spawn_blocking(move || windows::sample(probe))
        .await
        .ok()?
}

#[cfg(unix)]
async fn collect(target: &Target, probe: Probe) -> Option<Reading> {
    let mode = match probe {
        Probe::All => "all",
        Probe::Disk => "disk",
        Probe::Counters => "counters",
    };
    let mut cmd = match target {
        Target::Local => {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", PROBE, "oreoterm", mode]);
            if probe != Probe::Disk {
                let (busy, total) = local_ticks()?;
                cmd.args([busy.to_string(), total.to_string()]);
            }
            cmd
        }
        Target::Ssh { session, .. } => {
            let socket = host::socket(*session).ok()?.with_extension("ssh");
            if !socket.exists() {
                return None;
            }
            // The private master handles authentication. Disable fallback connections,
            // forwarding, user config and prompts if the socket vanishes during launch.
            let mut cmd = Command::new("/usr/bin/ssh");
            cmd.args([
                "-F",
                "/dev/null",
                "-T",
                "-oBatchMode=yes",
                "-oProxyCommand=/usr/bin/false",
                "-S",
            ])
            .arg(socket)
            .args(["--", "oreoterm-monitor", "sh", "-c"])
            .arg(core_model::shell_quote_str(PROBE))
            .args(["oreoterm", mode]);
            cmd
        }
    };
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut data = Vec::new();
    child
        .stdout
        .take()?
        .take(4096)
        .read_to_end(&mut data)
        .await
        .ok()?;
    if data.len() == 4096 || !child.wait().await.ok()?.success() {
        return None;
    }
    let output = std::str::from_utf8(&data).ok()?;
    if probe == Probe::Disk {
        let raw = output.lines().last()?.strip_prefix("oreo-disk ")?;
        let (total, free) = raw.split_once(' ')?;
        Disk::parse(total, free).map(Reading::Disk)
    } else {
        Sample::parse(output).map(Reading::Full)
    }
}

async fn sample(target: Target, probe: Probe) -> Option<Reading> {
    tokio::time::timeout(Duration::from_secs(6), collect(&target, probe))
        .await
        .ok()
        .flatten()
}

#[derive(Default)]
struct Series {
    last: Option<Sample>,
    sampled: Option<Instant>,
    interval: Option<Duration>,
    requested: Option<Instant>,
    disk: Option<Disk>,
    values: VecDeque<[f64; 5]>,
    pending: Option<u64>,
    failed: bool,
}

impl Series {
    fn update(&mut self, reading: Option<Reading>) {
        self.pending = None;
        self.failed = reading.is_none();
        let (reading, disk) = match reading {
            Some(Reading::Full(sample)) => (Some(sample), sample.disk),
            Some(Reading::Disk(disk)) => (None, Some(disk)),
            // Preserve the last good values, graph and rate baseline on a timeout.
            None => return,
        };
        self.sampled = Some(reading.map_or_else(Instant::now, |s| s.at));
        self.interval = self
            .last
            .zip(reading)
            .map(|(a, b)| b.at.saturating_duration_since(a.at));
        self.disk = disk;
        if let (Some(last), Some(now)) = (self.last, reading) {
            if self.values.len() == POINTS {
                self.values.pop_front();
            }
            self.values.push_back(now.rates(last));
        } else {
            self.values.clear();
        }
        self.last = reading;
    }

    fn freshness(&self, now: Instant, detail: bool) -> Option<String> {
        let age = self.sampled.map(|at| now.saturating_duration_since(at));
        let mut text = if self.failed {
            tf!("采样失败", "Update failed")
        } else {
            String::new()
        };
        if let Some(age) = age.filter(|a| detail || self.failed || *a >= PERIOD * 2) {
            let n = age.as_secs();
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&tf!("{n} 秒前", "{n}s ago"));
        }
        if detail && let Some(elapsed) = self.interval.filter(|d| *d >= PERIOD * 2) {
            let n = elapsed.as_secs();
            text.push_str(&tf!(
                " · 网络速率为 {n} 秒均值",
                " · Rates averaged over {n}s"
            ));
        }
        (!text.is_empty()).then_some(text)
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    details: bool,
    machines: HashMap<(Target, Probe), Series>,
    next_request: u64,
    visible: Option<(Target, Probe)>,
    runtime: OnceLock<std::io::Result<tokio::runtime::Runtime>>,
}

#[derive(Clone, Copy)]
struct Request {
    target: Target,
    probe: Probe,
    id: u64,
}

impl Monitor {
    fn begin(
        &mut self,
        visible: Option<Target>,
        probe: Option<Probe>,
        live: &HashSet<Target>,
    ) -> Option<Request> {
        // Inactive tabs retain their last values, graphs and rate baselines.
        // Only the visible machine should initiate another SSH command.
        self.machines
            .retain(|(target, mode), _| Some(*mode) == probe && live.contains(target));
        if visible.is_none() || probe.is_none() {
            self.details = false;
        }
        let target = visible?;
        let probe = probe?;
        let series = self.machines.entry((target, probe)).or_default();
        if series.pending.is_some() {
            return None;
        }
        let id = self.next_request;
        self.next_request += 1;
        series.pending = Some(id);
        series.requested = Some(Instant::now());
        Some(Request { target, probe, id })
    }

    fn finish(&mut self, request: Request, reading: Option<Reading>) -> bool {
        // A probe or session can be removed and re-created before a slow
        // background request finishes. Never overwrite that new series.
        let Some(series) = self.machines.get_mut(&(request.target, request.probe)) else {
            return false;
        };
        if series.pending != Some(request.id) {
            return false;
        }
        series.update(reading);
        true
    }
}

struct Metric {
    item: status::Item,
    title: &'static str,
    label: &'static str,
    channel: Option<usize>,
    rate: Option<f64>,
    percent: bool,
    color: gpui::Rgba,
    value: String,
    detail: String,
}

fn toggles_values(key: &gpui::Keystroke) -> bool {
    !key.modifiers.modified() && matches!(key.key.as_str(), "enter" | "space")
}

struct Plan {
    count: usize,
    graphics: usize,
}

// Reserve space for connection details first, then values, then graphs.
fn layout(opts: &status::Status, width: Pixels, priority: bool) -> Plan {
    use status::{Capacity, Item};
    let reserve = if priority {
        465.
    } else {
        135. + if opts.shows(Item::Host) { 125. } else { 0. }
            + if opts.shows(Item::Path) { 115. } else { 0. }
    };
    let mut budget = (width - px(reserve)).max(px(90.));
    let total = opts.metrics().count();
    let mut count = 0;
    for item in opts.metrics() {
        let cost = match item {
            Item::Disk if opts.disk == Capacity::Both => 166.,
            Item::Disk if opts.disk == Capacity::Free => 130.,
            Item::Download | Item::Upload => 105.,
            _ => 79.,
        };
        // Keep the +N button visible when any enabled reading is hidden.
        let more = if count + 1 < total { 32. } else { 0. };
        if budget < px(cost + more) {
            break;
        }
        budget -= px(cost);
        count += 1;
    }
    let graphics = if opts.style == status::Style::Plain || count < total {
        0
    } else {
        ((f32::from(budget) / 40.) as usize).min(count)
    };
    Plan { count, graphics }
}

impl Workspace {
    pub(super) fn start_monitor(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |s, cx| s.poll_machines(cx)).is_err() {
                    break;
                }
                // Check the local queue more often than the remote resource probe.
                for step in 0..3 {
                    cx.background_executor().timer(PERIOD / 3).await;
                    if step < 2
                        && this
                            .update(cx, |s, cx| s.refresh_transfer_count(cx))
                            .is_err()
                    {
                        return;
                    }
                }
            }
        })
        .detach();
    }

    // Check transitions during rendering, including pane focus and the files
    // workspace. A fresh cached series needs no additional SSH command.
    pub(super) fn sync_visible_machine(&mut self, cx: &mut Context<Self>) {
        let visible = self
            .current()
            .filter(|p| !self.show_files && !p.exited)
            .map(Pane::target)
            .zip(self.prefs.status.probe());
        if visible != self.monitor.visible {
            self.monitor.visible = visible;
            self.monitor.details = false;
            if let Some(key) = visible
                && self
                    .monitor
                    .machines
                    .get(&key)
                    .is_none_or(|s| s.sampled.is_none_or(|t| t.elapsed() >= PERIOD * 2))
            {
                self.poll_machines(cx);
            }
        }
    }

    pub(super) fn poll_machines(&mut self, cx: &mut Context<Self>) {
        self.refresh_transfer_count(cx);
        let visible = self
            .current()
            .filter(|p| !self.show_files && !p.exited)
            .map(Pane::target);
        let mut live = HashSet::new();
        for pane in self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|p| !p.exited)
        {
            live.insert(pane.target());
            // A shell running an interactive ssh command can return to the Mac.
            if pane.inferred_remote.is_some() {
                live.insert(Target::Local);
            }
        }
        if let Some(key) = visible.zip(self.prefs.status.probe())
            && let Some(series) = self.monitor.machines.get(&key)
            && series.requested.is_some_and(|t| t.elapsed() < PERIOD)
        {
            return;
        }
        let Some(request) = self
            .monitor
            .begin(visible, self.prefs.status.probe(), &live)
        else {
            return;
        };
        let Ok(runtime) = self.monitor.runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
        }) else {
            self.monitor.finish(request, None);
            cx.notify();
            return;
        };
        let task = runtime.spawn(sample(request.target, request.probe));
        cx.spawn(async move |this, cx| {
            let data = task.await.ok().flatten();
            let _ = this.update(cx, |s, cx| {
                if s.monitor.finish(request, data)
                    && !s.show_files
                    && s.current().is_some_and(|p| p.target() == request.target)
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn series(&self, pane: &Pane) -> Option<&Series> {
        self.prefs
            .status
            .probe()
            .and_then(|probe| self.monitor.machines.get(&(pane.target(), probe)))
    }

    fn metrics(&self, pane: &Pane) -> impl Iterator<Item = Metric> + '_ {
        use status::{Capacity, Item};
        let options = &self.prefs.status;
        let series = self.series(pane);
        let last = series.and_then(|s| s.last);
        let disk = series.and_then(|s| s.disk);
        let values = series.and_then(|s| s.values.back());
        options.metrics().filter_map(move |item| {
            let (title, hint, channel) = match item {
                Item::Cpu => ("CPU", tr("处理器使用率"), Some(0)),
                Item::Memory => ("RAM", tr("内存使用率"), Some(1)),
                Item::Swap => ("Swap", tr("交换空间使用率"), Some(2)),
                Item::Download => ("↓", tr("网络接收速率"), Some(3)),
                Item::Upload => ("↑", tr("网络发送速率"), Some(4)),
                Item::Disk => ("", tr("系统盘容量未知"), None),
                _ => return None,
            };
            let rate = match item {
                Item::Disk => disk.map(Disk::percentage),
                Item::Memory => last.map(|s| s.ram),
                Item::Swap => last.map(|s| s.swap),
                _ => channel.and_then(|i| values.map(|v| v[i])),
            };
            let percent = !matches!(item, Item::Download | Item::Upload);
            let color = match (item, rate) {
                (Item::Disk, Some(v)) if v >= 95. => theme::accent_red(),
                (Item::Disk, Some(v)) if v >= 85. => theme::accent_amber(),
                (Item::Disk, _) => theme::text_secondary(),
                (Item::Memory | Item::Upload, _) => theme::accent_green(),
                _ => theme::accent_cyan(),
            };
            let value = match rate {
                None if series
                    .is_none_or(|s| !s.failed && (s.last.is_none() || item != Item::Disk)) =>
                {
                    "…".into()
                }
                None => tr("未知").to_string(),
                Some(v) if !percent => theme::format_speed(v).replace(' ', ""),
                Some(v) => match (item, disk, options.disk) {
                    (Item::Disk, Some(d), Capacity::Both) => format!(
                        "{} / {}",
                        theme::format_bytes(d.used()).replace(' ', ""),
                        theme::format_bytes(d.available).replace(' ', "")
                    ),
                    (Item::Disk, Some(d), Capacity::Free) => tf!(
                        "剩余 {}",
                        "{} free",
                        theme::format_bytes(d.available).replace(' ', "")
                    ),
                    _ => format!("{v:.0}%"),
                },
            };
            let detail = if item == Item::Disk {
                disk.map(Disk::detail).unwrap_or_else(|| hint.to_string())
            } else {
                format!("{hint}  ·  {value}")
            };
            Some(Metric {
                item,
                label: hint,
                title,
                channel,
                rate,
                percent,
                color,
                value,
                detail,
            })
        })
    }

    pub(super) fn toggle_resource_details(&mut self, cx: &mut Context<Self>) {
        self.monitor.details = !self.monitor.details
            && !self.show_files
            && self.current().is_some_and(|p| !p.exited)
            && self.prefs.status.probe().is_some();
        cx.notify();
    }

    pub(super) fn toggle_resource_values(&mut self, cx: &mut Context<Self>) {
        self.prefs.status.expanded = !self.prefs.status.expanded;
        self.monitor.details = false;
        self.save(cx, None);
        cx.notify();
    }

    pub(super) fn resource_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.monitor.details {
            return false;
        }
        let visible = !self.show_files
            && self.current().is_some_and(|p| !p.exited)
            && self.prefs.status.probe().is_some();
        if visible && toggles_values(&event.keystroke) {
            if !event.is_held {
                self.toggle_resource_values(cx);
            }
        } else {
            self.monitor.details = false;
            cx.notify();
            if !visible || event.keystroke.key != "escape" {
                return false;
            }
        }
        cx.stop_propagation();
        w.prevent_default();
        true
    }

    pub(super) fn resource_details(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let opts = &self.prefs.status;
        if !self.monitor.details || self.show_files || opts.probe().is_none() {
            return None;
        }
        let pane = self.current().filter(|p| !p.exited)?;
        let host = pane.active_remote().map_or(tr("本地"), |r| r.host.as_str());
        let title = tf!("资源详情 · {host}", "Resources · {host}");
        let action = if opts.expanded {
            tf!("收起状态栏读数", "Hide Values in Status Bar")
        } else {
            tf!("在状态栏显示读数", "Show Values in Status Bar")
        };
        let right = if self.prefs.ssh_sidebar_right && self.ssh_sidebar.is_some() {
            sidebar::WIDTH
        } else {
            0.
        };
        Some(
            div()
                .id("resource-details")
                .absolute()
                .occlude()
                .role(gpui::Role::Group)
                .aria_label(title.clone())
                .bottom(px(opts.height() + 6.))
                .right(px(right + 10.))
                .w(px(284.))
                .flex()
                .flex_col()
                .p(px(8.))
                .bg(theme::bg_surface())
                .rounded(px(12.))
                .shadow_md()
                .border_1()
                .border_color(theme::border())
                .text_size(px(13.))
                .on_mouse_down_out(cx.listener(|s, event: &gpui::MouseDownEvent, w, cx| {
                    // Footer controls can toggle this same popover on click.
                    if event.position.y < w.viewport_size().height - px(s.prefs.status.height()) {
                        s.monitor.details = false;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(6.))
                        .pb(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            crate::icons::popup_close("close-resources")
                                .role(gpui::Role::Button)
                                .aria_label(tr("关闭"))
                                .on_click(cx.listener(|s, _, _, cx| s.toggle_resource_details(cx))),
                        ),
                )
                .when_some(
                    self.series(pane)
                        .and_then(|s| s.freshness(Instant::now(), true)),
                    |d, label| {
                        d.child(
                            div()
                                .px(px(6.))
                                .pb(px(4.))
                                .text_size(px(12.))
                                .text_color(theme::text_secondary())
                                .child(label),
                        )
                    },
                )
                .children(self.metrics(pane).map(|metric| {
                    let label = if metric.item == status::Item::Disk {
                        tf!("系统盘", "System Disk")
                    } else {
                        metric.label.to_owned()
                    };
                    div()
                        .id(("detail-item", metric.item as usize))
                        .role(gpui::Role::Label)
                        .aria_label(metric.detail.clone())
                        .tooltip(tabs::hint(metric.detail))
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(6.))
                        .h(px(23.))
                        .child(div().text_color(theme::text_secondary()).child(label))
                        .child(
                            div()
                                .font_family(theme::mono_font())
                                .text_size(px(12.))
                                .child(metric.value),
                        )
                }))
                .child(
                    div()
                        .id("status-toggle-values")
                        .role(gpui::Role::Button)
                        .aria_label(action.clone())
                        .aria_description(tf!("按回车键切换", "Press Return to toggle"))
                        .mt(px(6.))
                        .h(px(28.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(6.))
                        .text_color(theme::accent_cyan())
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::bg_selected()))
                        .on_click(cx.listener(|s, _, _, cx| s.toggle_resource_values(cx)))
                        .child(action)
                        .child(div().text_color(theme::text_secondary()).child("↩")),
                ),
        )
    }

    pub(super) fn charts(&self, pane: &Pane, width: Pixels, cx: &mut Context<Self>) -> gpui::Div {
        use status::{Item, Style};
        let options = &self.prefs.status;
        let series = self.series(pane);
        let age = series.and_then(|s| s.freshness(Instant::now(), false));
        if !options.expanded {
            let mut label = tf!("资源详情", "Resource Details");
            if let Some(age) = &age {
                label.push_str(&format!(" · {age}"));
            }
            return div()
                .flex_none()
                .pr(px(8.))
                .border_r_1()
                .border_color(theme::border())
                .child(
                    div()
                        .id("status-resources")
                        .role(gpui::Role::Button)
                        .aria_label(label.clone())
                        .aria_expanded(self.monitor.details)
                        .tooltip(tabs::hint(label))
                        .cursor_pointer()
                        .on_click(cx.listener(|s, _, _, cx| s.toggle_resource_details(cx)))
                        .w(px(28.))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .text_color(theme::text_secondary())
                        .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .when(self.monitor.details, |d| {
                            d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
                        })
                        .when(age.is_some(), |d| d.text_color(theme::accent_amber()))
                        .child(Icon::Activity.view(16.)),
                );
        }
        let mut bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if options.compact || width < px(980.) {
                9.
            } else {
                14.
            }))
            .text_size(px(12.))
            .text_color(theme::text_secondary());
        let mut width = width;
        if let Some(label) = age {
            width -= px(122.);
            bar = bar.child(
                div()
                    .id("sample-age")
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .tooltip(tabs::hint(label.clone()))
                    .text_color(theme::accent_amber())
                    .max_w(px(112.))
                    .truncate()
                    .cursor_pointer()
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_resource_details(cx)))
                    .child(label),
            );
        }
        let plan = layout(
            options,
            width,
            self.error.is_some() || self.maximized || pane.shell.busy,
        );
        let mut overflow = Vec::new();
        for (
            index,
            Metric {
                item,
                title,
                channel,
                rate,
                percent,
                color,
                value,
                detail,
                ..
            },
        ) in self.metrics(pane).enumerate()
        {
            if index >= plan.count {
                overflow.push(detail);
                continue;
            }
            let mut cell = div()
                .id(("status-metric", item as usize))
                .role(gpui::Role::Button)
                .aria_label(detail.clone())
                .aria_expanded(self.monitor.details)
                .tooltip(tabs::hint(detail))
                .cursor_pointer()
                .on_click(cx.listener(|s, _, _, cx| s.toggle_resource_details(cx)))
                .h(px(21.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(4.))
                .hover(|d| d.bg(theme::bg_hover()))
                .when(item == Item::Disk, |d| {
                    d.child(Icon::Drive.view(15.).text_color(color))
                })
                .when(item != Item::Disk, |d| {
                    d.child(
                        div()
                            .text_color(if percent { theme::text_muted() } else { color })
                            .child(title),
                    )
                })
                .child(
                    div()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_primary())
                        .text_right()
                        .min_w(px(if percent { 27. } else { 54. }))
                        .child(value),
                );
            if index < plan.graphics
                && let Some(v) = rate
            {
                if options.style == Style::Meter && percent {
                    cell = cell.child(status::meter(v, color));
                } else if options.style == Style::Trend
                    && let (Some(s), Some(i)) = (series, channel)
                {
                    cell = cell.child(crate::sparkline::metric_sparkline(
                        s.values.iter().map(|v| v[i]).collect(),
                        color,
                        theme::tint(color, 0.20),
                        theme::tint(color, 0.),
                        if percent { 100. } else { 1. },
                        px(34.),
                        px(15.),
                    ));
                }
            }
            bar = bar.child(cell);
        }
        if !overflow.is_empty() {
            bar = bar.child(
                div()
                    .id("status-more")
                    .role(gpui::Role::Button)
                    .aria_label(tf!(
                        "资源详情，还有 {} 项",
                        "Resources, {} more",
                        overflow.len()
                    ))
                    .aria_expanded(self.monitor.details)
                    .cursor_pointer()
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_resource_details(cx)))
                    .h(px(21.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .px(px(4.))
                    .hover(|d| d.bg(theme::bg_selected()))
                    .tooltip(tabs::hint(overflow.join("\n")))
                    .text_color(theme::text_secondary())
                    .child(format!("+{}", overflow.len())),
            );
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_tabs_and_files_retains_values_and_rate_baselines() {
        let mut monitor = Monitor::default();
        let local = Target::Local;
        let ssh = Target::Ssh {
            session: Uuid::new_v4(),
            remote: Uuid::new_v4(),
        };
        let live = HashSet::from([local, ssh]);
        let mode = Some(Probe::All);
        let first = Sample::parse("oreo 20 100 50 100 0 0 200 400 100 20").unwrap();
        let mut next = Sample::parse("oreo 25 120 75 100 2 8 400 800 100 30").unwrap();
        next.at = first.at + Duration::from_secs(2);
        for data in [first, next] {
            let request = monitor.begin(Some(local), mode, &live).unwrap();
            assert!(monitor.finish(request, Some(Reading::Full(data))));
        }
        assert_eq!(monitor.machines.len(), 1);
        let remote = monitor.begin(Some(ssh), mode, &live).unwrap();
        assert!(monitor.begin(None, mode, &live).is_none());
        assert!(monitor.begin(Some(ssh), mode, &live).is_none());
        let returning = monitor.begin(Some(local), mode, &live).unwrap();
        assert!(monitor.finish(remote, Some(Reading::Full(first))));
        let cached = &monitor.machines[&(local, Probe::All)];
        assert_eq!(cached.disk.unwrap().available, 30);
        assert_eq!(
            cached.values.back().copied(),
            Some([25., 75., 25., 100., 200.])
        );
        let mut latest = next;
        latest.at += PERIOD;
        assert!(monitor.finish(returning, Some(Reading::Full(latest))));
        let request = monitor.begin(Some(ssh), mode, &live).unwrap();
        assert_eq!(
            monitor.machines[&(ssh, Probe::All)].disk.unwrap().available,
            20
        );
        assert!(monitor.finish(request, None));
        assert_eq!(monitor.machines[&(local, Probe::All)].values.len(), 2);
    }

    #[test]
    fn closed_sessions_and_replaced_probes_ignore_late_results() {
        let mut monitor = Monitor::default();
        let remote = Uuid::new_v4();
        let ssh = || Target::Ssh {
            session: Uuid::new_v4(),
            remote,
        };
        let (a, b) = (ssh(), ssh());
        let live = HashSet::from([a, b]);
        let mode = Some(Probe::All);
        let closed = monitor.begin(Some(a), mode, &live).unwrap();
        let previous = monitor.begin(Some(b), mode, &live).unwrap();
        assert_eq!(monitor.machines.len(), 2);
        let live = HashSet::from([b]);
        assert!(monitor.begin(Some(b), mode, &live).is_none());
        assert_eq!(monitor.machines.len(), 1);
        assert!(!monitor.finish(closed, None));
        let disk = monitor.begin(Some(b), Some(Probe::Disk), &live).unwrap();
        let current = monitor.begin(Some(b), mode, &live).unwrap();
        assert!(!monitor.finish(previous, None));
        assert!(!monitor.finish(disk, None));
        assert!(monitor.finish(current, None));
        assert!(monitor.begin(Some(b), None, &live).is_none());
        assert!(monitor.machines.is_empty());
    }

    #[test]
    fn only_unmodified_actions_toggle_resource_values() {
        for key in ["enter", "space"] {
            assert!(toggles_values(&gpui::Keystroke::parse(key).unwrap()));
        }
        for key in ["escape", "ctrl-space", "cmd-enter", "e"] {
            assert!(!toggles_values(&gpui::Keystroke::parse(key).unwrap()));
        }
    }

    #[test]
    fn footer_reflows_for_sidebar_and_search() {
        let mut opts = status::Status::default();
        opts.expanded = true;
        assert_eq!(layout(&opts, px(960. - sidebar::WIDTH), false).count, 3);
        assert_eq!(layout(&opts, px(1280.), false).count, 6);
        assert_eq!(layout(&opts, px(710.), true).graphics, 0);
        opts.disk = status::Capacity::Both;
        // The wider disk readout must also leave room for the +N button.
        assert_eq!(layout(&opts, px(708.), false).count, 2);
        assert_eq!(layout(&opts, px(740.), false).count, 3);
        opts.toggle(status::Item::Cpu);
        opts.toggle(status::Item::Memory);
        assert!(layout(&opts, px(690.), false).count >= 1);
    }

    #[test]
    fn graphics_disappear_before_values_and_plain_never_plots() {
        let mut opts = status::Status::default();
        opts.expanded = true;
        let full = layout(&opts, px(1280.), false);
        assert_eq!(full.graphics, full.count);
        let values = layout(&opts, px(910.), false);
        assert_eq!((values.count, values.graphics), (6, 0));
        let narrow = layout(&opts, px(645.), false);
        assert_eq!((narrow.count, narrow.graphics), (3, 0));
        opts.style = status::Style::Plain;
        assert_eq!(layout(&opts, px(1280.), false).graphics, 0);
    }

    #[test]
    fn counters_become_percentages_and_rates() {
        let last = Sample::parse("oreo 20 100 50 100 0 0 200 400").unwrap();
        let mut next = Sample::parse("banner\noreo 25 120 75 100 2 8 400 100").unwrap();
        next.at = last.at + Duration::from_secs(2);
        assert_eq!(next.rates(last), [25., 75., 25., 100., 0.]);
        assert_eq!(last.swap, 0.);
        assert!(Sample::parse("oreo 10 99 0 0 0 0 1 1").is_none());
        assert!(Sample::parse("oreo NaN 99 0 100 0 0 1 1").is_none());
        let mut s = Series::default();
        for _ in 0..100 {
            s.update(Some(Reading::Full(last)));
        }
        assert_eq!(s.values.len(), POINTS);
        s.update(None);
        assert_eq!(s.values.len(), POINTS);
        assert!(s.failed && s.last.is_some());
    }

    #[test]
    fn stale_metrics_keep_history_and_report_sample_age_including_disk_only() {
        let mut series = Series::default();
        let mut sample = Sample::parse("oreo 20 100 50 100 0 0 200 400 100 20").unwrap();
        series.update(Some(Reading::Full(sample)));
        assert!(series.freshness(sample.at + PERIOD, false).is_none());
        sample.at += Duration::from_secs(60);
        assert!(series.freshness(sample.at, false).unwrap().contains("60"));
        series.update(Some(Reading::Full(sample)));
        assert!(series.freshness(sample.at, true).unwrap().contains("60"));
        series.update(None);
        assert_eq!(series.values.len(), 1);
        assert!(series.freshness(sample.at, false).is_some());
        let mut disk = Series::default();
        disk.update(Some(Reading::Disk(sample.disk.unwrap())));
        let now = disk.sampled.unwrap() + Duration::from_secs(60);
        disk.update(None);
        assert_eq!(disk.disk, sample.disk);
        assert!(disk.freshness(now, false).unwrap().contains("60"));
    }
    #[test]
    fn disk_capacity_is_optional_and_never_a_fake_zero() {
        for (suffix, expected) in [
            (" 100 22", Some(78)),
            (" 100 0", Some(100)),
            (" 100 100", Some(0)),
            (" 0 0", None),
            (" 100 110", None),
            (" 100 -1", None),
            ("", None),
        ] {
            let s = Sample::parse(&format!("oreo 20 100 50 100 0 0 200 400{suffix}")).unwrap();
            assert_eq!(s.disk.map(Disk::used), expected);
        }
    }

    #[cfg(unix)]
    #[test]
    fn linux_probe_excludes_loopback_and_guest_ticks() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("net")).unwrap();
        std::fs::write(dir.join("stat"), "cpu  50 0 10 30 5 2 3 0 8 0\n").unwrap();
        std::fs::write(
            dir.join("meminfo"),
            "MemTotal: 100 kB\nMemAvailable: 20 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
        )
        .unwrap();
        std::fs::write(dir.join("net/dev"), "lo: 111 0 0 0 0 0 0 0 222 0 0 0 0 0 0 0\neth0: 40000000001 0 0 0 0 0 0 0 100 0 0 0 0 0 0 0\n").unwrap();
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(PROBE.replace("/proc/", "./").replace(
                "df -Pk /",
                "printf 'header\\n/dev/root 1000 100 895 11%% /\\n'",
            ))
            .current_dir(&dir)
            .output()
            .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            "oreo 65 100 81920 102400 0 0 40000000001 100 1024000 916480"
        );
    }

    #[tokio::test]
    async fn missing_remote_socket_does_not_sample_local_disk() {
        let target = Target::Ssh {
            session: Uuid::new_v4(),
            remote: Uuid::new_v4(),
        };
        for probe in [Probe::All, Probe::Disk, Probe::Counters] {
            assert!(sample(target, probe).await.is_none());
        }
    }

    #[tokio::test]
    #[cfg_attr(unix, ignore = "requires access to macOS system counters")]
    async fn live_machine() {
        let Some(Reading::Disk(root)) = sample(Target::Local, Probe::Disk).await else {
            panic!()
        };
        let Some(Reading::Full(first)) = sample(Target::Local, Probe::Counters).await else {
            panic!()
        };
        assert!(first.disk.is_none());
        tokio::time::sleep(PERIOD).await;
        let Some(Reading::Full(second)) = sample(Target::Local, Probe::All).await else {
            panic!()
        };
        assert!(
            second.total > first.total,
            "{} -> {}",
            first.total,
            second.total
        );
        assert!(second.ram > 0.);
        let disk = second.disk.unwrap();
        assert_eq!(root.total, disk.total);
        assert!(disk.used() > 0);
        eprintln!("root disk: {disk:?}");
    }
}
