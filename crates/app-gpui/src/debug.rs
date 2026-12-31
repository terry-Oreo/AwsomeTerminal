use crate::i18n::tr;
use crate::{app::tiny_btn, sparkline::metric_sparkline, text_input::TextInput, theme};
use chrono::{DateTime, Local};
use gpui::{
    App, ClipboardItem, Context, Entity, Focusable, MouseButton, Render, SharedString, Window, div,
    prelude::*, px, rgba, uniform_list,
};
use std::{
    collections::VecDeque,
    fmt::Write as _,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tracing::{Level, Metadata, Subscriber, field::Visit};
use tracing_subscriber::{
    EnvFilter, Layer, filter::filter_fn, layer::Context as LayerContext, prelude::*,
};

const MAX_LOG_ENTRIES: usize = 1000;
const FRAME_DURATION_CAP: usize = 60;
const SPARKLINE_POINTS: usize = 40;
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const WORKSPACE_TARGETS: [&str; 10] = [
    "app_gpui",
    "core_model",
    "core_proto",
    "core_pool",
    "core_transfer",
    "core_store",
    "core_vfs",
    "proto_sftp",
    "proto_s3",
    "sftp_cli",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn from_tracing(level: Level) -> Self {
        match level {
            Level::TRACE => Self::Trace,
            Level::DEBUG => Self::Debug,
            Level::INFO => Self::Info,
            Level::WARN => Self::Warn,
            Level::ERROR => Self::Error,
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Trace => "TRC",
            Self::Debug => "DBG",
            Self::Info => "INF",
            Self::Warn => "WRN",
            Self::Error => "ERR",
        }
    }

    pub fn color(self) -> gpui::Rgba {
        match self {
            Self::Trace => theme::text_muted(),
            Self::Debug => theme::accent_blue(),
            Self::Info => theme::accent_cyan(),
            Self::Warn => theme::accent_amber(),
            Self::Error => theme::accent_red(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFilter {
    All,
    InfoPlus,
    WarnPlus,
    ErrorOnly,
}

impl LogFilter {
    pub fn matches(self, level: LogLevel) -> bool {
        match self {
            Self::All => true,
            Self::InfoPlus => level >= LogLevel::Info,
            Self::WarnPlus => level >= LogLevel::Warn,
            Self::ErrorOnly => level >= LogLevel::Error,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub seq: u64,
    pub timestamp: DateTime<Local>,
    pub level: LogLevel,
    pub target: String,
    pub message: String,
}

impl LogEntry {
    pub fn short_time(&self) -> String {
        self.timestamp.format("%H:%M:%S%.3f").to_string()
    }

    pub fn format_line(&self) -> String {
        format!(
            "{} [{}] {}: {}",
            self.timestamp.format("%Y-%m-%d %H:%M:%S%.3f"),
            self.level.badge(),
            self.target,
            self.message
        )
    }

    fn short_target(&self) -> &str {
        self.target
            .rsplit("::")
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.target)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogCounts {
    pub total: usize,
    pub warn: usize,
    pub error: usize,
}

struct LogRing {
    entries: VecDeque<LogEntry>,
    warn: usize,
    error: usize,
}

impl LogRing {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            warn: 0,
            error: 0,
        }
    }
}

pub struct DebugLogStore {
    capacity: usize,
    ring: Mutex<LogRing>,
    seq: AtomicU64,
    capture_trace: AtomicBool,
}

impl DebugLogStore {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            ring: Mutex::new(LogRing::new()),
            seq: AtomicU64::new(0),
            capture_trace: AtomicBool::new(false),
        }
    }

    pub fn push(&self, level: LogLevel, target: String, message: String) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let entry = LogEntry {
            seq,
            timestamp: Local::now(),
            level,
            target,
            message,
        };
        let mut ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        if ring.entries.len() >= self.capacity
            && let Some(evicted) = ring.entries.pop_front()
        {
            match evicted.level {
                LogLevel::Warn => ring.warn = ring.warn.saturating_sub(1),
                LogLevel::Error => ring.error = ring.error.saturating_sub(1),
                _ => {}
            }
        }
        match entry.level {
            LogLevel::Warn => ring.warn += 1,
            LogLevel::Error => ring.error += 1,
            _ => {}
        }
        ring.entries.push_back(entry);
    }

    pub fn clear(&self) {
        let mut ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        ring.entries.clear();
        ring.warn = 0;
        ring.error = 0;
        self.seq.fetch_add(1, Ordering::Relaxed);
    }

    pub fn seq(&self) -> u64 {
        self.seq.load(Ordering::Relaxed)
    }

    pub fn counts(&self) -> LogCounts {
        let ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        LogCounts {
            total: ring.entries.len(),
            warn: ring.warn,
            error: ring.error,
        }
    }

    pub fn snapshot_filtered(
        &self,
        filter: LogFilter,
        query: &str,
        newest_first: bool,
    ) -> (u64, LogCounts, Vec<LogEntry>) {
        let needle = query.trim().to_ascii_lowercase();
        let ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        let seq = self.seq.load(Ordering::Relaxed);
        let counts = LogCounts {
            total: ring.entries.len(),
            warn: ring.warn,
            error: ring.error,
        };
        let matches_entry = |entry: &&LogEntry| {
            if !filter.matches(entry.level) {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            entry.message.to_ascii_lowercase().contains(&needle)
                || entry.target.to_ascii_lowercase().contains(&needle)
                || entry.level.badge().to_ascii_lowercase().contains(&needle)
        };
        let out = if newest_first {
            ring.entries
                .iter()
                .rev()
                .filter(matches_entry)
                .cloned()
                .collect()
        } else {
            ring.entries.iter().filter(matches_entry).cloned().collect()
        };
        (seq, counts, out)
    }

    pub fn trace_enabled(&self) -> bool {
        self.capture_trace.load(Ordering::Relaxed)
    }

    pub fn set_trace_enabled(&self, enabled: bool) {
        self.capture_trace.store(enabled, Ordering::Relaxed);
        tracing::callsite::rebuild_interest_cache();
    }
}

static LOG_STORE: OnceLock<DebugLogStore> = OnceLock::new();

pub fn log_store() -> &'static DebugLogStore {
    LOG_STORE.get_or_init(|| DebugLogStore::new(MAX_LOG_ENTRIES))
}

#[derive(Default)]
struct FieldVisitor {
    message: Option<String>,
    extras: Vec<String>,
}

impl FieldVisitor {
    fn push_extra(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = Some(value);
        } else {
            self.extras.push(format!("{name}={value}"));
        }
    }

    fn finish(self) -> String {
        let mut out = self.message.unwrap_or_default();
        if !self.extras.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&self.extras.join(" "));
        }
        out
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.push_extra(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let mut buf = String::new();
        let _ = write!(&mut buf, "{value:?}");
        self.push_extra(field.name(), buf);
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.push_extra(field.name(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.push_extra(field.name(), value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.push_extra(field.name(), value.to_string());
    }

    fn record_f64(&mut self, field: &tracing::field::Field, value: f64) {
        self.push_extra(field.name(), format!("{value:.3}"));
    }

    fn record_error(
        &mut self,
        field: &tracing::field::Field,
        value: &(dyn std::error::Error + 'static),
    ) {
        self.push_extra(field.name(), value.to_string());
    }
}

struct DebugLogLayer;

impl<S: Subscriber> Layer<S> for DebugLogLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: LayerContext<'_, S>) {
        let meta = event.metadata();
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let message = visitor.finish();
        log_store().push(
            LogLevel::from_tracing(*meta.level()),
            meta.target().to_owned(),
            message,
        );
    }
}

fn is_workspace_target(target: &str) -> bool {
    WORKSPACE_TARGETS.iter().any(|prefix| {
        target == *prefix
            || target
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with("::"))
    })
}

fn should_capture(meta: &Metadata<'_>) -> bool {
    let level = *meta.level();
    if level <= Level::WARN {
        return true;
    }
    if !is_workspace_target(meta.target()) {
        return false;
    }
    if level == Level::TRACE {
        return log_store().trace_enabled();
    }
    true
}

pub fn init_tracing() {
    let _ = log_store();
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_filter(EnvFilter::from_default_env());
    let debug_layer = DebugLogLayer.with_filter(filter_fn(should_capture));
    let _ = tracing_subscriber::registry()
        .with(fmt_layer)
        .with(debug_layer)
        .try_init();
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameSnapshot {
    pub fps: f32,
    pub avg_frame_ms: f32,
    pub max_frame_ms: f32,
    pub total_frames: u64,
}

pub struct FrameTracker {
    started_at: Instant,
    timestamps: VecDeque<Instant>,
    durations_ms: VecDeque<f32>,
    pending_render_start: Option<Instant>,
    total_frames: u64,
}

impl FrameTracker {
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            timestamps: VecDeque::with_capacity(256),
            durations_ms: VecDeque::with_capacity(FRAME_DURATION_CAP),
            pending_render_start: None,
            total_frames: 0,
        }
    }

    pub fn begin_render(&mut self) {
        self.pending_render_start = Some(Instant::now());
    }

    pub fn end_paint(&mut self) {
        let now = Instant::now();
        self.timestamps.push_back(now);
        self.total_frames += 1;
        if let Some(start) = self.pending_render_start.take() {
            let ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
            if self.durations_ms.len() >= FRAME_DURATION_CAP {
                self.durations_ms.pop_front();
            }
            self.durations_ms.push_back(ms);
        }
        self.prune(now);
    }

    pub fn snapshot(&mut self) -> FrameSnapshot {
        let now = Instant::now();
        self.prune(now);
        let count = self.timestamps.len();
        let window_secs = if count >= 2 {
            self.started_at.elapsed().as_secs_f32().clamp(0.25, 1.0)
        } else {
            1.0
        };
        let fps = count as f32 / window_secs;
        let (avg_frame_ms, max_frame_ms) = if self.durations_ms.is_empty() {
            (0.0, 0.0)
        } else {
            let sum: f32 = self.durations_ms.iter().copied().sum();
            let max = self.durations_ms.iter().copied().fold(0.0_f32, f32::max);
            (sum / self.durations_ms.len() as f32, max)
        };
        FrameSnapshot {
            fps,
            avg_frame_ms,
            max_frame_ms,
            total_frames: self.total_frames,
        }
    }

    fn prune(&mut self, now: Instant) {
        let cutoff = Duration::from_secs(1);
        while let Some(&front) = self.timestamps.front() {
            if now.saturating_duration_since(front) > cutoff {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ResourceSnapshot {
    pub pid: u32,
    pub uptime_secs: u64,
    pub cpu_percent: f64,
    pub cpu_cores: usize,
    pub mem_phys_bytes: u64,
    pub mem_rss_bytes: u64,
    pub mem_virtual_bytes: u64,
    pub thread_count: u32,
}

pub struct ResourceSampler {
    pid: u32,
    started_at: Instant,
    last_wall: Instant,
    last_cpu_secs: f64,
    cpu_cores: usize,
}

impl ResourceSampler {
    pub fn new() -> Self {
        let now = Instant::now();
        let pid = std::process::id();
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        Self {
            pid,
            started_at: now,
            last_wall: now,
            last_cpu_secs: read_cpu_seconds().unwrap_or(0.0),
            cpu_cores,
        }
    }

    pub fn sample(&mut self) -> ResourceSnapshot {
        let now = Instant::now();
        let wall_dt = now.saturating_duration_since(self.last_wall).as_secs_f64();
        let cpu_secs = read_cpu_seconds().unwrap_or(self.last_cpu_secs);
        let cpu_percent = if wall_dt > 0.001 {
            ((cpu_secs - self.last_cpu_secs).max(0.0) / wall_dt) * 100.0
        } else {
            0.0
        };
        self.last_wall = now;
        self.last_cpu_secs = cpu_secs;

        let (mem_phys_bytes, mem_rss_bytes, mem_virtual_bytes, thread_count) =
            read_memory_and_threads(self.pid);

        ResourceSnapshot {
            pid: self.pid,
            uptime_secs: self.started_at.elapsed().as_secs(),
            cpu_percent,
            cpu_cores: self.cpu_cores,
            mem_phys_bytes,
            mem_rss_bytes,
            mem_virtual_bytes,
            thread_count,
        }
    }
}

#[cfg(unix)]
fn read_cpu_seconds() -> Option<f64> {
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut ru) != 0 {
            return None;
        }
        let user = ru.ru_utime.tv_sec as f64 + ru.ru_utime.tv_usec as f64 / 1_000_000.0;
        let sys = ru.ru_stime.tv_sec as f64 + ru.ru_stime.tv_usec as f64 / 1_000_000.0;
        Some(user + sys)
    }
}

#[cfg(target_os = "macos")]
fn read_memory_and_threads(pid: u32) -> (u64, u64, u64, u32) {
    let mut rss = 0_u64;
    let mut vms = 0_u64;
    let mut threads = 0_u32;
    unsafe {
        let mut task_info: libc::proc_taskinfo = std::mem::zeroed();
        let ret = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            (&mut task_info as *mut libc::proc_taskinfo).cast::<libc::c_void>(),
            std::mem::size_of::<libc::proc_taskinfo>() as i32,
        );
        if ret == std::mem::size_of::<libc::proc_taskinfo>() as i32 {
            rss = task_info.pti_resident_size;
            vms = task_info.pti_virtual_size;
            threads = task_info.pti_threadnum.max(0) as u32;
        }

        let mut phys = 0_u64;
        let mut ri_v4: libc::rusage_info_v4 = std::mem::zeroed();
        if libc::proc_pid_rusage(
            pid as i32,
            libc::RUSAGE_INFO_V4,
            (&mut ri_v4 as *mut libc::rusage_info_v4).cast::<libc::rusage_info_t>(),
        ) == 0
            && ri_v4.ri_phys_footprint > 0
        {
            phys = ri_v4.ri_phys_footprint;
        } else {
            let mut ri_v2: libc::rusage_info_v2 = std::mem::zeroed();
            if libc::proc_pid_rusage(
                pid as i32,
                libc::RUSAGE_INFO_V2,
                (&mut ri_v2 as *mut libc::rusage_info_v2).cast::<libc::rusage_info_t>(),
            ) == 0
                && ri_v2.ri_phys_footprint > 0
            {
                phys = ri_v2.ri_phys_footprint;
            }
        }

        if phys == 0 {
            phys = rss;
        }
        (phys, rss, vms, threads.max(1))
    }
}

#[cfg(windows)]
fn read_cpu_seconds() -> Option<f64> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut user = FILETIME::default();
    let mut kernel = FILETIME::default();
    // Times are cumulative in units of 100 ns. The process pseudo-handle is borrowed.
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return None;
    }
    let ticks = |time: FILETIME| ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
    Some((ticks(user) + ticks(kernel)) as f64 / 10_000_000.0)
}

#[cfg(windows)]
fn read_memory_and_threads(pid: u32) -> (u64, u64, u64, u32) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::GetCurrentProcess,
        },
    };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut threads = 0;
    // GetProcessMemoryInfo accepts the extended layout when cb matches its size.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut memory).cast(),
            size_of_val(&memory) as u32,
        );
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot != INVALID_HANDLE_VALUE {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut found = Process32FirstW(snapshot, &mut entry);
            while found != 0 {
                if entry.th32ProcessID == pid {
                    threads = entry.cntThreads;
                    break;
                }
                found = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
    }
    (
        memory.PrivateUsage as u64,
        memory.WorkingSetSize as u64,
        memory.PagefileUsage as u64,
        threads,
    )
}

#[cfg(all(windows, test))]
#[test]
fn windows_process_metrics_are_available() {
    assert!(read_cpu_seconds().is_some());
    let (_, resident, _, threads) = read_memory_and_threads(std::process::id());
    assert!(resident > 0 && threads > 0);
}

#[cfg(all(unix, not(target_os = "macos")))]
fn read_memory_and_threads(_pid: u32) -> (u64, u64, u64, u32) {
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        let rss = if libc::getrusage(libc::RUSAGE_SELF, &mut ru) == 0 {
            (ru.ru_maxrss.max(0) as u64).saturating_mul(1024)
        } else {
            0
        };
        (rss, rss, rss, 1)
    }
}

pub fn format_compact_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b < KIB {
        format!("{bytes}B")
    } else if b < MIB {
        format!("{:.0}K", b / KIB)
    } else if b < GIB {
        format!("{:.1}M", b / MIB)
    } else {
        format!("{:.2}G", b / GIB)
    }
}

pub fn format_uptime(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RuntimeStats {
    pub tabs: usize,
    pub panes: usize,
    pub file_tabs: usize,
    pub mounts: usize,
    pub viewport_w: u32,
    pub viewport_h: u32,
    pub scale_factor: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DebugCommand {
    Toggle,
    Vsync,
    All,
    Info,
    Warn,
    Error,
    Trace,
    Search,
    ClearSearch,
    Reverse,
    Pause,
    Previous,
    Next,
    Copy,
    Clear,
    CopySelection,
    CloseDetail,
}

pub enum DebugMonitorEvent {
    DisableDebug,
}

impl gpui::EventEmitter<DebugMonitorEvent> for DebugMonitor {}

pub struct DebugMonitor {
    tracker: Arc<Mutex<FrameTracker>>,
    runtime: Arc<Mutex<RuntimeStats>>,
    sampler: ResourceSampler,
    resources: ResourceSnapshot,
    frames: FrameSnapshot,
    fps_history: Vec<f64>,
    cpu_history: Vec<f64>,
    mem_history: Vec<f64>,
    vsync_probe: bool,
    expanded: bool,
    paused: bool,
    level_filter: LogFilter,
    newest_first: bool,
    search_input: Entity<TextInput>,
    search_query: String,
    log_counts: LogCounts,
    filtered_logs: Vec<LogEntry>,
    last_log_seq: u64,
    selected_seq: Option<u64>,
    log_scroll: gpui::UniformListScrollHandle,
    copied_until: Option<Instant>,
    _poll_task: gpui::Task<()>,
}

impl DebugMonitor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let weak = cx.entity().downgrade();
        let search_input = cx.new(|cx| {
            let weak_change = weak.clone();
            TextInput::new("搜索日志…", cx).on_change(move |val, _window, cx| {
                let query = val.to_owned();
                if let Some(entity) = weak_change.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.search_query = query;
                        this.refresh_logs();
                        cx.notify();
                    });
                }
            })
        });

        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this
                    .update(cx, |s, cx| {
                        s.tick();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let mut this = Self {
            tracker: Arc::new(Mutex::new(FrameTracker::new())),
            runtime: Arc::new(Mutex::new(RuntimeStats::default())),
            sampler: ResourceSampler::new(),
            resources: ResourceSnapshot::default(),
            frames: FrameSnapshot::default(),
            fps_history: vec![0.0; SPARKLINE_POINTS],
            cpu_history: vec![0.0; SPARKLINE_POINTS],
            mem_history: vec![0.0; SPARKLINE_POINTS],
            vsync_probe: false,
            expanded: false,
            paused: false,
            level_filter: LogFilter::All,
            newest_first: true,
            search_input,
            search_query: String::new(),
            log_counts: LogCounts::default(),
            filtered_logs: Vec::new(),
            last_log_seq: 0,
            selected_seq: None,
            log_scroll: Default::default(),
            copied_until: None,
            _poll_task: poll_task,
        };
        this.tick();
        this.refresh_logs();
        this
    }

    pub fn tracker(&self) -> Arc<Mutex<FrameTracker>> {
        Arc::clone(&self.tracker)
    }

    pub fn runtime(&self) -> Arc<Mutex<RuntimeStats>> {
        Arc::clone(&self.runtime)
    }

    pub fn vsync_probe(&self) -> bool {
        self.vsync_probe
    }

    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    pub fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        if self.expanded {
            self.refresh_logs();
        }
        cx.notify();
    }

    pub fn collapse(&mut self, cx: &mut Context<Self>) {
        if self.expanded {
            self.expanded = false;
            cx.notify();
        }
    }

    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.expanded
            && self
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    }

    pub fn clear_search(&mut self, cx: &mut Context<Self>) -> bool {
        if self.search_query.is_empty() && self.search_input.read(cx).value().is_empty() {
            return false;
        }
        self.search_query.clear();
        self.search_input.update(cx, |input, cx| input.clear(cx));
        self.refresh_logs();
        cx.notify();
        true
    }

    pub(crate) fn run_command(
        &mut self,
        cmd: DebugCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use DebugCommand::*;
        if self.search_input.read(cx).composing() {
            return;
        }
        match cmd {
            Toggle => return self.toggle_expanded(cx),
            Search => {
                if !self.expanded {
                    self.toggle_expanded(cx);
                }
                self.search_input
                    .update(cx, |input, cx| input.focus_and_select(None, w, cx));
            }
            _ if !self.expanded => return,
            ClearSearch => {
                self.clear_search(cx);
            }
            Vsync => self.vsync_probe = !self.vsync_probe,
            Trace => log_store().set_trace_enabled(!log_store().trace_enabled()),
            All | Info | Warn | Error => {
                self.level_filter = match cmd {
                    All => LogFilter::All,
                    Info => LogFilter::InfoPlus,
                    Warn => LogFilter::WarnPlus,
                    _ => LogFilter::ErrorOnly,
                };
                self.refresh_logs();
            }
            Reverse => {
                self.newest_first = !self.newest_first;
                self.refresh_logs();
            }
            Pause => {
                self.paused = !self.paused;
                if !self.paused {
                    self.refresh_logs();
                }
            }
            Previous | Next => {
                let Some(idx) =
                    adjacent_entry(&self.filtered_logs, self.selected_seq, cmd == Previous)
                else {
                    return;
                };
                self.selected_seq = Some(self.filtered_logs[idx].seq);
                self.log_scroll
                    .scroll_to_item(idx, gpui::ScrollStrategy::Nearest);
            }
            Copy | CopySelection => {
                let text = if cmd == CopySelection {
                    let Some(entry) = self
                        .filtered_logs
                        .iter()
                        .find(|e| Some(e.seq) == self.selected_seq)
                    else {
                        return;
                    };
                    entry.format_line()
                } else {
                    if self.filtered_logs.is_empty() {
                        return;
                    }
                    self.filtered_logs
                        .iter()
                        .map(LogEntry::format_line)
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.copied_until = Some(Instant::now() + Duration::from_secs(2));
            }
            CloseDetail => self.selected_seq = None,
            Clear => {
                log_store().clear();
                self.selected_seq = None;
                self.refresh_logs();
            }
        }
        cx.notify();
    }

    fn tick(&mut self) {
        self.resources = self.sampler.sample();
        self.frames = self
            .tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot();
        push_series(&mut self.fps_history, self.frames.fps as f64);
        push_series(&mut self.cpu_history, self.resources.cpu_percent);
        push_series(
            &mut self.mem_history,
            self.resources.mem_phys_bytes as f64 / (1024.0 * 1024.0),
        );
        let store = log_store();
        self.log_counts = store.counts();
        if !self.paused && self.last_log_seq != store.seq() {
            self.refresh_logs();
        }
        if self
            .copied_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.copied_until = None;
        }
    }

    fn refresh_logs(&mut self) {
        let (seq, counts, entries) =
            log_store().snapshot_filtered(self.level_filter, &self.search_query, self.newest_first);
        self.last_log_seq = seq;
        self.log_counts = counts;
        self.filtered_logs = entries;
        if let Some(sel) = self.selected_seq
            && !self.filtered_logs.iter().any(|e| e.seq == sel)
        {
            self.selected_seq = None;
        }
    }

    fn status_color(&self) -> gpui::Rgba {
        if self.log_counts.error > 0 {
            theme::accent_red()
        } else if self.log_counts.warn > 0
            || self.resources.cpu_percent >= 50.0
            || self.frames.avg_frame_ms >= 16.6
        {
            theme::accent_amber()
        } else {
            theme::accent_green()
        }
    }

    fn fps_color(&self) -> gpui::Rgba {
        if self.vsync_probe {
            if self.frames.fps >= 55.0 {
                theme::accent_green()
            } else if self.frames.fps >= 30.0 {
                theme::accent_amber()
            } else {
                theme::accent_red()
            }
        } else if self.frames.avg_frame_ms >= 16.6 {
            theme::accent_red()
        } else if self.frames.avg_frame_ms >= 8.0 {
            theme::accent_amber()
        } else {
            theme::accent_green()
        }
    }

    fn cpu_color(&self) -> gpui::Rgba {
        if self.resources.cpu_percent >= 60.0 {
            theme::accent_red()
        } else if self.resources.cpu_percent >= 25.0 {
            theme::accent_amber()
        } else {
            theme::accent_cyan()
        }
    }

    fn render_log_row(
        &self,
        row_idx: usize,
        entry: LogEntry,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let seq = entry.seq;
        let level_color = entry.level.color();
        let time = entry.short_time();
        let badge = entry.level.badge();
        let target = entry.short_target().to_owned();
        let msg = entry.message;
        div()
            .id(("dbg-log", row_idx))
            .w_full()
            .h(px(22.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .font_family(theme::mono_font())
            .text_size(px(11.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::bg_selected()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::bg_hover())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.selected_seq = if this.selected_seq == Some(seq) {
                        None
                    } else {
                        Some(seq)
                    };
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(76.))
                    .text_color(theme::text_muted())
                    .child(time),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(28.))
                    .text_center()
                    .rounded(px(3.))
                    .bg(theme::bg_elevated())
                    .text_size(px(9.5))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(level_color)
                    .child(badge),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(74.))
                    .truncate()
                    .text_color(theme::text_secondary())
                    .child(target),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if entry.level >= LogLevel::Warn {
                        level_color
                    } else {
                        theme::text_primary()
                    })
                    .child(msg),
            )
    }
}

fn adjacent_entry(logs: &[LogEntry], selected: Option<u64>, previous: bool) -> Option<usize> {
    let last = logs.len().checked_sub(1)?;
    // A new log may have arrived ahead of the selected row since the last key.
    let current = selected.and_then(|seq| logs.iter().position(|e| e.seq == seq));
    Some(if previous {
        current.map_or(last, |i| i.saturating_sub(1))
    } else {
        current.map_or(0, |i| (i + 1).min(last))
    })
}

fn push_series(series: &mut Vec<f64>, val: f64) {
    if series.is_empty() {
        return;
    }
    series.rotate_left(1);
    if let Some(last) = series.last_mut() {
        *last = val.max(0.0);
    }
}

fn filter_chip(
    id: &'static str,
    label: String,
    active: bool,
    active_color: gpui::Rgba,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(10.5))
        .font_family(theme::mono_font())
        .border_1()
        .when(active, |d| {
            d.bg(theme::bg_selected())
                .border_color(rgba(0x22d3ee66))
                .text_color(active_color)
        })
        .when(!active, |d| {
            d.bg(theme::bg_elevated())
                .border_color(theme::border())
                .text_color(theme::text_secondary())
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
        })
        .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
            cx.stop_propagation();
            on_click(ev, w, cx);
        })
        .child(label)
}

fn metric_card(
    title: &'static str,
    value: String,
    value_color: gpui::Rgba,
    sub: String,
    sparkline: impl IntoElement,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .p(px(8.))
        .rounded(px(6.))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_muted())
                        .child(title),
                )
                .child(
                    div()
                        .font_family(theme::mono_font())
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(value_color)
                        .truncate()
                        .child(value),
                ),
        )
        .child(
            div()
                .text_size(px(10.))
                .font_family(theme::mono_font())
                .text_color(theme::text_secondary())
                .truncate()
                .child(sub),
        )
        .child(div().pt(px(2.)).child(sparkline))
}

pub fn toolbar_pill(monitor: &Entity<DebugMonitor>, compact: bool, cx: &App) -> impl IntoElement {
    let m = monitor.read(cx);
    let expanded = m.expanded;
    let status_color = m.status_color();
    let fps_color = m.fps_color();
    let cpu_color = m.cpu_color();
    let fps = m.frames.fps.round() as u32;
    let cpu = m.resources.cpu_percent;
    let mem = format_compact_bytes(m.resources.mem_phys_bytes);
    let (log_label, log_color) = if m.log_counts.error > 0 {
        (format!("ERR {}", m.log_counts.error), theme::accent_red())
    } else if m.log_counts.warn > 0 {
        (format!("WRN {}", m.log_counts.warn), theme::accent_amber())
    } else {
        (
            format!("LOG {}", m.log_counts.total),
            theme::text_secondary(),
        )
    };
    let chevron = if expanded { "▴" } else { "▾" };
    let border_color = if expanded {
        theme::border_glow()
    } else if m.log_counts.error > 0 {
        rgba(0xef444480)
    } else {
        theme::border_strong()
    };
    let toggle_target = monitor.clone();

    div()
        .id("debug-pill")
        .role(gpui::Role::Button)
        .aria_label(tr("Debug 监控与日志"))
        .aria_expanded(expanded)
        .tooltip(crate::terminal::hint(format!(
            "{fps} FPS  ·  CPU {cpu:.1}%  ·  {mem}  ·  {log_label}"
        )))
        .flex_none()
        .h(px(26.))
        .px(px(8.))
        .rounded(px(6.))
        .bg(if expanded {
            theme::bg_elevated()
        } else {
            theme::bg_base()
        })
        .border_1()
        .border_color(border_color)
        .flex()
        .items_center()
        .gap(px(5.))
        .cursor_pointer()
        .font_family(theme::mono_font())
        .text_size(px(11.))
        .hover(|s| s.bg(theme::bg_hover()))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            toggle_target.update(cx, |mon, cx| mon.toggle_expanded(cx));
        })
        .child(div().size(px(6.)).rounded_full().bg(status_color))
        .child(div().text_color(fps_color).child(format!("{fps:>3} FPS")))
        .when(!compact, |d| {
            d.child(div().text_color(theme::text_muted()).child("·"))
                .child(div().text_color(cpu_color).child(format!("CPU {cpu:.1}%")))
                .child(div().text_color(theme::text_muted()).child("·"))
                .child(div().text_color(theme::text_primary()).child(mem))
                .child(div().text_color(theme::text_muted()).child("·"))
                .child(div().text_color(log_color).child(log_label))
        })
        .child(div().text_color(theme::text_muted()).child(chevron))
}

impl Render for DebugMonitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let panel_w = px(620.).min((vp.width - px(20.)).max(px(360.)));
        let panel_h = (vp.height - px(78.)).clamp(px(340.), px(560.));
        let runtime = *self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let trace_on = log_store().trace_enabled();
        let row_count = self.filtered_logs.len();
        let copied = self
            .copied_until
            .is_some_and(|until| Instant::now() < until);
        let selected_entry = self
            .selected_seq
            .and_then(|seq| self.filtered_logs.iter().find(|e| e.seq == seq).cloned());

        let command = |cmd| {
            cx.listener(move |this, _: &gpui::MouseDownEvent, w, cx| {
                this.run_command(cmd, w, cx);
            })
        };
        let header = div()
            .h(px(34.))
            .flex_none()
            .px(px(12.))
            .bg(theme::bg_surface())
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().size(px(7.)).rounded_full().bg(self.status_color()))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child(tr("Debug 监控与日志")),
            )
            .child(
                div()
                    .font_family(theme::mono_font())
                    .text_size(px(10.5))
                    .text_color(theme::text_muted())
                    .child(format!(
                        "PID {} · {}",
                        self.resources.pid,
                        format_uptime(self.resources.uptime_secs)
                    )),
            )
            .child(div().flex_1())
            .child(tiny_btn(
                "debug-vsync-toggle",
                if self.vsync_probe {
                    tr("连续测帧")
                } else {
                    tr("按需渲染")
                },
                command(DebugCommand::Vsync),
            ))
            .child(tiny_btn(
                "debug-collapse",
                tr("收起"),
                cx.listener(|this, _, _, cx| {
                    this.collapse(cx);
                }),
            ))
            .child(tiny_btn(
                "debug-disable",
                tr("关闭 Debug"),
                cx.listener(|_, _, _, cx| {
                    cx.emit(DebugMonitorEvent::DisableDebug);
                }),
            ));

        let cards = div()
            .flex_none()
            .p(px(10.))
            .bg(theme::bg_sidebar())
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .gap(px(8.))
            .child(metric_card(
                "FPS",
                format!("{:.0} FPS", self.frames.fps),
                self.fps_color(),
                tf!(
                    "帧 {:.1}ms · 峰 {:.1}ms",
                    "Frame {:.1}ms · Peak {:.1}ms",
                    self.frames.avg_frame_ms,
                    self.frames.max_frame_ms
                ),
                metric_sparkline(
                    self.fps_history.clone(),
                    theme::accent_green(),
                    rgba(0x10b98130),
                    rgba(0x10b98100),
                    60.0,
                    px(126.),
                    px(22.),
                ),
            ))
            .child(metric_card(
                "CPU",
                format!("{:.1}%", self.resources.cpu_percent),
                self.cpu_color(),
                tf!(
                    "{} 线程 · {} 核",
                    "{} threads · {} cores",
                    self.resources.thread_count,
                    self.resources.cpu_cores
                ),
                metric_sparkline(
                    self.cpu_history.clone(),
                    theme::accent_amber(),
                    rgba(0xf59e0b30),
                    rgba(0xf59e0b00),
                    100.0,
                    px(126.),
                    px(22.),
                ),
            ))
            .child(metric_card(
                tr("内存"),
                theme::format_bytes(self.resources.mem_phys_bytes),
                theme::accent_cyan(),
                format!(
                    "RSS {} · VM {}",
                    format_compact_bytes(self.resources.mem_rss_bytes),
                    format_compact_bytes(self.resources.mem_virtual_bytes)
                ),
                metric_sparkline(
                    self.mem_history.clone(),
                    theme::accent_blue(),
                    rgba(0x3b82f630),
                    rgba(0x3b82f600),
                    64.0,
                    px(126.),
                    px(22.),
                ),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_muted())
                            .child(tr("运行态")),
                    )
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .text_size(px(11.))
                            .text_color(theme::text_primary())
                            .truncate()
                            .child(tf!(
                                "{} 标签 / {} 分屏",
                                "{} tabs / {} panes",
                                runtime.tabs,
                                runtime.panes
                            )),
                    )
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .text_size(px(10.))
                            .text_color(theme::text_secondary())
                            .truncate()
                            .child(tf!(
                                "SFTP {} · 挂载 {}",
                                "SFTP {} · Mounts {}",
                                runtime.file_tabs,
                                runtime.mounts
                            )),
                    )
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .text_size(px(10.))
                            .text_color(theme::text_muted())
                            .truncate()
                            .child(tf!(
                                "{}×{} @{:.0}x · {}帧",
                                "{}×{} @{:.0}x · {} frames",
                                runtime.viewport_w,
                                runtime.viewport_h,
                                runtime.scale_factor,
                                self.frames.total_frames
                            )),
                    ),
            );

        let log_controls = div()
            .flex_none()
            .px(px(10.))
            .py(px(6.))
            .bg(theme::bg_surface())
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(filter_chip(
                        "dbg-filter-all",
                        tf!("全部 {}", "All {}", self.log_counts.total),
                        self.level_filter == LogFilter::All,
                        theme::accent_cyan(),
                        command(DebugCommand::All),
                    ))
                    .child(filter_chip(
                        "dbg-filter-info",
                        "INFO+".into(),
                        self.level_filter == LogFilter::InfoPlus,
                        theme::accent_cyan(),
                        command(DebugCommand::Info),
                    ))
                    .child(filter_chip(
                        "dbg-filter-warn",
                        format!("WARN+ {}", self.log_counts.warn),
                        self.level_filter == LogFilter::WarnPlus,
                        theme::accent_amber(),
                        command(DebugCommand::Warn),
                    ))
                    .child(filter_chip(
                        "dbg-filter-err",
                        format!("ERR {}", self.log_counts.error),
                        self.level_filter == LogFilter::ErrorOnly,
                        theme::accent_red(),
                        command(DebugCommand::Error),
                    ))
                    .child(div().flex_1())
                    .child(filter_chip(
                        "dbg-trace-toggle",
                        if trace_on {
                            tr("TRACE 开").into()
                        } else {
                            tr("TRACE 关").into()
                        },
                        trace_on,
                        theme::accent_cyan(),
                        command(DebugCommand::Trace),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                    .child(tiny_btn(
                        "dbg-order",
                        if self.newest_first {
                            tr("新→旧")
                        } else {
                            tr("旧→新")
                        },
                        command(DebugCommand::Reverse),
                    ))
                    .child(tiny_btn(
                        "dbg-pause",
                        if self.paused {
                            tr("继续")
                        } else {
                            tr("暂停")
                        },
                        command(DebugCommand::Pause),
                    ))
                    .child(tiny_btn(
                        "dbg-copy",
                        if copied {
                            tr("已复制")
                        } else {
                            tr("复制")
                        },
                        command(DebugCommand::Copy),
                    ))
                    .child(tiny_btn(
                        "dbg-clear",
                        tr("清空"),
                        command(DebugCommand::Clear),
                    )),
            );

        let log_body = div()
            .flex_1()
            .min_h_0()
            .bg(theme::bg_base())
            .when(row_count == 0, |d| {
                d.flex().items_center().justify_center().child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(tr("暂无匹配的日志记录")),
                )
            })
            .when(row_count > 0, |d| {
                d.child(
                    uniform_list(
                        "debug-log-list",
                        row_count,
                        cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                            range
                                .filter_map(|idx| {
                                    let entry = this.filtered_logs.get(idx)?.clone();
                                    let selected = this.selected_seq == Some(entry.seq);
                                    Some(this.render_log_row(idx, entry, selected, cx))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.log_scroll)
                    .size_full(),
                )
            });

        let detail = selected_entry.map(|entry| {
            let badge_color = entry.level.color();
            div()
                .flex_none()
                .max_h(px(96.))
                .px(px(10.))
                .py(px(8.))
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_family(theme::mono_font())
                        .text_size(px(10.5))
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(entry.timestamp.format("%Y-%m-%d %H:%M:%S%.3f").to_string()),
                        )
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(badge_color)
                                .child(entry.level.badge()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(theme::text_secondary())
                                .child(entry.target),
                        )
                        .child(tiny_btn(
                            "dbg-copy-entry",
                            tr("复制此条"),
                            command(DebugCommand::CopySelection),
                        ))
                        .child(tiny_btn(
                            "dbg-close-detail",
                            "×",
                            command(DebugCommand::CloseDetail),
                        )),
                )
                .child(
                    div()
                        .id("dbg-detail-msg")
                        .overflow_y_scroll()
                        .max_h(px(54.))
                        .font_family(theme::mono_font())
                        .text_size(px(11.))
                        .text_color(theme::text_primary())
                        .child(SharedString::from(entry.message)),
                )
        });

        div()
            .id("debug-dropdown")
            .absolute()
            .top(px(42.))
            .right(px(10.))
            .occlude()
            .w(panel_w)
            .h(panel_h)
            .rounded(px(10.))
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .bg(theme::bg_surface())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(cards)
            .child(log_controls)
            .child(log_body)
            .when_some(detail, |d, el| d.child(el))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_selection_tracks_log_identity_across_updates() {
        let store = DebugLogStore::new(3);
        assert_eq!(adjacent_entry(&[], None, false), None);
        store.push(LogLevel::Info, "app_gpui".into(), "first".into());
        store.push(LogLevel::Info, "app_gpui".into(), "second".into());
        let (_, _, logs) = store.snapshot_filtered(LogFilter::All, "", true);
        let selected = logs[0].seq;
        store.push(LogLevel::Info, "app_gpui".into(), "third".into());
        let (_, _, logs) = store.snapshot_filtered(LogFilter::All, "", true);
        assert_eq!(adjacent_entry(&logs, None, true), Some(2));
        assert_eq!(adjacent_entry(&logs, Some(selected), true), Some(0));
        assert_eq!(adjacent_entry(&logs, Some(selected), false), Some(2));
    }

    #[test]
    fn log_store_evicts_updates_counts_and_filters() {
        let store = DebugLogStore::new(3);
        store.push(LogLevel::Info, "app_gpui".into(), "boot ok".into());
        store.push(LogLevel::Warn, "core_vfs".into(), "slow nfs".into());
        store.push(LogLevel::Error, "proto_sftp".into(), "auth failed".into());
        assert_eq!(
            store.counts(),
            LogCounts {
                total: 3,
                warn: 1,
                error: 1
            }
        );

        // Push a 4th entry; oldest Info entry is evicted.
        store.push(LogLevel::Debug, "app_gpui".into(), "tick debug".into());
        assert_eq!(
            store.counts(),
            LogCounts {
                total: 3,
                warn: 1,
                error: 1
            }
        );

        // Evict Warn entry.
        store.push(LogLevel::Info, "core_pool".into(), "pool ready".into());
        assert_eq!(
            store.counts(),
            LogCounts {
                total: 3,
                warn: 0,
                error: 1
            }
        );

        let (_, _, newest) = store.snapshot_filtered(LogFilter::All, "", true);
        assert_eq!(newest.len(), 3);
        assert_eq!(newest[0].message, "pool ready");
        assert_eq!(newest[2].message, "auth failed");

        let (_, _, errs) = store.snapshot_filtered(LogFilter::ErrorOnly, "", false);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].target, "proto_sftp");

        let (_, _, searched) = store.snapshot_filtered(LogFilter::All, "POOL", false);
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].message, "pool ready");

        store.clear();
        assert_eq!(store.counts(), LogCounts::default());
        assert!(
            store
                .snapshot_filtered(LogFilter::All, "", true)
                .2
                .is_empty()
        );
    }

    #[test]
    fn frame_tracker_tracks_fps_and_ignores_cached_paints() {
        let mut tracker = FrameTracker::new();
        tracker.begin_render();
        std::thread::sleep(Duration::from_millis(2));
        tracker.end_paint();
        // Paint without begin_render should still count as a frame but not add a duration sample.
        tracker.end_paint();

        let snap = tracker.snapshot();
        assert_eq!(snap.total_frames, 2);
        assert!(snap.fps > 0.0);
        assert!(snap.avg_frame_ms >= 1.0);
        assert_eq!(tracker.durations_ms.len(), 1);
    }

    #[test]
    fn resource_sampler_reads_live_process_metrics() {
        let mut sampler = ResourceSampler::new();
        let snap = sampler.sample();
        assert_eq!(snap.pid, std::process::id());
        assert!(snap.mem_rss_bytes > 0);
        assert!(snap.mem_phys_bytes > 0);
        assert!(snap.cpu_percent >= 0.0);
        assert!(snap.cpu_cores >= 1);
        assert!(snap.thread_count >= 1);
    }

    #[test]
    fn format_helpers_produce_compact_output() {
        assert_eq!(format_compact_bytes(512), "512B");
        assert_eq!(format_compact_bytes(2048), "2K");
        assert_eq!(format_compact_bytes(88 * 1024 * 1024), "88.0M");
        assert_eq!(format_compact_bytes(1536 * 1024 * 1024), "1.50G");
        assert_eq!(format_uptime(0), "00:00");
        assert_eq!(format_uptime(75), "01:15");
        assert_eq!(format_uptime(3661), "01:01:01");
    }

    #[test]
    fn workspace_target_matching_is_precise() {
        assert!(is_workspace_target("app_gpui"));
        assert!(is_workspace_target("app_gpui::sftp"));
        assert!(is_workspace_target("core_vfs::mount"));
        assert!(!is_workspace_target("app_gpui_other"));
        assert!(!is_workspace_target("hyper::client"));
    }
}
