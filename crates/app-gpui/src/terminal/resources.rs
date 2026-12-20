//! Sample visible machines off the UI thread. Never use shell output as an SSH destination.
use super::*;
use status::Probe;
use std::{
    collections::{HashMap, VecDeque},
    process::Stdio,
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command};
use uuid::Uuid;

const PROBE: &str = include_str!("probe.sh");
const PERIOD: Duration = Duration::from_secs(3);
const POINTS: usize = 40;

#[derive(Clone, Hash, PartialEq, Eq)]
enum Target {
    Local,
    Ssh(Uuid, String),
}

impl Pane {
    fn target(&self) -> Target {
        match self.active_remote() {
            Some(r) => Target::Ssh(self.session.id, r.host.clone()),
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
            "系统盘 /   已用 {}   可用 {}   共 {}",
            "Root /   Used {}   Available {}   Total {}",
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
        Target::Ssh(id, _) => {
            let socket = host::socket(*id).ok()?.with_extension("ssh");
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
    disk: Option<Disk>,
    values: VecDeque<[f64; 5]>,
    pending: bool,
    failed: bool,
}

impl Series {
    fn update(&mut self, reading: Option<Reading>) {
        self.pending = false;
        self.failed = reading.is_none();
        let (reading, disk) = match reading {
            Some(Reading::Full(sample)) => (Some(sample), sample.disk),
            Some(Reading::Disk(disk)) => (None, Some(disk)),
            None => (None, None),
        };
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
}

#[derive(Default)]
pub(super) struct Monitor {
    machines: HashMap<(Target, Probe), Series>,
    runtime: OnceLock<std::io::Result<tokio::runtime::Runtime>>,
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
    let mut count = 0;
    for item in opts.metrics() {
        let cost = match item {
            Item::Disk if opts.disk == Capacity::Both => 166.,
            Item::Disk if opts.disk == Capacity::Free => 130.,
            Item::Download | Item::Upload => 105.,
            _ => 79.,
        };
        if budget < px(cost) {
            break;
        }
        budget -= px(cost);
        count += 1;
    }
    let graphics = if count < opts.metrics().count() {
        0
    } else {
        (f32::from(budget) / 40.) as usize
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
                cx.background_executor().timer(PERIOD).await;
            }
        })
        .detach();
    }

    pub(super) fn poll_machines(&mut self, cx: &mut Context<Self>) {
        let visible = self
            .current()
            .filter(|p| !self.show_files && !p.exited)
            .zip(self.prefs.status.probe())
            .map(|(p, probe)| (p.target(), probe));
        self.monitor
            .machines
            .retain(|target, _| Some(target) == visible.as_ref());
        if let Some(target) = visible {
            let series = self.monitor.machines.entry(target.clone()).or_default();
            if std::mem::replace(&mut series.pending, true) {
                return;
            }
            let Ok(runtime) = self.monitor.runtime.get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
            }) else {
                series.update(None);
                cx.notify();
                return;
            };
            let task = runtime.spawn(sample(target.0.clone(), target.1));
            cx.spawn(async move |this, cx| {
                let data = task.await.ok().flatten();
                let _ = this.update(cx, |s, cx| {
                    if let Some(series) = s.monitor.machines.get_mut(&target) {
                        series.update(data);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn charts(&self, pane: &Pane, width: Pixels) -> gpui::Div {
        use status::{Capacity, Item, Style};
        let options = &self.prefs.status;
        let series = options
            .probe()
            .and_then(|probe| self.monitor.machines.get(&(pane.target(), probe)));
        let last = series.and_then(|s| s.last);
        let disk = series.and_then(|s| s.disk);
        let values = series.and_then(|s| s.values.back());
        let mut bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if options.compact || width < px(980.) {
                9.
            } else {
                14.
            }))
            .pl(px(10.))
            .border_l_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .text_color(theme::text_secondary());
        let plan = layout(
            options,
            width,
            self.search.is_some() || self.error.is_some(),
        );
        let mut overflow = Vec::new();
        for (index, item) in options.metrics().enumerate() {
            let (title, hint, color, channel) = match item {
                Item::Cpu => ("CPU", tr("处理器使用率"), theme::accent_cyan(), Some(0)),
                Item::Memory => ("RAM", tr("内存使用率"), theme::accent_green(), Some(1)),
                Item::Swap => ("Swap", tr("交换空间使用率"), theme::accent_amber(), Some(2)),
                Item::Download => ("↓", tr("网络接收速率"), theme::accent_blue(), Some(3)),
                Item::Upload => ("↑", tr("网络发送速率"), theme::badge_link(), Some(4)),
                Item::Disk => (
                    "",
                    tr("系统盘容量未知"),
                    match disk.map(Disk::percentage) {
                        Some(v) if v >= 95. => theme::accent_red(),
                        Some(v) if v >= 85. => theme::accent_amber(),
                        Some(_) => theme::accent_cyan(),
                        None => theme::text_secondary(),
                    },
                    None,
                ),
                _ => continue,
            };
            let rate = match item {
                Item::Disk => disk.map(Disk::percentage),
                Item::Memory => last.map(|s| s.ram),
                Item::Swap => last.map(|s| s.swap),
                _ => channel.and_then(|i| values.map(|v| v[i])),
            };
            let percent = !matches!(item, Item::Download | Item::Upload);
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
            if index >= plan.count {
                overflow.push(detail);
                continue;
            }
            let mut cell = div()
                .id(("status-metric", item as usize))
                .tooltip(tabs::hint(detail))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(4.))
                .hover(|d| d.bg(theme::bg_hover()))
                .when(item == Item::Disk, |d| {
                    d.child(Icon::Drive.view(15.).text_color(color))
                })
                .when(item != Item::Disk, |d| {
                    d.child(div().text_color(color).child(title))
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
                        theme::tint(color, 0.33),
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
                    .rounded(px(4.))
                    .px(px(4.))
                    .bg(theme::bg_elevated())
                    .hover(|d| d.bg(theme::bg_selected()))
                    .tooltip(tabs::hint(overflow.join("\n")))
                    .text_color(theme::accent_cyan())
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
    fn footer_reflows_for_sidebar_and_search() {
        let mut opts = status::Status::default();
        assert_eq!(layout(&opts, px(960. - sidebar::WIDTH), false).count, 3);
        assert_eq!(layout(&opts, px(1280.), false).count, 6);
        assert_eq!(layout(&opts, px(710.), true).graphics, 0);
        opts.disk = status::Capacity::Both;
        assert_eq!(layout(&opts, px(708.), false).count, 3);
        opts.toggle(status::Item::Cpu);
        opts.toggle(status::Item::Memory);
        assert!(layout(&opts, px(690.), false).count >= 1);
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
        assert!(s.values.is_empty() && s.failed);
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
        let target = Target::Ssh(Uuid::new_v4(), "fixture".into());
        for probe in [Probe::All, Probe::Disk, Probe::Counters] {
            assert!(sample(target.clone(), probe).await.is_none());
        }
    }

    #[tokio::test]
    #[ignore = "requires access to macOS system counters"]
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
