use crate::error_map::map_sftp_error;
use crate::transport::SshConnection;
use chrono::{TimeZone, Utc};
use core_model::{
    ArchiveFormat, ChecksumAlgo, CoreError, CoreResult, FileEntry, FileKind, FileMetadata,
    PosixPermissions, QuotaInfo, RemotePath, shell_quote_str,
};
use core_proto::{ChmodOptions, CommandOutput, FindQuery};
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, FileType, StatusCode};
use std::collections::VecDeque;

pub fn attrs_to_metadata(attrs: &FileAttributes, symlink_target: Option<String>) -> FileMetadata {
    FileMetadata {
        size: attrs.size,
        permissions: attrs.permissions.map(PosixPermissions),
        uid: attrs.uid,
        gid: attrs.gid,
        owner: attrs.user.clone(),
        group: attrs.group.clone(),
        atime: attrs
            .atime
            .and_then(|s| Utc.timestamp_opt(i64::from(s), 0).single()),
        mtime: attrs
            .mtime
            .and_then(|s| Utc.timestamp_opt(i64::from(s), 0).single()),
        symlink_target,
        checksum: None,
    }
}

pub fn file_type_to_kind(ft: FileType) -> FileKind {
    match ft {
        FileType::Dir => FileKind::Directory,
        FileType::File => FileKind::File,
        FileType::Symlink => FileKind::Symlink,
        FileType::Other => FileKind::Other,
    }
}

pub fn build_entry(
    path: RemotePath,
    name: String,
    attrs: &FileAttributes,
    symlink_target: Option<String>,
    resolved_kind: Option<FileKind>,
) -> FileEntry {
    FileEntry {
        path,
        name,
        kind: file_type_to_kind(attrs.file_type()),
        resolved_kind,
        metadata: attrs_to_metadata(attrs, symlink_target),
    }
}

pub async fn stat_entry(
    raw: &RawSftpSession,
    path: &RemotePath,
    follow_links: bool,
) -> CoreResult<FileEntry> {
    let attrs = if follow_links {
        raw.stat(path.as_str()).await.map_err(map_sftp_error)?.attrs
    } else {
        raw.lstat(path.as_str())
            .await
            .map_err(map_sftp_error)?
            .attrs
    };
    let kind = file_type_to_kind(attrs.file_type());
    let (symlink_target, resolved_kind) = if kind == FileKind::Symlink {
        let target = raw
            .readlink(path.as_str())
            .await
            .ok()
            .and_then(|n| n.files.into_iter().next().map(|f| f.filename));
        let rkind = raw
            .stat(path.as_str())
            .await
            .ok()
            .map(|a| file_type_to_kind(a.attrs.file_type()));
        (target, rkind)
    } else {
        (None, None)
    };
    let name = path.file_name().unwrap_or("/").to_string();
    Ok(FileEntry {
        path: path.clone(),
        name,
        kind,
        resolved_kind,
        metadata: attrs_to_metadata(&attrs, symlink_target),
    })
}

pub async fn mkdir_all_remote(
    raw: &RawSftpSession,
    path: &RemotePath,
    mode: Option<u32>,
) -> CoreResult<()> {
    let mut stack = Vec::new();
    let mut cur = path.clone();
    loop {
        if cur.is_root() || cur.as_str() == "." {
            break;
        }
        match raw.stat(cur.as_str()).await {
            Ok(a) if a.attrs.is_dir() => break,
            Ok(_) => {
                return Err(CoreError::AlreadyExists(format!(
                    "path component is not a directory: {cur}"
                )));
            }
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => {
                stack.push(cur.clone());
                match cur.parent() {
                    Some(p) => cur = p,
                    None => break,
                }
            }
            Err(e) => return Err(map_sftp_error(e)),
        }
    }

    let mut attrs = FileAttributes::default();
    if let Some(m) = mode {
        attrs.permissions = Some(m & 0o7777);
    }

    while let Some(dir) = stack.pop() {
        match raw.mkdir(dir.as_str(), attrs.clone()).await {
            Ok(_) => {}
            Err(e) => {
                // Race-safe: check if another concurrent task created it
                if raw.stat(dir.as_str()).await.is_ok_and(|a| a.attrs.is_dir()) {
                    continue;
                }
                return Err(map_sftp_error(e));
            }
        }
    }
    Ok(())
}

pub async fn remove_recursive_sftp(raw: &RawSftpSession, root: &RemotePath) -> CoreResult<u64> {
    let entry = stat_entry(raw, root, false).await?;
    if entry.kind != FileKind::Directory {
        raw.remove(root.as_str()).await.map_err(map_sftp_error)?;
        return Ok(1);
    }

    let mut count = 0u64;
    let mut dirs_to_visit = vec![root.clone()];
    let mut dirs_post_order = Vec::new();

    while let Some(dir) = dirs_to_visit.pop() {
        dirs_post_order.push(dir.clone());
        let handle = raw
            .opendir(dir.as_str())
            .await
            .map_err(map_sftp_error)?
            .handle;
        loop {
            match raw.readdir(handle.clone()).await {
                Ok(name) => {
                    for f in name.files {
                        if f.filename == "." || f.filename == ".." {
                            continue;
                        }
                        let child = dir.join(&f.filename);
                        if f.attrs.is_dir() {
                            dirs_to_visit.push(child);
                        } else {
                            raw.remove(child.as_str()).await.map_err(map_sftp_error)?;
                            count += 1;
                        }
                    }
                }
                Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                Err(e) => {
                    let _ = raw.close(handle).await;
                    return Err(map_sftp_error(e));
                }
            }
        }
        raw.close(handle).await.map_err(map_sftp_error)?;
    }

    while let Some(dir) = dirs_post_order.pop() {
        raw.rmdir(dir.as_str()).await.map_err(map_sftp_error)?;
        count += 1;
    }

    Ok(count)
}

pub async fn chmod_sftp(
    raw: &RawSftpSession,
    root: &RemotePath,
    opts: ChmodOptions,
) -> CoreResult<()> {
    let mode_attrs = || FileAttributes {
        permissions: Some(opts.mode & 0o7777),
        ..Default::default()
    };

    if !opts.recursive {
        let entry = stat_entry(raw, root, false).await?;
        let is_dir = entry.kind == FileKind::Directory;
        if (opts.dirs_only && !is_dir) || (opts.files_only && is_dir) {
            return Ok(());
        }
        raw.setstat(root.as_str(), mode_attrs())
            .await
            .map_err(map_sftp_error)?;
        return Ok(());
    }

    let mut queue = VecDeque::from([root.clone()]);
    while let Some(path) = queue.pop_front() {
        let entry = stat_entry(raw, &path, false).await?;
        let is_dir = entry.kind == FileKind::Directory;
        let should_apply = (!opts.dirs_only && !opts.files_only)
            || (opts.dirs_only && is_dir)
            || (opts.files_only && !is_dir);

        if should_apply {
            raw.setstat(path.as_str(), mode_attrs())
                .await
                .map_err(map_sftp_error)?;
        }

        if is_dir {
            let handle = raw
                .opendir(path.as_str())
                .await
                .map_err(map_sftp_error)?
                .handle;
            loop {
                match raw.readdir(handle.clone()).await {
                    Ok(name) => {
                        for f in name.files {
                            if f.filename == "." || f.filename == ".." {
                                continue;
                            }
                            if !f.attrs.is_symlink() {
                                queue.push_back(path.join(&f.filename));
                            }
                        }
                    }
                    Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                    Err(e) => {
                        let _ = raw.close(handle).await;
                        return Err(map_sftp_error(e));
                    }
                }
            }
            raw.close(handle).await.map_err(map_sftp_error)?;
        }
    }

    Ok(())
}

pub async fn quota_df_fallback(
    conn: &SshConnection,
    path: &RemotePath,
) -> CoreResult<Option<QuotaInfo>> {
    let cmd = format!("df -Pk {}", path.shell_quote());
    let out = conn.exec_command(&cmd).await?;
    if out.exit_code != Some(0) {
        return Ok(None);
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let Some(line) = stdout.lines().nth(1) else {
        return Ok(None);
    };
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 4 {
        return Ok(None);
    }
    let total_kb = cols[1].parse::<u64>().ok();
    let used_kb = cols[2].parse::<u64>().ok();
    let avail_kb = cols[3].parse::<u64>().ok();
    if let (Some(t), Some(u), Some(a)) = (total_kb, used_kb, avail_kb) {
        Ok(Some(QuotaInfo {
            total_bytes: t * 1024,
            used_bytes: u * 1024,
            available_bytes: a * 1024,
            total_inodes: None,
            available_inodes: None,
        }))
    } else {
        Ok(None)
    }
}

pub async fn server_copy_exec(
    conn: &SshConnection,
    src: &RemotePath,
    dst: &RemotePath,
    recursive: bool,
) -> CoreResult<()> {
    let flag = if recursive { "-Rp" } else { "-p" };
    let cmd = format!("cp {flag} {} {}", src.shell_quote(), dst.shell_quote());
    ensure_exec_ok(conn.exec_command(&cmd).await?, "cp")
}

pub async fn compress_exec(
    conn: &SshConnection,
    sources: &[RemotePath],
    archive: &RemotePath,
    format: ArchiveFormat,
) -> CoreResult<()> {
    if sources.is_empty() {
        return Err(CoreError::InvalidPath(
            "no sources given to compress".into(),
        ));
    }

    let first_parent = sources[0].parent().unwrap_or_else(RemotePath::root);

    let mut rel_items = Vec::with_capacity(sources.len());
    for s in sources {
        let rel = s
            .relative_to(&first_parent)
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| s.file_name().unwrap_or(".").to_string());
        rel_items.push(shell_quote_str(&rel));
    }
    let items_joined = rel_items.join(" ");

    let cmd = match format {
        ArchiveFormat::TarGz => format!(
            "tar -czf {} -C {} {items_joined}",
            archive.shell_quote(),
            first_parent.shell_quote()
        ),
        ArchiveFormat::TarBz2 => format!(
            "tar -cjf {} -C {} {items_joined}",
            archive.shell_quote(),
            first_parent.shell_quote()
        ),
        ArchiveFormat::TarXz => format!(
            "tar -cJf {} -C {} {items_joined}",
            archive.shell_quote(),
            first_parent.shell_quote()
        ),
        ArchiveFormat::Tar => format!(
            "tar -cf {} -C {} {items_joined}",
            archive.shell_quote(),
            first_parent.shell_quote()
        ),
        ArchiveFormat::Zip => format!(
            "cd {} && zip -qr {} {items_joined}",
            first_parent.shell_quote(),
            archive.shell_quote()
        ),
    };

    ensure_exec_ok(conn.exec_command(&cmd).await?, "compress")
}

pub async fn uncompress_exec(
    conn: &SshConnection,
    archive: &RemotePath,
    dest_dir: &RemotePath,
) -> CoreResult<()> {
    let lower = archive.as_str().to_ascii_lowercase();
    let cmd = if lower.ends_with(".zip") {
        format!(
            "mkdir -p {} && unzip -oq {} -d {}",
            dest_dir.shell_quote(),
            archive.shell_quote(),
            dest_dir.shell_quote()
        )
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        format!(
            "mkdir -p {} && tar -xzf {} -C {}",
            dest_dir.shell_quote(),
            archive.shell_quote(),
            dest_dir.shell_quote()
        )
    } else if lower.ends_with(".tar.bz2") || lower.ends_with(".tbz2") {
        format!(
            "mkdir -p {} && tar -xjf {} -C {}",
            dest_dir.shell_quote(),
            archive.shell_quote(),
            dest_dir.shell_quote()
        )
    } else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
        format!(
            "mkdir -p {} && tar -xJf {} -C {}",
            dest_dir.shell_quote(),
            archive.shell_quote(),
            dest_dir.shell_quote()
        )
    } else if lower.ends_with(".tar") {
        format!(
            "mkdir -p {} && tar -xf {} -C {}",
            dest_dir.shell_quote(),
            archive.shell_quote(),
            dest_dir.shell_quote()
        )
    } else {
        return Err(CoreError::Unsupported(format!(
            "unknown archive extension: {}",
            archive
        )));
    };

    ensure_exec_ok(conn.exec_command(&cmd).await?, "uncompress")
}

pub async fn checksum_exec(
    conn: &SshConnection,
    path: &RemotePath,
    algo: ChecksumAlgo,
) -> CoreResult<String> {
    let q = path.shell_quote();
    let cmd = match algo {
        ChecksumAlgo::Sha256 => {
            format!(
                "if command -v sha256sum >/dev/null 2>&1; then sha256sum {q}; else shasum -a 256 {q}; fi"
            )
        }
        ChecksumAlgo::Sha1 => {
            format!(
                "if command -v sha1sum >/dev/null 2>&1; then sha1sum {q}; else shasum -a 1 {q}; fi"
            )
        }
        ChecksumAlgo::Md5 => {
            format!("if command -v md5sum >/dev/null 2>&1; then md5sum {q}; else md5 -q {q}; fi")
        }
    };
    let out = conn.exec_command(&cmd).await?;
    ensure_exec_ok(out.clone(), "checksum")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let hash = stdout
        .split_whitespace()
        .next()
        .ok_or_else(|| CoreError::Protocol("empty checksum output".into()))?;
    Ok(hash.to_lowercase())
}

pub async fn find_sftp_walk(
    raw: &RawSftpSession,
    root: &RemotePath,
    query: &FindQuery,
    follow_links: bool,
) -> CoreResult<Vec<FileEntry>> {
    let mut results = Vec::new();
    let mut queue = VecDeque::from([(root.clone(), 0usize)]);

    while let Some((dir, depth)) = queue.pop_front() {
        if let Some(max_d) = query.max_depth {
            if depth >= max_d {
                continue;
            }
        }
        let handle = raw
            .opendir(dir.as_str())
            .await
            .map_err(map_sftp_error)?
            .handle;
        loop {
            match raw.readdir(handle.clone()).await {
                Ok(name) => {
                    for f in name.files {
                        if f.filename == "." || f.filename == ".." {
                            continue;
                        }
                        let child_path = dir.join(&f.filename);
                        let mut kind = file_type_to_kind(f.attrs.file_type());
                        let mut resolved_kind = None;
                        let mut symlink_target = None;
                        if kind == FileKind::Symlink {
                            symlink_target = raw
                                .readlink(child_path.as_str())
                                .await
                                .ok()
                                .and_then(|n| n.files.into_iter().next().map(|x| x.filename));
                            if follow_links {
                                resolved_kind = raw
                                    .stat(child_path.as_str())
                                    .await
                                    .ok()
                                    .map(|a| file_type_to_kind(a.attrs.file_type()));
                            }
                        }

                        if kind == FileKind::Directory {
                            queue.push_back((child_path.clone(), depth + 1));
                        } else if kind == FileKind::Symlink
                            && follow_links
                            && resolved_kind == Some(FileKind::Directory)
                        {
                            queue.push_back((child_path.clone(), depth + 1));
                        }

                        let entry = build_entry(
                            child_path,
                            f.filename,
                            &f.attrs,
                            symlink_target,
                            resolved_kind,
                        );

                        if matches_query(&entry, query) {
                            results.push(entry);
                        }
                        let _ = &mut kind;
                    }
                }
                Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                Err(e) => {
                    let _ = raw.close(handle).await;
                    return Err(map_sftp_error(e));
                }
            }
        }
        raw.close(handle).await.map_err(map_sftp_error)?;
    }

    Ok(results)
}

pub fn matches_query(entry: &FileEntry, query: &FindQuery) -> bool {
    if let Some(kind) = query.kind {
        if entry.kind != kind {
            return false;
        }
    }
    if let Some(min_sz) = query.min_size {
        if entry.metadata.size.unwrap_or(0) < min_sz {
            return false;
        }
    }
    if let Some(max_sz) = query.max_size {
        if entry.metadata.size.unwrap_or(0) > max_sz {
            return false;
        }
    }
    if let Some(glob) = &query.name_glob {
        if !glob_match(glob, &entry.name) {
            return false;
        }
    }
    true
}

/// Simple `*` and `?` wildcard matcher for `find` queries.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star_pi, mut star_ti) = (None, 0);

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

fn ensure_exec_ok(out: CommandOutput, op: &str) -> CoreResult<()> {
    match out.exit_code {
        Some(0) => Ok(()),
        code => {
            let err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let lower = err_msg.to_lowercase();
            if lower.contains("permission denied") {
                Err(CoreError::PermissionDenied(err_msg))
            } else if lower.contains("no such file") {
                Err(CoreError::NotFound(err_msg))
            } else if lower.contains("not allowed") || lower.contains("sftp-only") {
                Err(CoreError::Unsupported(err_msg))
            } else {
                Err(CoreError::Protocol(format!(
                    "remote `{op}` failed (exit {code:?}): {err_msg}"
                )))
            }
        }
    }
}
