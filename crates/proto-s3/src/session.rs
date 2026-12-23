use crate::client::{ListCursor, NegotiatedProtocolInfo, S3Client, map_reqwest_error};
use crate::config::ResolvedS3Config;
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use core_model::{
    ArchiveFormat, Capabilities, ChecksumAlgo, CoreError, CoreResult, FileEntry, FileKind,
    FileMetadata, QuotaInfo, RemotePath,
};
use core_proto::{
    ChmodOptions, CommandOutput, FindQuery, ListBatch, ProtocolSession, RateLimiter,
    TransferMetrics,
};
use futures::stream::{FuturesUnordered, StreamExt};
use md5::Md5;
use reqwest::StatusCode;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn download_etag(metadata: &FileMetadata) -> Option<&str> {
    metadata
        .checksum
        .as_deref()
        .filter(|tag| !tag.is_empty() && !tag.starts_with("W/") && !tag.contains('"'))
}

fn validate_content_range(
    response: &reqwest::Response,
    start: u64,
    end: u64,
    size: u64,
) -> CoreResult<()> {
    let expected = format!("bytes {start}-{end}/{size}");
    if response.status() != StatusCode::PARTIAL_CONTENT
        || response
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            != Some(&expected)
    {
        return Err(CoreError::Protocol("S3 range mismatch".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum S3Target {
    ServiceRoot,
    Bucket(String),
    Object { bucket: String, key: String },
}

/// Live S3 protocol session implementing `ProtocolSession` for both modern (SigV4/V2/Multipart)
/// and legacy (SigV2/V1/single-PUT/single-DELETE) S3 endpoints.
pub struct S3SessionHandle {
    client: Arc<S3Client>,
    upload_cache: Option<std::path::PathBuf>,
}

impl S3SessionHandle {
    pub fn from_client(client: Arc<S3Client>) -> Self {
        Self {
            client,
            upload_cache: dirs::cache_dir().map(|p| p.join("MySftp/s3-uploads")),
        }
    }

    pub fn with_upload_cache(mut self, root: std::path::PathBuf) -> Self {
        self.upload_cache = Some(root);
        self
    }

    pub async fn properties(
        &self,
        path: &RemotePath,
    ) -> CoreResult<crate::client::properties::Properties> {
        let S3Target::Object { bucket, key } = self.resolve_target(path)? else {
            return Err(CoreError::InvalidPath(path.to_string()));
        };
        self.client.properties(&bucket, &key).await
    }

    pub async fn update_object(
        &self,
        path: &RemotePath,
        old: &crate::client::properties::Properties,
        storage: &str,
        metadata: &std::collections::BTreeMap<String, String>,
        version: Option<&str>,
    ) -> CoreResult<()> {
        let S3Target::Object { bucket, key } = self.resolve_target(path)? else {
            return Err(CoreError::InvalidPath(path.to_string()));
        };
        self.client
            .update_object(&bucket, &key, old, storage, metadata, version)
            .await
    }

    pub fn config(&self) -> &ResolvedS3Config {
        &self.client.cfg
    }

    pub fn negotiated_info(&self) -> NegotiatedProtocolInfo {
        self.client.negotiated_info()
    }

    /// Runs a lightweight initial probe to validate connectivity and complete protocol auto-negotiation.
    pub async fn probe(&self, default_path: Option<&str>) -> CoreResult<()> {
        if let Some(bucket) = &self.client.cfg.bucket {
            self.client.head_bucket(bucket).await?;
            return Ok(());
        }
        if let Some(p) = default_path.filter(|s| !s.trim().is_empty() && *s != "/") {
            let target = self.resolve_target(&RemotePath::new(p))?;
            match target {
                S3Target::Bucket(b) => {
                    self.client.head_bucket(&b).await?;
                    return Ok(());
                }
                S3Target::Object { bucket, .. } => {
                    self.client.head_bucket(&bucket).await?;
                    return Ok(());
                }
                S3Target::ServiceRoot => {}
            }
        }
        let _ = self.client.list_buckets().await?;
        Ok(())
    }

    fn resolve_target(&self, path: &RemotePath) -> CoreResult<S3Target> {
        let raw = path.as_str();
        let trimmed = raw.trim_matches('/');
        if let Some(fixed_bucket) = &self.client.cfg.bucket {
            if trimmed.is_empty() || trimmed == "." {
                Ok(S3Target::Bucket(fixed_bucket.clone()))
            } else {
                Ok(S3Target::Object {
                    bucket: fixed_bucket.clone(),
                    key: trimmed.to_string(),
                })
            }
        } else if trimmed.is_empty() || trimmed == "." {
            Ok(S3Target::ServiceRoot)
        } else if let Some((b, k)) = trimmed.split_once('/') {
            let k_clean = k.trim_start_matches('/');
            if k_clean.is_empty() {
                Ok(S3Target::Bucket(b.to_string()))
            } else {
                Ok(S3Target::Object {
                    bucket: b.to_string(),
                    key: k_clean.to_string(),
                })
            }
        } else {
            Ok(S3Target::Bucket(trimmed.to_string()))
        }
    }

    fn entry_path(&self, bucket: &str, key: &str) -> RemotePath {
        let key_clean = key.trim_matches('/');
        if self.client.cfg.bucket.is_some() {
            if key_clean.is_empty() {
                RemotePath::root()
            } else {
                RemotePath::new(format!("/{key_clean}"))
            }
        } else if key_clean.is_empty() {
            RemotePath::new(format!("/{bucket}"))
        } else {
            RemotePath::new(format!("/{bucket}/{key_clean}"))
        }
    }

    async fn list_all_object_keys(&self, bucket: &str, prefix: &str) -> CoreResult<Vec<String>> {
        let mut keys = Vec::new();
        let mut cursor: Option<ListCursor> = None;
        loop {
            let (page, next) = self
                .client
                .list_objects_page(bucket, prefix, None, 1000, cursor.as_ref())
                .await?;
            for obj in page.contents {
                keys.push(obj.key);
            }
            match next {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        Ok(keys)
    }

    async fn delete_tree(&self, path: &RemotePath, directory_only: bool) -> CoreResult<u64> {
        match self.resolve_target(path)? {
            S3Target::ServiceRoot => {
                Err(CoreError::InvalidPath("cannot remove service root".into()))
            }
            S3Target::Bucket(bucket) => {
                let keys = self.list_all_object_keys(&bucket, "").await?;
                let deleted = self.client.delete_objects_batch(&bucket, &keys).await?;
                self.client.delete_bucket(&bucket).await?;
                Ok(deleted + 1)
            }
            S3Target::Object { bucket, key } => {
                // A prefix and a standalone key with the same name can coexist.
                let keys = self
                    .list_all_object_keys(&bucket, &format!("{key}/"))
                    .await?;
                if keys.is_empty() {
                    if directory_only {
                        return Err(CoreError::NotFound(path.to_string()));
                    }
                    self.client.head_object(&bucket, &key, false).await?;
                    self.client.delete_object(&bucket, &key).await?;
                    return Ok(1);
                }
                self.client.delete_objects_batch(&bucket, &keys).await
            }
        }
    }

    async fn copy_or_move(
        &self,
        src: &RemotePath,
        dst: &RemotePath,
        recursive: bool,
        moving: bool,
    ) -> CoreResult<()> {
        let src_t = self.resolve_target(src)?;
        let dst_t = self.resolve_target(dst)?;
        let (
            S3Target::Object {
                bucket: sb,
                key: sk,
            },
            S3Target::Object {
                bucket: db,
                key: dk,
            },
        ) = (src_t, dst_t)
        else {
            return Err(CoreError::InvalidPath(
                "server_copy requires source and destination object keys".into(),
            ));
        };

        if sb == db && sk == dk {
            return Ok(());
        }
        match self.client.head_object(&sb, &sk, false).await {
            Ok(_) => {
                if moving {
                    let (page, _) = self
                        .client
                        .list_objects_page(&sb, &format!("{sk}/"), None, 1, None)
                        .await?;
                    if !page.contents.is_empty() {
                        return Err(CoreError::InvalidPath(
                            "ambiguous object and directory name".into(),
                        ));
                    }
                }
                self.client.copy_object(&sb, &sk, &db, &dk).await?;
                if moving {
                    self.client.delete_object(&sb, &sk).await?;
                }
                return Ok(());
            }
            Err(CoreError::NotFound(_)) => {}
            Err(e) => return Err(e),
        }

        if !recursive {
            return Err(CoreError::NotFound(format!(
                "source object not found: {src}"
            )));
        }

        let src_prefix = format!("{}/", sk.trim_end_matches('/'));
        let dst_prefix = format!("{}/", dk.trim_end_matches('/'));
        if sb == db && (dst_prefix.starts_with(&src_prefix) || src_prefix.starts_with(&dst_prefix))
        {
            return Err(CoreError::InvalidPath("overlapping S3 prefixes".into()));
        }
        let keys = self.list_all_object_keys(&sb, &src_prefix).await?;
        if keys.is_empty() {
            return Err(CoreError::NotFound(format!(
                "source prefix not found: {src}"
            )));
        }

        let mut futs = FuturesUnordered::new();
        let mut iter = keys.iter().cloned();
        let copy_one = |k: String| {
            let rel = k.strip_prefix(&src_prefix).unwrap_or(&k);
            let target_key = format!("{dst_prefix}{rel}");
            let sb_c = sb.clone();
            let db_c = db.clone();
            let cli = Arc::clone(&self.client);
            async move { cli.copy_object(&sb_c, &k, &db_c, &target_key).await }
        };

        for _ in 0..4 {
            if let Some(k) = iter.next() {
                futs.push(copy_one(k));
            }
        }
        while let Some(res) = futs.next().await {
            res?;
            if let Some(k) = iter.next() {
                futs.push(copy_one(k));
            }
        }
        if moving {
            // Do not re-list: objects added during the copy are not part of this move.
            self.client.delete_objects_batch(&sb, &keys).await?;
        }
        Ok(())
    }

    async fn upload_multipart_from_file(
        &self,
        bucket: &str,
        key: &str,
        local: &Path,
        file_size: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64> {
        let min_for_limit = file_size.div_ceil(10_000).max(5 * 1024 * 1024) as usize;
        let part_size = self.client.cfg.multipart_chunk_size.max(min_for_limit);
        let concurrency = self.client.cfg.multipart_concurrency.max(1);
        let total_parts = file_size.div_ceil(part_size as u64).max(1) as u32;

        let mut checkpoint = self
            .upload_cache
            .as_ref()
            .map(|root| {
                crate::checkpoint::Checkpoint::open(
                    root,
                    self.config(),
                    bucket,
                    key,
                    local,
                    file_size,
                    part_size,
                )
            })
            .transpose()?;
        let previous = checkpoint
            .as_mut()
            .map(|c| std::mem::take(&mut c.parts))
            .unwrap_or_default();
        let saved = checkpoint.as_ref().and_then(|c| c.upload.clone());
        let init = match saved {
            Some(id) => Ok(id),
            None => self.client.initiate_multipart(bucket, key).await,
        };
        let upload_id = match init {
            Ok(id) => {
                if let Some(c) = checkpoint.as_mut()
                    && c.upload.is_none()
                {
                    if let Err(e) = c.begin(&id) {
                        c.clear();
                        let _ = self.client.abort_multipart(bucket, key, &id).await;
                        return Err(e);
                    }
                }
                id
            }
            Err(CoreError::Unsupported(_)) => {
                if let Some(c) = &checkpoint {
                    c.clear();
                }
                return self
                    .client
                    .put_object_from_file_single(
                        bucket, key, local, file_size, metrics, limiter, cancel,
                    )
                    .await;
            }
            Err(e) => return Err(e),
        };
        metrics.set_total_bytes(file_size);

        let local_path = local.to_path_buf();
        let client = Arc::clone(&self.client);
        let mut next_part = 1u32;
        let mut in_flight = FuturesUnordered::new();
        let mut completed: Vec<(u32, String)> = Vec::with_capacity(total_parts as usize);

        let spawn_part = |part_num: u32| {
            let cached = previous.get(&part_num).cloned();
            let path = local_path.clone();
            let cli = Arc::clone(&client);
            let uid = upload_id.clone();
            let bkt = bucket.to_string();
            let ky = key.to_string();
            let lim = limiter.clone();
            let tok = cancel.clone();
            let m = Arc::clone(&metrics);
            async move {
                if tok.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                m.wait_ready(&tok).await?;
                let start = u64::from(part_num - 1) * (part_size as u64);
                let len = ((file_size - start) as usize).min(part_size);
                let buf = tokio::task::spawn_blocking(move || -> CoreResult<Vec<u8>> {
                    let mut f = std::fs::File::open(&path)?;
                    f.seek(SeekFrom::Start(start))?;
                    let mut data = vec![0u8; len];
                    f.read_exact(&mut data)?;
                    Ok(data)
                })
                .await
                .map_err(|e| CoreError::Other(format!("multipart read join: {e}")))??;

                let hash = crate::signer::sha256_hex(&buf);
                if let Some((expected, etag)) = cached
                    && expected == hash
                {
                    m.add_bytes(len as u64);
                    return Ok::<_, CoreError>((part_num, etag, None));
                }
                if let Some(l) = &lim {
                    l.acquire(buf.len(), &tok).await?;
                }
                let etag = cli
                    .upload_part(&bkt, &ky, &uid, part_num, Bytes::from(buf))
                    .await?;
                m.add_bytes(len as u64);
                Ok((part_num, etag, Some(hash)))
            }
        };

        while in_flight.len() < concurrency && next_part <= total_parts {
            in_flight.push(spawn_part(next_part));
            next_part += 1;
        }

        let upload_res: CoreResult<()> = async {
            while let Some(res) = in_flight.next().await {
                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let (num, etag, hash) = res?;
                if let (Some(c), Some(hash)) = (&mut checkpoint, hash) {
                    c.record(num, &hash, &etag)?;
                }
                completed.push((num, etag));
                if next_part <= total_parts {
                    in_flight.push(spawn_part(next_part));
                    next_part += 1;
                }
            }
            Ok(())
        }
        .await;

        if let Err(err) = upload_res {
            if checkpoint.is_none() || matches!(err, CoreError::Cancelled | CoreError::NotFound(_))
            {
                if let Some(c) = &checkpoint {
                    c.clear();
                }
                let _ = self.client.abort_multipart(bucket, key, &upload_id).await;
            }
            return Err(err);
        }

        completed.sort_by_key(|(num, _)| *num);
        if let Err(err) = self
            .client
            .complete_multipart(bucket, key, &upload_id, &completed)
            .await
        {
            if let Some(c) = &checkpoint {
                c.clear();
            }
            let _ = self.client.abort_multipart(bucket, key, &upload_id).await;
            return Err(err);
        }
        if let Some(c) = &checkpoint {
            c.clear();
        }

        Ok(file_size)
    }
}

#[async_trait]
impl ProtocolSession for S3SessionHandle {
    fn capabilities(&self) -> Capabilities {
        Capabilities::LIST
            | Capabilities::READ
            | Capabilities::WRITE
            | Capabilities::RESUME
            | Capabilities::SERVER_COPY
            | Capabilities::CHECKSUM
            | Capabilities::FIND
    }

    fn download_link(&self, path: &RemotePath, seconds: u32) -> CoreResult<String> {
        match self.resolve_target(path)? {
            S3Target::Object { bucket, key } => self.client.download_link(&bucket, &key, seconds),
            _ => Err(CoreError::InvalidPath(path.to_string())),
        }
    }

    fn is_alive(&self) -> bool {
        true
    }

    async fn home_dir(&self) -> CoreResult<RemotePath> {
        Ok(RemotePath::root())
    }

    async fn canonicalize(&self, path: &RemotePath) -> CoreResult<RemotePath> {
        let s = path.as_str().trim();
        if s.is_empty() || s == "." {
            Ok(RemotePath::root())
        } else if s.starts_with('/') {
            Ok(RemotePath::new(s))
        } else {
            Ok(RemotePath::new(format!("/{s}")))
        }
    }

    async fn list_stream(
        &self,
        path: &RemotePath,
        batch_size: usize,
    ) -> CoreResult<mpsc::Receiver<CoreResult<ListBatch>>> {
        let batch_size = batch_size.max(1);
        let target = self.resolve_target(path)?;

        let (tx, rx) = mpsc::channel(8);
        let client = Arc::clone(&self.client);
        let fixed_bucket = self.client.cfg.bucket.clone();

        tokio::spawn(async move {
            let res: CoreResult<()> = async {
                match target {
                    S3Target::ServiceRoot => {
                        let buckets = client.list_buckets().await?;
                        let mut buf = Vec::with_capacity(batch_size.min(buckets.len().max(1)));
                        for b in buckets {
                            let name = b.name;
                            buf.push(FileEntry {
                                path: RemotePath::new(format!("/{name}")),
                                name,
                                kind: FileKind::Directory,
                                resolved_kind: Some(FileKind::Directory),
                                metadata: FileMetadata {
                                    mtime: b.creation_date,
                                    ..Default::default()
                                },
                            });
                            if buf.len() >= batch_size {
                                let batch =
                                    std::mem::replace(&mut buf, Vec::with_capacity(batch_size));
                                if tx.send(Ok(batch)).await.is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        if !buf.is_empty() {
                            let _ = tx.send(Ok(buf)).await;
                        }
                    }
                    S3Target::Bucket(_) | S3Target::Object { .. } => {
                        let (bucket, prefix) = match target {
                            S3Target::Bucket(b) => (b, String::new()),
                            S3Target::Object { bucket, key } => {
                                let trimmed = key.trim_matches('/');
                                let p = if trimmed.is_empty() {
                                    String::new()
                                } else {
                                    format!("{trimmed}/")
                                };
                                (bucket, p)
                            }
                            S3Target::ServiceRoot => unreachable!(),
                        };

                        let mut seen_dirs: BTreeSet<String> = BTreeSet::new();
                        let mut buf = Vec::with_capacity(batch_size);
                        let mut cursor: Option<ListCursor> = None;

                        loop {
                            let (page, next) = client
                                .list_objects_page(
                                    &bucket,
                                    &prefix,
                                    Some("/"),
                                    1000,
                                    cursor.as_ref(),
                                )
                                .await?;

                            for cp in page.common_prefixes {
                                let cp_clean = cp.trim_end_matches('/');
                                if cp_clean.is_empty() || cp == prefix {
                                    continue;
                                }
                                let rel_name = cp_clean
                                    .strip_prefix(&prefix)
                                    .unwrap_or(cp_clean)
                                    .trim_matches('/');
                                if rel_name.is_empty() || !seen_dirs.insert(rel_name.to_string()) {
                                    continue;
                                }
                                let entry_path = if fixed_bucket.is_some() {
                                    RemotePath::new(format!("/{cp_clean}"))
                                } else {
                                    RemotePath::new(format!("/{bucket}/{cp_clean}"))
                                };
                                buf.push(FileEntry {
                                    path: entry_path,
                                    name: rel_name.to_string(),
                                    kind: FileKind::Directory,
                                    resolved_kind: Some(FileKind::Directory),
                                    metadata: FileMetadata::default(),
                                });
                                if buf.len() >= batch_size {
                                    let batch =
                                        std::mem::replace(&mut buf, Vec::with_capacity(batch_size));
                                    if tx.send(Ok(batch)).await.is_err() {
                                        return Ok(());
                                    }
                                }
                            }

                            for obj in page.contents {
                                if obj.key == prefix {
                                    continue;
                                }
                                if obj.key.ends_with('/') {
                                    let dir_clean = obj.key.trim_end_matches('/');
                                    let rel_name = dir_clean
                                        .strip_prefix(&prefix)
                                        .unwrap_or(dir_clean)
                                        .trim_matches('/');
                                    if rel_name.is_empty()
                                        || !seen_dirs.insert(rel_name.to_string())
                                    {
                                        continue;
                                    }
                                    let entry_path = if fixed_bucket.is_some() {
                                        RemotePath::new(format!("/{dir_clean}"))
                                    } else {
                                        RemotePath::new(format!("/{bucket}/{dir_clean}"))
                                    };
                                    buf.push(FileEntry {
                                        path: entry_path,
                                        name: rel_name.to_string(),
                                        kind: FileKind::Directory,
                                        resolved_kind: Some(FileKind::Directory),
                                        metadata: FileMetadata {
                                            mtime: obj.last_modified,
                                            ..Default::default()
                                        },
                                    });
                                } else {
                                    let rel_name =
                                        obj.key.strip_prefix(&prefix).unwrap_or(&obj.key);
                                    if rel_name.is_empty() {
                                        continue;
                                    }
                                    let entry_path = if fixed_bucket.is_some() {
                                        RemotePath::new(format!(
                                            "/{}",
                                            obj.key.trim_start_matches('/')
                                        ))
                                    } else {
                                        RemotePath::new(format!(
                                            "/{bucket}/{}",
                                            obj.key.trim_start_matches('/')
                                        ))
                                    };
                                    buf.push(FileEntry {
                                        path: entry_path,
                                        name: rel_name.to_string(),
                                        kind: FileKind::File,
                                        resolved_kind: Some(FileKind::File),
                                        metadata: FileMetadata {
                                            size: Some(obj.size),
                                            mtime: obj.last_modified,
                                            checksum: obj.etag,
                                            ..Default::default()
                                        },
                                    });
                                }

                                if buf.len() >= batch_size {
                                    let batch =
                                        std::mem::replace(&mut buf, Vec::with_capacity(batch_size));
                                    if tx.send(Ok(batch)).await.is_err() {
                                        return Ok(());
                                    }
                                }
                            }

                            match next {
                                Some(c) => cursor = Some(c),
                                None => break,
                            }
                        }

                        if !buf.is_empty() {
                            let _ = tx.send(Ok(buf)).await;
                        }
                    }
                }
                Ok(())
            }
            .await;

            if let Err(err) = res {
                let _ = tx.send(Err(err)).await;
            }
        });

        Ok(rx)
    }

    async fn stat(&self, path: &RemotePath) -> CoreResult<FileEntry> {
        match self.resolve_target(path)? {
            S3Target::ServiceRoot => Ok(FileEntry {
                path: RemotePath::root(),
                name: "/".to_string(),
                kind: FileKind::Directory,
                resolved_kind: Some(FileKind::Directory),
                metadata: FileMetadata::default(),
            }),
            S3Target::Bucket(bucket) => {
                self.client.head_bucket(&bucket).await?;
                Ok(FileEntry {
                    path: self.entry_path(&bucket, ""),
                    name: bucket,
                    kind: FileKind::Directory,
                    resolved_kind: Some(FileKind::Directory),
                    metadata: FileMetadata::default(),
                })
            }
            S3Target::Object { bucket, key } => {
                match self.client.head_object(&bucket, &key, false).await {
                    Ok(head) => Ok(FileEntry {
                        path: self.entry_path(&bucket, &key),
                        name: key.rsplit('/').next().unwrap_or(&key).to_string(),
                        kind: FileKind::File,
                        resolved_kind: Some(FileKind::File),
                        metadata: FileMetadata {
                            size: Some(head.size),
                            mtime: head.last_modified,
                            checksum: head.etag,
                            ..Default::default()
                        },
                    }),
                    Err(CoreError::NotFound(_)) => {
                        let prefix = format!("{}/", key.trim_end_matches('/'));
                        let (page, _) = self
                            .client
                            .list_objects_page(&bucket, &prefix, Some("/"), 1, None)
                            .await?;
                        if !page.contents.is_empty() || !page.common_prefixes.is_empty() {
                            Ok(FileEntry {
                                path: self.entry_path(&bucket, &key),
                                name: key.rsplit('/').next().unwrap_or(&key).to_string(),
                                kind: FileKind::Directory,
                                resolved_kind: Some(FileKind::Directory),
                                metadata: FileMetadata::default(),
                            })
                        } else {
                            Err(CoreError::NotFound(format!(
                                "S3 object or prefix not found: {path}"
                            )))
                        }
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    async fn lstat(&self, path: &RemotePath) -> CoreResult<FileEntry> {
        self.stat(path).await
    }

    async fn exists(&self, path: &RemotePath) -> CoreResult<bool> {
        match self.stat(path).await {
            Ok(_) => Ok(true),
            Err(CoreError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    async fn touch(&self, path: &RemotePath) -> CoreResult<()> {
        match self.resolve_target(path)? {
            S3Target::Object { bucket, key } => {
                // Older endpoints may ignore conditional PUT. Check first as well.
                match self.client.head_object(&bucket, &key, false).await {
                    Ok(_) => Err(CoreError::AlreadyExists(path.to_string())),
                    Err(CoreError::NotFound(_)) => {
                        self.client.create_empty_object(&bucket, &key).await
                    }
                    Err(e) => Err(e),
                }
            }
            _ => Err(CoreError::InvalidPath(
                "cannot touch service root or bucket; specify an object key".into(),
            )),
        }
    }

    async fn mkdir(&self, path: &RemotePath, _mode: Option<u32>) -> CoreResult<()> {
        match self.resolve_target(path)? {
            S3Target::ServiceRoot => {
                Err(CoreError::InvalidPath("cannot mkdir service root".into()))
            }
            S3Target::Bucket(bucket) => self.client.create_bucket(&bucket).await,
            S3Target::Object { bucket, key } => {
                let marker = format!("{}/", key.trim_end_matches('/'));
                self.client
                    .put_object(
                        &bucket,
                        &marker,
                        Bytes::new(),
                        Some("application/x-directory"),
                    )
                    .await
            }
        }
    }

    async fn mkdir_all(&self, path: &RemotePath, _mode: Option<u32>) -> CoreResult<()> {
        match self.resolve_target(path)? {
            S3Target::ServiceRoot => Ok(()),
            S3Target::Bucket(bucket) => {
                if self.client.head_bucket(&bucket).await.is_ok() {
                    Ok(())
                } else {
                    self.client.create_bucket(&bucket).await
                }
            }
            S3Target::Object { bucket, key } => {
                // Intentionally do NOT call create_bucket here so bucket-scoped IAM keys work cleanly.
                let marker = format!("{}/", key.trim_end_matches('/'));
                self.client
                    .put_object(
                        &bucket,
                        &marker,
                        Bytes::new(),
                        Some("application/x-directory"),
                    )
                    .await
            }
        }
    }

    async fn remove_file(&self, path: &RemotePath) -> CoreResult<()> {
        match self.resolve_target(path)? {
            S3Target::Object { bucket, key } => self.client.delete_object(&bucket, &key).await,
            _ => Err(CoreError::InvalidPath(
                "remove_file requires an object key".into(),
            )),
        }
    }

    async fn remove_dir(&self, path: &RemotePath) -> CoreResult<()> {
        match self.resolve_target(path)? {
            S3Target::ServiceRoot => Err(CoreError::InvalidPath("cannot remove root".into())),
            S3Target::Bucket(bucket) => self.client.delete_bucket(&bucket).await,
            S3Target::Object { bucket, key } => {
                let prefix = format!("{}/", key.trim_end_matches('/'));
                let (page, _) = self
                    .client
                    .list_objects_page(&bucket, &prefix, Some("/"), 10, None)
                    .await?;
                let has_other_items = page.contents.iter().any(|o| o.key != prefix)
                    || !page.common_prefixes.is_empty();
                if has_other_items {
                    return Err(CoreError::NotEmpty(format!("directory not empty: {path}")));
                }
                if page.contents.iter().any(|o| o.key == prefix) {
                    self.client.delete_object(&bucket, &prefix).await?;
                    Ok(())
                } else {
                    Err(CoreError::NotFound(format!("directory not found: {path}")))
                }
            }
        }
    }

    async fn remove_recursive(&self, path: &RemotePath) -> CoreResult<u64> {
        self.delete_tree(path, false).await
    }

    async fn remove_dir_recursive(&self, path: &RemotePath) -> CoreResult<u64> {
        self.delete_tree(path, true).await
    }

    async fn rename(&self, from: &RemotePath, to: &RemotePath) -> CoreResult<()> {
        if from == to {
            return Ok(());
        }
        self.copy_or_move(from, to, true, true).await
    }

    async fn symlink(&self, _link_path: &RemotePath, _target: &str) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support symlinks".into(),
        ))
    }

    async fn readlink(&self, _path: &RemotePath) -> CoreResult<String> {
        Err(CoreError::Unsupported(
            "S3 does not support symlinks".into(),
        ))
    }

    async fn hardlink(&self, _existing: &RemotePath, _new_link: &RemotePath) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support hardlinks".into(),
        ))
    }

    async fn chmod(&self, _path: &RemotePath, _opts: ChmodOptions) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support POSIX permissions".into(),
        ))
    }

    async fn chown(
        &self,
        _path: &RemotePath,
        _uid: Option<u32>,
        _gid: Option<u32>,
    ) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support POSIX chown".into(),
        ))
    }

    async fn set_timestamps(
        &self,
        _path: &RemotePath,
        _atime: Option<i64>,
        _mtime: Option<i64>,
    ) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support mutating object timestamps in-place".into(),
        ))
    }

    async fn quota(&self, _path: &RemotePath) -> CoreResult<Option<QuotaInfo>> {
        Ok(None)
    }

    async fn read_range(&self, path: &RemotePath, offset: u64, len: usize) -> CoreResult<Bytes> {
        self.read_range_at(path, offset, len, None).await
    }

    async fn read_range_at(
        &self,
        path: &RemotePath,
        offset: u64,
        len: usize,
        metadata: Option<&FileMetadata>,
    ) -> CoreResult<Bytes> {
        if len == 0 {
            return Ok(Bytes::new());
        }
        let etag = metadata.and_then(download_etag);
        if metadata.is_some() && etag.is_none() {
            // TransferManager restarts from zero for Unsupported.
            return Err(CoreError::Unsupported(
                "S3 resume requires a strong ETag".into(),
            ));
        }
        let S3Target::Object { bucket, key } = self.resolve_target(path)? else {
            return Err(CoreError::InvalidPath(
                "read_range requires an object".into(),
            ));
        };
        let end = offset.saturating_add(len as u64).saturating_sub(1);
        let resp = match self
            .client
            .get_object_at(&bucket, &key, Some((offset, Some(end))), etag)
            .await
        {
            Ok(r) => r,
            Err(CoreError::Protocol(msg))
                if msg.contains("416") || msg.contains("InvalidRange") =>
            {
                return Ok(Bytes::new());
            }
            Err(e) => return Err(e),
        };
        if resp.status() == StatusCode::PARTIAL_CONTENT
            && let Some(size) = metadata.and_then(|m| m.size)
        {
            validate_content_range(&resp, offset, end, size)?;
        }
        // Some endpoints ignore Range. Retain only the requested slice, even
        // when validating a small prefix of a multi-gigabyte object.
        let mut skip = if resp.status() == StatusCode::PARTIAL_CONTENT {
            0
        } else {
            offset
        };
        let mut stream = resp.bytes_stream();
        let mut data = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(map_reqwest_error)?;
            let start = skip.min(chunk.len() as u64) as usize;
            skip -= start as u64;
            let take = (len - data.len()).min(chunk.len() - start);
            data.extend_from_slice(&chunk[start..start + take]);
            if data.len() == len {
                break;
            }
        }
        Ok(Bytes::from(data))
    }

    async fn download_to_file(
        &self,
        remote: &RemotePath,
        local: &Path,
        offset: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let entry = self.stat(remote).await?;
        self.download_to_file_at(
            remote,
            local,
            offset,
            metrics,
            limiter,
            cancel,
            &entry.metadata,
        )
        .await
    }

    async fn download_to_file_at(
        &self,
        remote: &RemotePath,
        local: &Path,
        offset: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
        metadata: &FileMetadata,
    ) -> CoreResult<u64> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let S3Target::Object { bucket, key } = self.resolve_target(remote)? else {
            return Err(CoreError::InvalidPath(
                "download_to_file requires an object key".into(),
            ));
        };

        if let Some(parent) = local.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }

        let total_size = metadata
            .size
            .ok_or_else(|| CoreError::InvalidPath(remote.to_string()))?;
        let etag = download_etag(metadata);
        if offset > 0 && etag.is_none() {
            return Err(CoreError::Unsupported(
                "S3 resume requires a strong ETag".into(),
            ));
        }
        metrics.set_total_bytes(total_size);
        metrics.set_bytes_transferred(offset.min(total_size));

        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(offset == 0)
            .open(local)?;
        file.seek(SeekFrom::Start(offset))?;

        if offset >= total_size {
            return Ok(0);
        }

        // Commit ranges in order so interruption always leaves a contiguous prefix.
        // Limit buffering to four 4 MiB parts and never combine object revisions.
        const SEGMENT: u64 = 4 * 1024 * 1024;
        let parallel = self.client.cfg.multipart_concurrency.clamp(1, 4);
        if total_size > self.client.cfg.multipart_threshold
            && total_size - offset > SEGMENT
            && parallel > 1
            && etag.is_some()
        {
            let ranges = (offset..total_size).step_by(SEGMENT as usize);
            let mut parts = futures::stream::iter(ranges)
                .map(|start| {
                    let end = (start.saturating_add(SEGMENT) - 1).min(total_size - 1);
                    let (bucket, key) = (&bucket, &key);
                    let (metrics, cancel, limiter) = (&metrics, &cancel, &limiter);
                    async move {
                        metrics.wait_ready(cancel).await?;
                        let response = self
                            .client
                            .get_object_at(bucket, key, Some((start, Some(end))), etag)
                            .await?;
                        if response.status() == StatusCode::OK {
                            return Ok::<_, CoreError>(None);
                        }
                        validate_content_range(&response, start, end, total_size)?;
                        let expected = (end - start + 1) as usize;
                        let mut data = Vec::with_capacity(expected);
                        let mut stream = response.bytes_stream();
                        while let Some(chunk) = stream.next().await {
                            metrics.wait_ready(cancel).await?;
                            let chunk = chunk.map_err(map_reqwest_error)?;
                            if data.len() + chunk.len() > expected {
                                return Err(CoreError::Protocol("oversized S3 range".into()));
                            }
                            if let Some(lim) = limiter {
                                lim.acquire(chunk.len(), cancel).await?;
                            }
                            data.extend_from_slice(&chunk);
                        }
                        if data.len() != expected {
                            return Err(CoreError::Protocol("truncated S3 range".into()));
                        }
                        Ok(Some(data))
                    }
                })
                .buffered(parallel);
            let mut written = 0;
            while let Some(part) = parts.next().await {
                let Some(data) = part? else {
                    if written != 0 {
                        return Err(CoreError::Protocol("inconsistent S3 range support".into()));
                    }
                    break; // The endpoint ignored Range. Fall back to the streaming GET.
                };
                metrics.wait_ready(&cancel).await?;
                file.write_all(&data)?;
                written += data.len() as u64;
                metrics.add_bytes(data.len() as u64);
            }
            if written != 0 {
                file.flush()?;
                return Ok(written);
            }
        }

        let range = (offset > 0).then_some((offset, None));
        let resp = match self.client.get_object_at(&bucket, &key, range, etag).await {
            Ok(r) => r,
            Err(CoreError::Protocol(msg))
                if offset > 0 && (msg.contains("416") || msg.contains("InvalidRange")) =>
            {
                return Ok(0);
            }
            Err(e) => return Err(e),
        };

        let status = resp.status();
        if status == StatusCode::PARTIAL_CONTENT {
            validate_content_range(&resp, offset, total_size - 1, total_size)?;
        }
        let mut to_skip = if offset > 0 && status == StatusCode::OK {
            offset
        } else {
            0
        };

        let mut stream = resp.bytes_stream();
        let mut written: u64 = 0;

        while let Some(chunk_res) = stream.next().await {
            metrics.wait_ready(&cancel).await?;
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let chunk = chunk_res.map_err(map_reqwest_error)?;
            let slice = if to_skip > 0 {
                if (chunk.len() as u64) <= to_skip {
                    to_skip -= chunk.len() as u64;
                    continue;
                } else {
                    let s = &chunk[to_skip as usize..];
                    to_skip = 0;
                    s
                }
            } else {
                &chunk[..]
            };

            if slice.is_empty() {
                continue;
            }
            if let Some(lim) = &limiter {
                lim.acquire(slice.len(), &cancel).await?;
            }
            file.write_all(slice)?;
            let n = slice.len() as u64;
            written += n;
            metrics.add_bytes(n);
        }
        file.flush()?;
        Ok(written)
    }

    async fn upload_from_file(
        &self,
        local: &Path,
        remote: &RemotePath,
        offset: u64,
        _mode: Option<u32>,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let S3Target::Object { bucket, key } = self.resolve_target(remote)? else {
            return Err(CoreError::InvalidPath(
                "upload_from_file requires an object key".into(),
            ));
        };

        if offset != 0 {
            return Err(CoreError::Unsupported(
                "S3 PUT must start at offset zero".into(),
            ));
        }
        let file_size = std::fs::metadata(local)?.len();
        metrics.set_total_bytes(file_size);

        if file_size > self.client.cfg.multipart_threshold {
            return self
                .upload_multipart_from_file(
                    &bucket, &key, local, file_size, metrics, limiter, cancel,
                )
                .await;
        }

        let uploaded = self
            .client
            .put_object_from_file_single(&bucket, &key, local, file_size, metrics, limiter, cancel)
            .await?;
        Ok(uploaded)
    }

    async fn server_copy(
        &self,
        src: &RemotePath,
        dst: &RemotePath,
        recursive: bool,
    ) -> CoreResult<()> {
        self.copy_or_move(src, dst, recursive, false).await
    }

    async fn compress(
        &self,
        _sources: &[RemotePath],
        _archive: &RemotePath,
        _format: ArchiveFormat,
    ) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support server-side archive compression".into(),
        ))
    }

    async fn uncompress(&self, _archive: &RemotePath, _dest_dir: &RemotePath) -> CoreResult<()> {
        Err(CoreError::Unsupported(
            "S3 does not support server-side archive extraction".into(),
        ))
    }

    async fn checksum(&self, path: &RemotePath, algo: ChecksumAlgo) -> CoreResult<String> {
        let S3Target::Object { bucket, key } = self.resolve_target(path)? else {
            return Err(CoreError::InvalidPath(
                "checksum requires an object key".into(),
            ));
        };

        let head = self.client.head_object(&bucket, &key, true).await?;
        match algo {
            ChecksumAlgo::Sha256 => {
                if let Some(b64) = head.checksum_sha256_b64 {
                    if let Ok(raw) = BASE64.decode(b64.trim()) {
                        return Ok(hex::encode(raw));
                    }
                }
            }
            ChecksumAlgo::Sha1 => {
                if let Some(b64) = head.checksum_sha1_b64 {
                    if let Ok(raw) = BASE64.decode(b64.trim()) {
                        return Ok(hex::encode(raw));
                    }
                }
            }
            ChecksumAlgo::Md5 => {
                if let Some(etag) = head.etag {
                    let clean = etag.trim().trim_matches('"');
                    if clean.len() == 32
                        && !clean.contains('-')
                        && clean.chars().all(|c| c.is_ascii_hexdigit())
                    {
                        return Ok(clean.to_ascii_lowercase());
                    }
                }
            }
        }

        // Universal fallback (legacy servers, multipart ETags, or missing flexible checksums):
        // stream object and compute locally.
        let resp = self.client.get_object_response(&bucket, &key, None).await?;
        let mut stream = resp.bytes_stream();
        match algo {
            ChecksumAlgo::Sha256 => {
                let mut h = Sha256::new();
                while let Some(chunk) = stream.next().await {
                    h.update(&chunk.map_err(map_reqwest_error)?);
                }
                Ok(hex::encode(h.finalize()))
            }
            ChecksumAlgo::Sha1 => {
                let mut h = Sha1::new();
                while let Some(chunk) = stream.next().await {
                    h.update(&chunk.map_err(map_reqwest_error)?);
                }
                Ok(hex::encode(h.finalize()))
            }
            ChecksumAlgo::Md5 => {
                let mut h = Md5::new();
                while let Some(chunk) = stream.next().await {
                    h.update(&chunk.map_err(map_reqwest_error)?);
                }
                Ok(hex::encode(h.finalize()))
            }
        }
    }

    async fn find(&self, root: &RemotePath, query: &FindQuery) -> CoreResult<Vec<FileEntry>> {
        let mut results = Vec::new();
        let target = self.resolve_target(root)?;
        let buckets_to_scan: Vec<(String, String)> = match target {
            S3Target::ServiceRoot => self
                .client
                .list_buckets()
                .await?
                .into_iter()
                .map(|b| (b.name, String::new()))
                .collect(),
            S3Target::Bucket(b) => vec![(b, String::new())],
            S3Target::Object { bucket, key } => {
                vec![(bucket, format!("{}/", key.trim_end_matches('/')))]
            }
        };

        for (bucket, base_prefix) in buckets_to_scan {
            let mut seen_dirs = BTreeSet::new();
            let mut cursor: Option<ListCursor> = None;
            loop {
                let (page, next) = self
                    .client
                    .list_objects_page(&bucket, &base_prefix, None, 1000, cursor.as_ref())
                    .await?;

                for obj in page.contents {
                    if obj.key == base_prefix {
                        continue;
                    }
                    let rel = obj
                        .key
                        .strip_prefix(&base_prefix)
                        .unwrap_or(&obj.key)
                        .trim_end_matches('/');
                    if rel.is_empty() {
                        continue;
                    }

                    // Collect virtual intermediate directory entries when needed
                    let parts: Vec<&str> = rel.split('/').collect();
                    for depth_idx in 0..parts.len().saturating_sub(1) {
                        let depth = depth_idx + 1;
                        if query.max_depth.is_some_and(|m| depth > m) {
                            continue;
                        }
                        let dir_rel = parts[..=depth_idx].join("/");
                        if seen_dirs.insert(dir_rel.clone()) {
                            let dir_key = if base_prefix.is_empty() {
                                dir_rel
                            } else {
                                format!("{base_prefix}{dir_rel}")
                            };
                            let name = parts[depth_idx];
                            if matches_find_query(name, FileKind::Directory, None, query) {
                                results.push(FileEntry {
                                    path: self.entry_path(&bucket, &dir_key),
                                    name: name.to_string(),
                                    kind: FileKind::Directory,
                                    resolved_kind: Some(FileKind::Directory),
                                    metadata: FileMetadata::default(),
                                });
                            }
                        }
                    }

                    let depth = parts.len();
                    if query.max_depth.is_some_and(|m| depth > m) {
                        continue;
                    }
                    let is_dir_marker = obj.key.ends_with('/');
                    let kind = if is_dir_marker {
                        FileKind::Directory
                    } else {
                        FileKind::File
                    };
                    let name = parts.last().copied().unwrap_or(rel);
                    if is_dir_marker && !seen_dirs.insert(rel.to_string()) {
                        continue;
                    }
                    let size_opt = (!is_dir_marker).then_some(obj.size);
                    if matches_find_query(name, kind, size_opt, query) {
                        results.push(FileEntry {
                            path: self.entry_path(&bucket, obj.key.trim_end_matches('/')),
                            name: name.to_string(),
                            kind,
                            resolved_kind: Some(kind),
                            metadata: FileMetadata {
                                size: size_opt,
                                mtime: obj.last_modified,
                                checksum: obj.etag,
                                ..Default::default()
                            },
                        });
                    }
                }

                match next {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }
        }

        Ok(results)
    }

    async fn exec_command(&self, _cmd: &str) -> CoreResult<CommandOutput> {
        Err(CoreError::Unsupported(
            "S3 does not support remote shell command execution".into(),
        ))
    }

    fn open_terminal_args(&self, _path: &RemotePath) -> Vec<String> {
        Vec::new()
    }
}

fn matches_find_query(name: &str, kind: FileKind, size: Option<u64>, query: &FindQuery) -> bool {
    if let Some(req_kind) = query.kind {
        if req_kind != kind {
            return false;
        }
    }
    if let Some(min_sz) = query.min_size {
        if size.unwrap_or(0) < min_sz {
            return false;
        }
    }
    if let Some(max_sz) = query.max_size {
        if size.unwrap_or(0) > max_sz {
            return false;
        }
    }
    if let Some(glob) = &query.name_glob {
        if !glob_match(glob, name) {
            return false;
        }
    }
    true
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}
