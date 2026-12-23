use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

/// Supported remote transport/filesystem protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolKind {
    #[default]
    Sftp,
    S3,
    Ftp,
    Ftps,
    FtpsImplicit,
}

impl ProtocolKind {
    pub fn is_ftp(self) -> bool {
        matches!(self, Self::Ftp | Self::Ftps | Self::FtpsImplicit)
    }

    pub fn scheme(self) -> &'static str {
        match self {
            Self::Sftp => "sftp",
            Self::S3 => "s3",
            Self::Ftp => "ftp",
            Self::Ftps => "ftps",
            Self::FtpsImplicit => "ftps-implicit",
        }
    }
}

/// S3 request signing algorithm (modern SigV4 vs legacy SigV2 vs unsigned anonymous).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum S3SignatureVersion {
    #[default]
    Auto,
    V4,
    V2,
    Anonymous,
}

/// S3 bucket addressing style (Path-style vs Virtual-Hosted-Style).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum S3AddressingStyle {
    #[default]
    Auto,
    Path,
    VirtualHosted,
}

/// S3 object listing API version (ListObjectsV2 vs legacy ListObjectsV1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum S3ListApiVersion {
    #[default]
    Auto,
    V2,
    V1,
}

fn default_s3_region() -> String {
    "us-east-1".to_string()
}

fn default_true() -> bool {
    true
}

fn default_multipart_threshold() -> u64 {
    8 * 1024 * 1024
}

fn default_multipart_chunk_size() -> usize {
    8 * 1024 * 1024
}

fn default_multipart_concurrency() -> usize {
    4
}

/// Protocol-specific configuration for S3 / S3-compatible servers (modern & legacy).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct S3Options {
    #[serde(default = "default_s3_region")]
    pub region: String,
    #[serde(default)]
    pub bucket: Option<String>,
    #[serde(default = "default_true")]
    pub use_tls: bool,
    #[serde(default)]
    pub allow_invalid_certs: bool,
    #[serde(default)]
    pub signature_version: S3SignatureVersion,
    #[serde(default)]
    pub addressing_style: S3AddressingStyle,
    #[serde(default)]
    pub list_api_version: S3ListApiVersion,
    #[serde(default)]
    pub session_token: Option<String>,
    #[serde(default)]
    pub aws_profile: Option<String>,
    /// Legacy profiles may use AWS environment/shared files. Vendor templates
    /// use only credentials explicitly supplied for the chosen endpoint.
    #[serde(default = "default_true")]
    pub inherit_aws_defaults: bool,
    #[serde(default = "default_multipart_threshold")]
    pub multipart_threshold: u64,
    #[serde(default = "default_multipart_chunk_size")]
    pub multipart_chunk_size: usize,
    #[serde(default = "default_multipart_concurrency")]
    pub multipart_concurrency: usize,
}

impl Default for S3Options {
    fn default() -> Self {
        Self {
            region: default_s3_region(),
            bucket: None,
            use_tls: true,
            allow_invalid_certs: false,
            signature_version: S3SignatureVersion::Auto,
            addressing_style: S3AddressingStyle::Auto,
            list_api_version: S3ListApiVersion::Auto,
            session_token: None,
            aws_profile: None,
            inherit_aws_defaults: true,
            multipart_threshold: default_multipart_threshold(),
            multipart_chunk_size: default_multipart_chunk_size(),
            multipart_concurrency: default_multipart_concurrency(),
        }
    }
}

/// A reference to a Keychain item. Never store the password in the profile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedLogin {
    pub id: Uuid,
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Connection bookmark / protocol profile (SFTP or S3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SftpProfile {
    pub id: Uuid,
    pub nickname: String,
    #[serde(default)]
    pub protocol: ProtocolKind,
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub default_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_login: Option<SavedLogin>,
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
    #[serde(default)]
    pub s3: Option<S3Options>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
}

impl Default for SftpProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            nickname: String::new(),
            protocol: ProtocolKind::Sftp,
            host: String::new(),
            port: None,
            username: None,
            default_path: None,
            ssh_login: None,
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
            s3: None,
            notes: None,
            tags: Vec::new(),
        }
    }
}

impl SftpProfile {
    /// Creates a minimal SFTP profile targeting `host`.
    pub fn new(host: impl Into<String>) -> Self {
        let host = host.into();
        Self {
            nickname: host.clone(),
            host,
            ..Default::default()
        }
    }

    /// Creates an S3 profile targeting `endpoint` (e.g. `s3.amazonaws.com` or `minio.local`).
    pub fn new_s3(endpoint: impl Into<String>) -> Self {
        let endpoint = endpoint.into();
        Self {
            nickname: endpoint.clone(),
            protocol: ProtocolKind::S3,
            host: endpoint,
            use_ssh_config: false,
            use_ssh_agent: false,
            s3: Some(S3Options::default()),
            ..Default::default()
        }
    }

    /// A single publickey method also covers OpenSSH user certificates.
    pub fn ssh_key_only(&self) -> bool {
        self.protocol == ProtocolKind::Sftp
            && matches!(self.preferred_auths.as_slice(), [method] if method.eq_ignore_ascii_case("publickey"))
    }

    pub fn set_ssh_key_only(&mut self, enabled: bool) {
        if enabled {
            self.preferred_auths = vec!["publickey".into()];
        } else if self.ssh_key_only() {
            self.preferred_auths.clear();
        }
    }

    pub fn is_s3(&self) -> bool {
        self.protocol == ProtocolKind::S3
    }

    pub fn s3_options(&self) -> S3Options {
        self.s3.clone().unwrap_or_default()
    }

    pub fn effective_port(&self) -> u16 {
        match self.protocol {
            ProtocolKind::Sftp => self.port.unwrap_or(22),
            ProtocolKind::Ftp | ProtocolKind::Ftps => self.port.unwrap_or(21),
            ProtocolKind::FtpsImplicit => self.port.unwrap_or(990),
            ProtocolKind::S3 => self
                .port
                .unwrap_or_else(|| if self.s3_options().use_tls { 443 } else { 80 }),
        }
    }
}

pub type Bookmark = SftpProfile;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_sftp_json_deserializes_with_defaults() {
        let legacy_json = r#"{
            "id": "11111111-1111-1111-1111-111111111111",
            "nickname": "LegacyBox",
            "host": "example.com",
            "port": 2222,
            "username": "alice",
            "default_path": "/srv",
            "identity_file": null,
            "use_ssh_config": true,
            "use_ssh_agent": true,
            "identities_only": false,
            "proxy_jump": null,
            "proxy_command": null,
            "preferred_auths": [],
            "known_hosts_path": null,
            "ssh_config_path": null,
            "connect_timeout_secs": 20,
            "keepalive_interval_secs": 15,
            "max_connections": 4,
            "pipeline_depth": 32,
            "chunk_size": 65536,
            "bandwidth_limit_up_bps": null,
            "bandwidth_limit_down_bps": null,
            "follow_symlinks": true,
            "preserve_permissions": true,
            "preserve_timestamps": true,
            "notes": null,
            "tags": []
        }"#;
        let parsed: SftpProfile = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.protocol, ProtocolKind::Sftp);
        assert!(!parsed.is_s3());
        assert_eq!(parsed.s3, None);
        assert_eq!(parsed.effective_port(), 2222);
    }

    #[test]
    fn old_s3_options_keep_aws_resolution() {
        let options: S3Options = serde_json::from_str(r#"{"aws_profile":"old"}"#).unwrap();
        assert!(options.inherit_aws_defaults);
        assert_eq!(options.aws_profile.as_deref(), Some("old"));
    }

    #[test]
    fn s3_profile_round_trips_all_options() {
        let mut p = SftpProfile::new_s3("minio.internal");
        p.port = Some(9000);
        p.username = Some("AKIAIOSFODNN7EXAMPLE".into());
        p.default_path = Some("/backups".into());
        p.s3 = Some(S3Options {
            region: "eu-central-1".into(),
            bucket: Some("archive".into()),
            use_tls: false,
            allow_invalid_certs: true,
            signature_version: S3SignatureVersion::V2,
            addressing_style: S3AddressingStyle::Path,
            list_api_version: S3ListApiVersion::V1,
            session_token: Some("tok".into()),
            aws_profile: Some("legacy".into()),
            inherit_aws_defaults: true,
            multipart_threshold: 16 * 1024 * 1024,
            multipart_chunk_size: 5 * 1024 * 1024,
            multipart_concurrency: 2,
        });

        let json = serde_json::to_string(&p).unwrap();
        let back: SftpProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
        assert!(back.is_s3());
        assert_eq!(back.effective_port(), 9000);
    }
}
