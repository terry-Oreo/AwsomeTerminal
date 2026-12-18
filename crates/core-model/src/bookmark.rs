use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

/// Connection bookmark / SFTP profile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SftpProfile {
    pub id: Uuid,
    pub nickname: String,
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub default_path: Option<String>,
    pub identity_file: Option<PathBuf>,
    pub use_ssh_config: bool,
    pub use_ssh_agent: bool,
    pub identities_only: bool,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub preferred_auths: Vec<String>,
    pub known_hosts_path: Option<PathBuf>,
    pub ssh_config_path: Option<PathBuf>,
    pub connect_timeout_secs: u64,
    pub keepalive_interval_secs: u64,
    pub max_connections: usize,
    pub pipeline_depth: usize,
    pub chunk_size: usize,
    pub bandwidth_limit_up_bps: Option<u64>,
    pub bandwidth_limit_down_bps: Option<u64>,
    pub follow_symlinks: bool,
    pub preserve_permissions: bool,
    pub preserve_timestamps: bool,
    pub notes: Option<String>,
    pub tags: Vec<String>,
}

impl Default for SftpProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            nickname: String::new(),
            host: String::new(),
            port: None,
            username: None,
            default_path: None,
            identity_file: None,
            use_ssh_config: true,
            use_ssh_agent: true,
            identities_only: false,
            proxy_jump: None,
            proxy_command: None,
            preferred_auths: Vec::new(),
            known_hosts_path: None,
            ssh_config_path: None,
            connect_timeout_secs: 20,
            keepalive_interval_secs: 15,
            max_connections: 4,
            pipeline_depth: 32,
            chunk_size: 64 * 1024,
            bandwidth_limit_up_bps: None,
            bandwidth_limit_down_bps: None,
            follow_symlinks: true,
            preserve_permissions: true,
            preserve_timestamps: true,
            notes: None,
            tags: Vec::new(),
        }
    }
}

impl SftpProfile {
    /// Creates a minimal profile targeting `host`.
    pub fn new(host: impl Into<String>) -> Self {
        let host = host.into();
        Self {
            nickname: host.clone(),
            host,
            ..Default::default()
        }
    }
}

pub type Bookmark = SftpProfile;
