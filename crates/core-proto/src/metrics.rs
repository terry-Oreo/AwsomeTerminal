use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Lock-free transfer metrics updated in hot I/O loops and sampled at VSync (60-120Hz) by UI.
#[derive(Debug)]
pub struct TransferMetrics {
    bytes_transferred: AtomicU64,
    total_bytes: AtomicU64,
    files_completed: AtomicU64,
    files_total: AtomicU64,
    started_at_ms: AtomicU64,
    paused: AtomicBool,
    resume: tokio::sync::Notify,
}

impl Default for TransferMetrics {
    fn default() -> Self {
        Self::new(0)
    }
}

impl TransferMetrics {
    pub fn new(total_bytes: u64) -> Self {
        Self {
            bytes_transferred: AtomicU64::new(0),
            total_bytes: AtomicU64::new(total_bytes),
            files_completed: AtomicU64::new(0),
            files_total: AtomicU64::new(1),
            started_at_ms: AtomicU64::new(now_ms()),
            paused: AtomicBool::new(false),
            resume: tokio::sync::Notify::new(),
        }
    }

    pub fn add_bytes(&self, n: u64) {
        self.bytes_transferred.fetch_add(n, Ordering::Relaxed);
    }

    pub fn set_bytes_transferred(&self, bytes: u64) {
        self.bytes_transferred.store(bytes, Ordering::Relaxed);
    }

    pub fn set_total_bytes(&self, total: u64) {
        self.total_bytes.store(total, Ordering::Relaxed);
    }

    pub fn inc_files_completed(&self) {
        self.files_completed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn set_files_total(&self, total: u64) {
        self.files_total.store(total, Ordering::Relaxed);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        if !paused {
            self.resume.notify_waiters();
        }
    }

    /// Pause at chunk boundaries. In-flight requests are allowed to drain.
    pub async fn wait_ready(
        &self,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> core_model::CoreResult<()> {
        loop {
            let resumed = self.resume.notified();
            if cancel.is_cancelled() {
                return Err(core_model::CoreError::Cancelled);
            }
            if !self.is_paused() {
                return Ok(());
            }
            tokio::select! {
                _=resumed=>{},
                _=cancel.cancelled()=>return Err(core_model::CoreError::Cancelled),
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> TransferSnapshot {
        TransferSnapshot {
            bytes_transferred: self.bytes_transferred.load(Ordering::Relaxed),
            total_bytes: self.total_bytes.load(Ordering::Relaxed),
            files_completed: self.files_completed.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            started_at_ms: self.started_at_ms.load(Ordering::Relaxed),
            paused: self.paused.load(Ordering::Acquire),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferSnapshot {
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub files_completed: u64,
    pub files_total: u64,
    pub started_at_ms: u64,
    pub paused: bool,
}

impl TransferSnapshot {
    pub fn progress_fraction(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.bytes_transferred as f64 / self.total_bytes as f64).clamp(0.0, 1.0)
        }
    }
}

/// Exponential moving average speed & ETA calculator sampled by UI frames.
#[derive(Debug, Clone)]
pub struct SpeedMeter {
    alpha: f64,
    last_bytes: u64,
    last_sample_ms: u64,
    ema_bps: f64,
}

impl SpeedMeter {
    pub fn new() -> Self {
        Self {
            alpha: 0.3,
            last_bytes: 0,
            last_sample_ms: now_ms(),
            ema_bps: 0.0,
        }
    }

    /// Samples a `TransferSnapshot` and returns `(bytes_per_sec, eta_seconds)`.
    pub fn sample(&mut self, snap: &TransferSnapshot) -> (f64, Option<u64>) {
        let now = now_ms();
        let dt_ms = now.saturating_sub(self.last_sample_ms);
        if dt_ms >= 100 {
            let delta_bytes = snap.bytes_transferred.saturating_sub(self.last_bytes);
            let instant_bps = (delta_bytes as f64) * 1000.0 / (dt_ms as f64);
            if self.ema_bps == 0.0 {
                self.ema_bps = instant_bps;
            } else {
                self.ema_bps = self.alpha * instant_bps + (1.0 - self.alpha) * self.ema_bps;
            }
            self.last_bytes = snap.bytes_transferred;
            self.last_sample_ms = now;
        }
        let eta = if self.ema_bps > 1.0 && snap.total_bytes > snap.bytes_transferred {
            let remaining = (snap.total_bytes - snap.bytes_transferred) as f64;
            Some((remaining / self.ema_bps).ceil() as u64)
        } else {
            None
        };
        (self.ema_bps, eta)
    }
}

impl Default for SpeedMeter {
    fn default() -> Self {
        Self::new()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn pause_resume_and_cancel() {
        let metrics = TransferMetrics::new(32);
        let cancel = tokio_util::sync::CancellationToken::new();
        metrics.set_paused(true);
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(20),
                metrics.wait_ready(&cancel)
            )
            .await
            .is_err()
        );
        metrics.set_paused(false);
        metrics.wait_ready(&cancel).await.unwrap();
        metrics.set_paused(true);
        cancel.cancel();
        assert!(metrics.wait_ready(&cancel).await.is_err());
    }
}
