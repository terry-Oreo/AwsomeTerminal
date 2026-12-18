use chrono::{DateTime, Utc};
use core_model::RemotePath;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum VfsEvent {
    Mounted {
        remote_root: RemotePath,
        mount_point: String,
    },
    Unmounted {
        remote_root: RemotePath,
    },
    DirListed {
        remote_dir: RemotePath,
        entries: usize,
    },
    FileHydrating {
        remote_path: RemotePath,
        size: u64,
    },
    FileHydrated {
        remote_path: RemotePath,
        bytes: u64,
    },
    FileDirty {
        remote_path: RemotePath,
    },
    FileUploaded {
        remote_path: RemotePath,
        bytes: u64,
    },
    FileUploadError {
        remote_path: RemotePath,
        error: String,
    },
}

#[derive(Debug, Clone)]
pub struct VfsActivityLog {
    pub timestamp: DateTime<Utc>,
    pub event: VfsEvent,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VfsMetricsSnapshot {
    pub hydrated_files: u64,
    pub uploaded_files: u64,
    pub bytes_downloaded: u64,
    pub bytes_uploaded: u64,
    pub pending_dirty_files: usize,
    pub cache_hits: u64,
    pub metadata_queries: u64,
}

#[derive(Debug)]
pub struct VfsMetrics {
    hydrated_files: AtomicU64,
    uploaded_files: AtomicU64,
    bytes_downloaded: AtomicU64,
    bytes_uploaded: AtomicU64,
    pending_dirty_files: AtomicUsize,
    cache_hits: AtomicU64,
    metadata_queries: AtomicU64,
    recent: Mutex<VecDeque<VfsActivityLog>>,
    tx: broadcast::Sender<VfsEvent>,
}

impl Default for VfsMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl VfsMetrics {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self {
            hydrated_files: AtomicU64::new(0),
            uploaded_files: AtomicU64::new(0),
            bytes_downloaded: AtomicU64::new(0),
            bytes_uploaded: AtomicU64::new(0),
            pending_dirty_files: AtomicUsize::new(0),
            cache_hits: AtomicU64::new(0),
            metadata_queries: AtomicU64::new(0),
            recent: Mutex::new(VecDeque::with_capacity(200)),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<VfsEvent> {
        self.tx.subscribe()
    }

    pub fn emit(&self, event: VfsEvent) {
        if let Ok(mut guard) = self.recent.lock() {
            if guard.len() >= 200 {
                guard.pop_front();
            }
            guard.push_back(VfsActivityLog {
                timestamp: Utc::now(),
                event: event.clone(),
            });
        }
        let _ = self.tx.send(event);
    }

    pub fn recent_events(&self) -> Vec<VfsActivityLog> {
        self.recent
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn inc_metadata_queries(&self) {
        self.metadata_queries.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_cache_hits(&self) {
        self.cache_hits.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_hydrated(&self, bytes: u64) {
        self.hydrated_files.fetch_add(1, Ordering::Relaxed);
        self.bytes_downloaded.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn record_uploaded(&self, bytes: u64) {
        self.uploaded_files.fetch_add(1, Ordering::Relaxed);
        self.bytes_uploaded.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn inc_dirty(&self) {
        self.pending_dirty_files.fetch_add(1, Ordering::Relaxed);
    }

    pub fn dec_dirty(&self) {
        let _ = self
            .pending_dirty_files
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            });
    }

    pub fn snapshot(&self) -> VfsMetricsSnapshot {
        VfsMetricsSnapshot {
            hydrated_files: self.hydrated_files.load(Ordering::Relaxed),
            uploaded_files: self.uploaded_files.load(Ordering::Relaxed),
            bytes_downloaded: self.bytes_downloaded.load(Ordering::Relaxed),
            bytes_uploaded: self.bytes_uploaded.load(Ordering::Relaxed),
            pending_dirty_files: self.pending_dirty_files.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            metadata_queries: self.metadata_queries.load(Ordering::Relaxed),
        }
    }
}
