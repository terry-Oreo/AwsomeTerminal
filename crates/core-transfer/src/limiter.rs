use async_trait::async_trait;
use core_model::{CoreError, CoreResult};
use core_proto::RateLimiter;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

/// Token-bucket bandwidth limiter supporting dynamic runtime rate adjustment (`0` = unlimited).
pub struct TokenBucketLimiter {
    bytes_per_sec: AtomicU64,
    state: Mutex<BucketState>,
}

impl TokenBucketLimiter {
    pub fn new(bytes_per_sec: Option<u64>) -> Self {
        let rate = bytes_per_sec.unwrap_or(0);
        Self {
            bytes_per_sec: AtomicU64::new(rate),
            state: Mutex::new(BucketState {
                tokens: rate as f64,
                last_refill: Instant::now(),
            }),
        }
    }

    pub fn set_bytes_per_sec(&self, bytes_per_sec: Option<u64>) {
        self.bytes_per_sec
            .store(bytes_per_sec.unwrap_or(0), Ordering::Relaxed);
    }

    pub fn bytes_per_sec(&self) -> Option<u64> {
        match self.bytes_per_sec.load(Ordering::Relaxed) {
            0 => None,
            v => Some(v),
        }
    }
}

#[async_trait]
impl RateLimiter for TokenBucketLimiter {
    async fn acquire(&self, bytes: usize, cancel: &CancellationToken) -> CoreResult<()> {
        let mut remaining = bytes as f64;
        loop {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let rate = self.bytes_per_sec.load(Ordering::Relaxed);
            if rate == 0 || remaining <= 0.0 {
                return Ok(());
            }
            let rate_f = rate as f64;
            let burst_cap = (rate_f * 0.5).max(bytes as f64);

            let wait_dur = {
                let mut st = self.state.lock().await;
                let now = Instant::now();
                let elapsed = now.duration_since(st.last_refill).as_secs_f64();
                st.last_refill = now;
                st.tokens = (st.tokens + elapsed * rate_f).min(burst_cap);

                if st.tokens >= remaining {
                    st.tokens -= remaining;
                    return Ok(());
                }
                if st.tokens > 0.0 {
                    remaining -= st.tokens;
                    st.tokens = 0.0;
                }
                let needed_secs = (remaining / rate_f).min(0.25);
                Duration::from_secs_f64(needed_secs.max(0.005))
            };

            tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                _ = tokio::time::sleep(wait_dur) => {}
            }
        }
    }
}
