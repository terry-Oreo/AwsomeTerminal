use crate::path::RemotePath;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

pub type TransferId = Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Download,
    Upload,
    DownloadDirectory,
    UploadDirectory,
    ServerCopy,
    Sync,
}

impl TransferDirection {
    pub fn is_directory(self) -> bool {
        matches!(self, Self::DownloadDirectory | Self::UploadDirectory)
    }

    pub fn is_download(self) -> bool {
        matches!(self, Self::Download | Self::DownloadDirectory)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

/// Behavior when a target file already exists during download/upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    #[default]
    Overwrite,
    Resume,
    Skip,
    Rename,
    CompareNewer,
    CompareSize,
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecksumAlgo {
    Sha256,
    Sha1,
    Md5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormat {
    TarGz,
    TarBz2,
    TarXz,
    Tar,
    Zip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferOptions {
    pub conflict_policy: ConflictPolicy,
    pub preserve_permissions: bool,
    pub preserve_timestamps: bool,
    pub verify_checksum: Option<ChecksumAlgo>,
    pub recursive: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            conflict_policy: ConflictPolicy::Overwrite,
            preserve_permissions: true,
            preserve_timestamps: true,
            verify_checksum: None,
            recursive: true,
        }
    }
}

/// Persistent transfer journal entry for resuming interrupted transfers across restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRecord {
    pub id: TransferId,
    pub bookmark_id: Option<Uuid>,
    pub direction: TransferDirection,
    pub state: TransferState,
    pub local_path: PathBuf,
    pub remote_path: RemotePath,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
