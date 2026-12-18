use async_trait::async_trait;
use core_model::CoreResult;
use tokio_util::sync::CancellationToken;

/// Bandwidth throttle interface used inside pipelined SFTP loops.
#[async_trait]
pub trait RateLimiter: Send + Sync {
    async fn acquire(&self, bytes: usize, cancel: &CancellationToken) -> CoreResult<()>;
}
