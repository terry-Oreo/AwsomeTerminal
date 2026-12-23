pub mod auth;
pub mod error_map;
pub mod key_loader;
pub mod known_hosts;
pub mod rclone;
pub mod remote_ops;
pub mod session;
pub mod ssh_config;
pub mod transfer_io;
pub mod transport;

pub use auth::AuthCredentials;
pub use session::SftpSessionHandle;
pub use ssh_config::{JumpHop, ResolvedSftpConfig};
pub use transport::SshConnection;

use core_model::{CoreResult, SftpProfile};
use core_proto::InteractionHandler;
use std::sync::Arc;

/// High-level helper to resolve `~/.ssh/config`, establish an SSH transport, authenticate,
/// and open a ready-to-use `SftpSessionHandle`.
pub async fn connect_sftp(
    profile: &SftpProfile,
    creds: &AuthCredentials,
    interaction: Arc<dyn InteractionHandler>,
) -> CoreResult<SftpSessionHandle> {
    let cfg = ResolvedSftpConfig::from_profile(profile)?;
    let conn = Arc::new(SshConnection::connect(cfg, creds, interaction).await?);
    SftpSessionHandle::open(conn).await
}
