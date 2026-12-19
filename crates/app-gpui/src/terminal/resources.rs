//! Sample visible machines off the UI thread. Never use shell output as an SSH destination.
use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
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

async fn collect(target: &Target) -> Option<Sample> {
    let mut cmd = match target {
        Target::Local => {
            let (busy, total) = local_ticks()?;
            let mut cmd = Command::new("/bin/sh");
            cmd.args([
                "-c",
                PROBE,
                "oreoterm",
                &busy.to_string(),
                &total.to_string(),
            ]);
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
            .arg(core_model::shell_quote_str(PROBE));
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
    Sample::parse(std::str::from_utf8(&data).ok()?)
}

async fn sample(target: Target) -> Option<Sample> {
    tokio::time::timeout(Duration::from_secs(6), collect(&target))
        .await
        .ok()
        .flatten()
}

#[derive(Default)]
struct Series {
    last: Option<Sample>,
    values: VecDeque<[f64; 5]>,
    pending: bool,
    failed: bool,
}

impl Series {
    fn update(&mut self, reading: Option<Sample>) {
        self.pending = false;
        self.failed = reading.is_none();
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
    machines: HashMap<Target, Series>,
    runtime: OnceLock<std::io::Result<tokio::runtime::Runtime>>,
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

    fn poll_machines(&mut self, cx: &mut Context<Self>) {
        let mut visible = HashSet::new();
        if !self.show_files
            && let Some(tab) = self.tabs.get(self.active)
        {
            for (i, pane) in tab.panes.iter().enumerate() {
                if !pane.exited && (!self.maximized || i == tab.active) {
                    visible.insert(pane.target());
                }
            }
        }
        self.monitor
            .machines
            .retain(|target, _| visible.contains(target));
        for target in visible {
            let series = self.monitor.machines.entry(target.clone()).or_default();
            if std::mem::replace(&mut series.pending, true) {
                continue;
            }
            let Ok(runtime) = self.monitor.runtime.get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
            }) else {
                series.update(None);
                cx.notify();
                continue;
            };
            let task = runtime.spawn(sample(target.clone()));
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
        let target = pane.target();
        let series = self.monitor.machines.get(&target);
        let name = match &target {
            Target::Local => tr("本地").to_owned(),
            Target::Ssh(_, host) => format!("SSH · {host}"),
        };
        let wide = width >= px(540.);
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .overflow_hidden()
            .bg(theme::bg_surface())
            .border_t_1()
            .border_color(theme::border())
            .text_size(px(10.))
            .text_color(theme::text_secondary());
        if pane.exited {
            return bar.child(tr("Shell 已退出"));
        }
        let Some((series, values)) = series.and_then(|s| Some((s, s.values.back()?))) else {
            let msg = if series.is_some_and(|s| s.failed) {
                tr("资源不可用")
            } else {
                tr("正在采样…")
            };
            return bar.child(format!("{name}   ·   {msg}"));
        };
        if wide {
            bar = bar.child(div().w(px(98.)).truncate().child(name));
        }
        let cell = ((width - px(if wide { 150. } else { 42. })) / 5.).max(px(10.));
        for (i, (title, color)) in [
            ("CPU", 0x22d3ee),
            ("RAM", 0x88d798),
            ("Swap", 0xf6b966),
            ("↓", 0x72acff),
            ("↑", 0xc59afa),
        ]
        .into_iter()
        .enumerate()
        {
            let value = if i < 3 {
                format!("{:.0}%", values[i])
            } else {
                theme::format_speed(values[i]).replace(' ', "")
            };
            let mut label = format!("{title} {value}");
            if cell < px(65.) && i >= 3 {
                label = format!("{title}{}", value.replace("iB/s", "").replace("B/s", "B"));
            }
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(div().truncate().text_color(rgb(color)).child(label))
                    .child(crate::sparkline::metric_sparkline(
                        series.values.iter().map(|v| v[i]).collect(),
                        rgb(color),
                        rgba((color << 8) | 0x55),
                        rgba(color << 8),
                        if i < 3 { 100. } else { 1. },
                        cell,
                        px(15.),
                    )),
            );
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            s.update(Some(last));
        }
        assert_eq!(s.values.len(), POINTS);
        s.update(None);
        assert!(s.values.is_empty() && s.failed);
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
            .arg(PROBE.replace("/proc/", "./"))
            .current_dir(&dir)
            .output()
            .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            "oreo 65 100 81920 102400 0 0 40000000001 100"
        );
    }

    #[tokio::test]
    #[ignore = "requires access to macOS system counters"]
    async fn live_machine() {
        let first = sample(Target::Local).await.unwrap();
        tokio::time::sleep(PERIOD).await;
        let second = sample(Target::Local).await.unwrap();
        assert!(
            second.total > first.total,
            "{} -> {}",
            first.total,
            second.total
        );
        assert!(second.ram > 0.);
    }
}
