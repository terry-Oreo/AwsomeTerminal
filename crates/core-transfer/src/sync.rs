use crate::manager::{TransferManager, compute_local_checksum};
use core_model::{
    ChecksumAlgo, ConflictPolicy, CoreError, CoreResult, FileKind, RemotePath, TransferOptions,
};
use core_proto::{ProtocolSession, RateLimiter};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncDirection {
    Upload,
    Download,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncCompareMode {
    #[default]
    SizeAndMtime,
    SizeOnly,
    Checksum,
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub direction: SyncDirection,
    pub compare: SyncCompareMode,
    pub delete_extra: bool,
    pub dry_run: bool,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            direction: SyncDirection::Upload,
            compare: SyncCompareMode::SizeAndMtime,
            delete_extra: false,
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    Upload { local: PathBuf, remote: RemotePath },
    Download { remote: RemotePath, local: PathBuf },
    MkdirLocal(PathBuf),
    MkdirRemote(RemotePath),
    DeleteLocal(PathBuf),
    DeleteRemote(RemotePath),
    Skip(String),
}

#[derive(Debug, Clone, Default)]
pub struct SyncPlan {
    pub actions: Vec<SyncAction>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub dirs_created: usize,
    pub deleted: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone)]
struct TreeItem {
    is_dir: bool,
    size: u64,
    mtime: i64,
}

pub async fn plan_sync(
    session: &dyn ProtocolSession,
    local_root: &Path,
    remote_root: &RemotePath,
    options: &SyncOptions,
) -> CoreResult<SyncPlan> {
    // A missing destination may be created. A missing source must never look empty.
    match options.direction {
        SyncDirection::Upload if !local_root.is_dir() => {
            return Err(CoreError::InvalidPath(format!("missing source directory: {}", local_root.display())));
        }
        SyncDirection::Download if !session.stat(remote_root).await?.is_dir_or_link_to_dir() => {
            return Err(CoreError::InvalidPath(format!("not a source directory: {remote_root}")));
        }
        _ => {}
    }
    let local_tree = scan_local_tree(local_root, options.direction == SyncDirection::Upload)?;
    let remote_tree = scan_remote_tree(session, remote_root, options.direction == SyncDirection::Download).await?;

    let mut actions = Vec::new();
    let all_keys: HashSet<String> = local_tree
        .keys()
        .chain(remote_tree.keys())
        .cloned()
        .collect();
    let mut sorted_keys: Vec<String> = all_keys.into_iter().collect();
    sorted_keys.sort();

    for rel in &sorted_keys {
        let l = local_tree.get(rel);
        let r = remote_tree.get(rel);
        let l_path = local_root.join(rel);
        let r_path = remote_root.join(rel);

        match (options.direction, l, r) {
            (SyncDirection::Upload, Some(li), None) => {
                if li.is_dir {
                    actions.push(SyncAction::MkdirRemote(r_path));
                } else {
                    actions.push(SyncAction::Upload {
                        local: l_path,
                        remote: r_path,
                    });
                }
            }
            (SyncDirection::Upload, Some(li), Some(ri)) => {
                if li.is_dir && ri.is_dir {
                    actions.push(SyncAction::Skip(rel.clone()));
                } else if !li.is_dir && !ri.is_dir {
                    if items_equal(session, &l_path, &r_path, li, ri, options.compare).await? {
                        actions.push(SyncAction::Skip(rel.clone()));
                    } else {
                        actions.push(SyncAction::Upload {
                            local: l_path,
                            remote: r_path,
                        });
                    }
                } else {
                    actions.push(SyncAction::Upload {
                        local: l_path,
                        remote: r_path,
                    });
                }
            }
            (SyncDirection::Upload, None, Some(_)) => {
                if options.delete_extra {
                    actions.push(SyncAction::DeleteRemote(r_path));
                }
            }

            (SyncDirection::Download, None, Some(ri)) => {
                if ri.is_dir {
                    actions.push(SyncAction::MkdirLocal(l_path));
                } else {
                    actions.push(SyncAction::Download {
                        remote: r_path,
                        local: l_path,
                    });
                }
            }
            (SyncDirection::Download, Some(li), Some(ri)) => {
                if li.is_dir && ri.is_dir {
                    actions.push(SyncAction::Skip(rel.clone()));
                } else if !li.is_dir && !ri.is_dir {
                    if items_equal(session, &l_path, &r_path, li, ri, options.compare).await? {
                        actions.push(SyncAction::Skip(rel.clone()));
                    } else {
                        actions.push(SyncAction::Download {
                            remote: r_path,
                            local: l_path,
                        });
                    }
                } else {
                    actions.push(SyncAction::Download {
                        remote: r_path,
                        local: l_path,
                    });
                }
            }
            (SyncDirection::Download, Some(_), None) => {
                if options.delete_extra {
                    actions.push(SyncAction::DeleteLocal(l_path));
                }
            }

            (SyncDirection::Mirror, Some(li), None) => {
                if li.is_dir {
                    actions.push(SyncAction::MkdirRemote(r_path));
                } else {
                    actions.push(SyncAction::Upload {
                        local: l_path,
                        remote: r_path,
                    });
                }
            }
            (SyncDirection::Mirror, None, Some(ri)) => {
                if ri.is_dir {
                    actions.push(SyncAction::MkdirLocal(l_path));
                } else {
                    actions.push(SyncAction::Download {
                        remote: r_path,
                        local: l_path,
                    });
                }
            }
            (SyncDirection::Mirror, Some(li), Some(ri)) => {
                if li.is_dir && ri.is_dir {
                    actions.push(SyncAction::Skip(rel.clone()));
                } else if items_equal(session, &l_path, &r_path, li, ri, options.compare).await? {
                    actions.push(SyncAction::Skip(rel.clone()));
                } else if li.mtime >= ri.mtime {
                    actions.push(SyncAction::Upload {
                        local: l_path,
                        remote: r_path,
                    });
                } else {
                    actions.push(SyncAction::Download {
                        remote: r_path,
                        local: l_path,
                    });
                }
            }
            (_, None, None) => {}
        }
    }

    Ok(SyncPlan { actions })
}

pub async fn execute_sync(
    session: &dyn ProtocolSession,
    manager: &TransferManager,
    plan: &SyncPlan,
    options: &SyncOptions,
    limiter: Option<Arc<dyn RateLimiter>>,
    cancel: CancellationToken,
) -> CoreResult<SyncReport> {
    let mut report = SyncReport::default();
    if options.dry_run {
        for a in &plan.actions {
            match a {
                SyncAction::Skip(_) => report.skipped += 1,
                SyncAction::Upload { .. } => report.uploaded += 1,
                SyncAction::Download { .. } => report.downloaded += 1,
                SyncAction::MkdirLocal(_) | SyncAction::MkdirRemote(_) => report.dirs_created += 1,
                SyncAction::DeleteLocal(_) | SyncAction::DeleteRemote(_) => report.deleted += 1,
            }
        }
        return Ok(report);
    }

    let xfer_opts = TransferOptions {
        conflict_policy: ConflictPolicy::Overwrite,
        preserve_permissions: true,
        preserve_timestamps: true,
        verify_checksum: None,
        recursive: false,
    };

    // First create directories, then transfer files, then delete extras in reverse order.
    for a in &plan.actions {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match a {
            SyncAction::MkdirLocal(p) => {
                tokio::fs::create_dir_all(p).await?;
                report.dirs_created += 1;
            }
            SyncAction::MkdirRemote(p) => {
                session.mkdir_all(p, None).await?;
                report.dirs_created += 1;
            }
            _ => {}
        }
    }

    for a in &plan.actions {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match a {
            SyncAction::Upload { local, remote } => {
                manager
                    .upload_file(session, local, remote, &xfer_opts, limiter.clone(), cancel.clone())
                    .await?;
                report.uploaded += 1;
            }
            SyncAction::Download { remote, local } => {
                manager
                    .download_file(session, remote, local, &xfer_opts, limiter.clone(), cancel.clone())
                    .await?;
                report.downloaded += 1;
            }
            SyncAction::Skip(_) => report.skipped += 1,
            _ => {}
        }
    }

    for a in plan.actions.iter().rev() {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match a {
            SyncAction::DeleteLocal(p) => {
                if p.exists() {
                    if p.is_dir() {
                        std::fs::remove_dir(p)?;
                    } else {
                        std::fs::remove_file(p)?;
                    }
                    report.deleted += 1;
                }
            }
            SyncAction::DeleteRemote(p) => {
                if session.exists(p).await? {
                    // Children have already been processed. Never delete new, unplanned entries.
                    if session.lstat(p).await?.kind == FileKind::Directory {
                        session.remove_dir(p).await?;
                    } else {
                        session.remove_file(p).await?;
                    }
                    report.deleted += 1;
                }
            }
            _ => {}
        }
    }

    Ok(report)
}

async fn items_equal(
    session: &dyn ProtocolSession,
    l_path: &Path,
    r_path: &RemotePath,
    li: &TreeItem,
    ri: &TreeItem,
    mode: SyncCompareMode,
) -> CoreResult<bool> {
    match mode {
        SyncCompareMode::SizeOnly => Ok(li.size == ri.size),
        SyncCompareMode::SizeAndMtime => {
            Ok(li.size == ri.size && (li.mtime - ri.mtime).abs() <= 2)
        }
        SyncCompareMode::Checksum => {
            if li.size != ri.size {
                return Ok(false);
            }
            let l_hash = compute_local_checksum(l_path, ChecksumAlgo::Sha256)?;
            let r_hash = session.checksum(r_path, ChecksumAlgo::Sha256).await?;
            Ok(l_hash == r_hash)
        }
    }
}

fn scan_local_tree(root: &Path, required: bool) -> CoreResult<BTreeMap<String, TreeItem>> {
    let mut map = BTreeMap::new();
    if !required && !root.try_exists()? {
        return Ok(map);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let p = entry.path();
            let rel = p
                .strip_prefix(root)
                .map_err(|e| CoreError::Other(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let meta = entry.metadata()?;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            if meta.is_dir() {
                map.insert(
                    rel,
                    TreeItem {
                        is_dir: true,
                        size: 0,
                        mtime,
                    },
                );
                stack.push(p);
            } else if meta.is_file() {
                map.insert(
                    rel,
                    TreeItem {
                        is_dir: false,
                        size: meta.len(),
                        mtime,
                    },
                );
            }
        }
    }
    Ok(map)
}

async fn scan_remote_tree(
    session: &dyn ProtocolSession,
    root: &RemotePath,
    required: bool,
) -> CoreResult<BTreeMap<String, TreeItem>> {
    let mut map = BTreeMap::new();
    if !required && !session.exists(root).await? {
        return Ok(map);
    }
    // Build relative keys from validated direct children. SFTP joins "." without
    // a prefix, while S3 always lists absolute paths even for relative roots.
    let mut stack = vec![(root.clone(), String::new())];
    while let Some((dir, parent)) = stack.pop() {
        let mut rx = session.list_stream(&dir, 128).await?;
        while let Some(batch) = rx.recv().await {
            for entry in batch? {
                let name = &entry.name;
                let expected = dir.join(name);
                if matches!(name.as_str(), "" | "." | "..") || name.contains('/')
                    || (entry.path != expected && (dir.is_absolute()
                        || entry.path != RemotePath::root().join(expected.as_str())))
                {
                    return Err(CoreError::InvalidPath(format!(
                        "unexpected child {} in {dir}, sync aborted", entry.path
                    )));
                }
                let rel = format!("{parent}{name}");
                if map.contains_key(&rel) {
                    return Err(CoreError::InvalidPath(format!("conflicting remote entries: {rel}")));
                }
                let mtime = entry
                    .metadata
                    .mtime
                    .map(|dt| dt.timestamp())
                    .unwrap_or(0);
                if entry.is_dir_or_link_to_dir() {
                    stack.push((entry.path, format!("{rel}/")));
                    map.insert(
                        rel,
                        TreeItem {
                            is_dir: true,
                            size: 0,
                            mtime,
                        },
                    );
                } else if entry.kind == FileKind::File {
                    map.insert(
                        rel,
                        TreeItem {
                            is_dir: false,
                            size: entry.metadata.size.unwrap_or(0),
                            mtime,
                        },
                    );
                }
            }
        }
    }
    Ok(map)
}
