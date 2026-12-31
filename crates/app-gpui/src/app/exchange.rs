//! Portable bookmark fields only. Never accept Keychain IDs, executable
//! commands, local key paths or AWS credential sources from a file.
use super::*;
use crate::passwords;
use core_store::{AppStore, CredentialStore};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ROWS: usize = 5000;

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Row {
    #[serde(alias = "name", alias = "名称", alias = "书签名称")]
    nickname: String,
    #[serde(alias = "协议", alias = "type")]
    protocol: String,
    #[serde(alias = "ip", alias = "主机", alias = "hostname")]
    host: String,
    #[serde(alias = "端口")]
    port: Option<u16>,
    #[serde(alias = "user", alias = "用户名")]
    username: String,
    #[serde(alias = "auth_method", alias = "认证方式")]
    auth: String,
    #[serde(alias = "密码")]
    password: Option<String>,
    #[serde(alias = "path", alias = "目录")]
    default_path: String,
    #[serde(alias = "分组", alias = "category")]
    group: String,
    #[serde(alias = "跳板机", alias = "proxyJump", alias = "proxyjump")]
    proxy_jump: String,
    #[serde(alias = "备注")]
    notes: String,
    region: String,
    bucket: String,
    use_tls: Option<bool>,
    signature_version: Option<S3SignatureVersion>,
    addressing_style: Option<S3AddressingStyle>,
    list_api_version: Option<S3ListApiVersion>,
    // Distinguish spreadsheet protection added on export from literal apostrophes.
    csv_escaped: Option<bool>,
}

struct Entry {
    profile: SftpProfile,
    group: Option<String>,
    password: Option<String>,
}

struct Plan {
    entries: Vec<Entry>,
    skipped: usize,
}

fn optional(s: String) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.trim().to_owned())
}

fn plain_name(s: &str) -> bool {
    !s.starts_with('-')
        && !s
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || ";&|`$<>\\\"'(){}!".contains(c))
}

impl Row {
    fn protect_csv(&mut self, writing: bool) {
        if !writing && self.csv_escaped != Some(true) {
            return;
        }
        let mut changed = false;
        for text in [
            &mut self.nickname,
            &mut self.protocol,
            &mut self.host,
            &mut self.username,
            &mut self.default_path,
            &mut self.group,
            &mut self.proxy_jump,
            &mut self.notes,
            &mut self.region,
            &mut self.bucket,
        ]
        .into_iter()
        .chain(self.password.iter_mut())
        {
            if writing
                && (text.starts_with('\'')
                    || text.trim_start().starts_with(['=', '+', '-', '@'])
                    || text.starts_with(['\t', '\r', '\n']))
            {
                text.insert(0, '\'');
                changed = true;
            } else if !writing && text.starts_with('\'') {
                text.remove(0);
            }
        }
        self.csv_escaped = changed.then_some(true);
    }

    fn entry(self) -> Result<Entry, &'static str> {
        let host = self.host.trim();
        if host.is_empty()
            || !plain_name(host)
            || host.contains(['@', '/', '#', '?'])
            || (host.contains(':')
                && host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::Ipv6Addr>()
                    .is_err())
        {
            return Err(tr("请检查主机名，端口需单独填写"));
        }
        let protocol = match self.protocol.trim().to_ascii_lowercase().as_str() {
            "" | "ssh" | "sftp" => ProtocolKind::Sftp,
            "ftp" => ProtocolKind::Ftp,
            "ftps" => ProtocolKind::Ftps,
            "ftps-implicit" | "ftps_implicit" => ProtocolKind::FtpsImplicit,
            "s3" => ProtocolKind::S3,
            _ => return Err(tr("不支持的协议")),
        };
        if self.port == Some(0) {
            return Err(tr("端口应为 1 到 65535 的整数"));
        }
        let mut p = if protocol == ProtocolKind::S3 {
            SftpProfile::new_s3(host)
        } else {
            SftpProfile::new(host.trim_matches(['[', ']']))
        };
        p.protocol = protocol;
        match self.auth.trim().to_ascii_lowercase().as_str() {
            "" | "auto" | "自动" => {}
            "key" | "publickey" | "certificate" | "cert" | "密钥" | "证书" | "仅密钥 / 证书"
                if protocol == ProtocolKind::Sftp =>
            {
                p.set_ssh_key_only(true)
            }
            _ => return Err(tr("认证方式请填 auto 或 key，key 仅适用于 SSH / SFTP")),
        }
        p.nickname = optional(self.nickname).unwrap_or_else(|| p.host.clone());
        p.username = optional(self.username);
        p.port = self.port;
        p.default_path = optional(self.default_path);
        p.proxy_jump = optional(self.proxy_jump);
        p.notes = optional(self.notes);
        if p.nickname.chars().any(char::is_control)
            || p.default_path
                .as_deref()
                .is_some_and(|s| s.chars().any(char::is_control))
            || p.username.as_deref().is_some_and(|u| {
                u.chars().any(char::is_control)
                    || (protocol == ProtocolKind::Sftp && !plain_name(u))
            })
        {
            return Err(tr("书签名称、用户名或路径无效"));
        }
        if let Some(jump) = &p.proxy_jump
            && (protocol != ProtocolKind::Sftp
                || !plain_name(jump)
                || proto_sftp::JumpHop::parse_list(jump).is_err())
        {
            return Err(tr("跳板机格式无效"));
        }
        if protocol.is_ftp() {
            proto_sftp::rclone::ftp::validate(&p).map_err(|_| tr("请检查 FTP 主机与用户名"))?;
        }
        if p.is_s3() {
            p.s3 = Some(S3Options {
                region: optional(self.region).unwrap_or_else(|| "us-east-1".into()),
                bucket: optional(self.bucket),
                use_tls: self.use_tls.unwrap_or(true),
                inherit_aws_defaults: false,
                signature_version: self.signature_version.unwrap_or_default(),
                addressing_style: self.addressing_style.unwrap_or_default(),
                list_api_version: self.list_api_version.unwrap_or_default(),
                ..Default::default()
            });
        }
        let group = optional(self.group);
        if group
            .as_ref()
            .is_some_and(|g| g.chars().count() > 32 || g.chars().any(char::is_control))
        {
            return Err(tr("分组名称须为 1–32 个字符"));
        }
        let password = self.password.filter(|s| !s.is_empty());
        if let Some(pw) = &password {
            if p.ssh_key_only() {
                return Err(tr("仅密钥 / 证书模式请留空密码"));
            }
            if protocol != ProtocolKind::Sftp {
                return Err(tr("仅 SSH / SFTP 书签可导入密码"));
            }
            if pw.contains(['\0', '\r', '\n']) {
                return Err(tr("密码不能包含换行或空字符"));
            }
        }
        Ok(Entry {
            profile: p,
            group,
            password,
        })
    }

    fn export(p: &SftpProfile, group: String, password: Option<String>) -> Self {
        let s = p.s3.as_ref();
        Self {
            nickname: p.nickname.clone(),
            protocol: p.protocol.scheme().into(),
            host: p.host.clone(),
            port: p.port,
            username: p.username.clone().unwrap_or_default(),
            auth: if p.ssh_key_only() {
                "key".into()
            } else if p.protocol == ProtocolKind::Sftp {
                "auto".into()
            } else {
                String::new()
            },
            password,
            default_path: p.default_path.clone().unwrap_or_default(),
            group,
            proxy_jump: p.proxy_jump.clone().unwrap_or_default(),
            notes: p.notes.clone().unwrap_or_default(),
            region: s.map(|s| s.region.clone()).unwrap_or_default(),
            bucket: s.and_then(|s| s.bucket.clone()).unwrap_or_default(),
            use_tls: s.map(|s| s.use_tls),
            signature_version: s.map(|s| s.signature_version),
            addressing_style: s.map(|s| s.addressing_style),
            list_api_version: s.map(|s| s.list_api_version),
            csv_escaped: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Json,
    Csv,
}
impl Format {
    fn at(path: &Path) -> Result<Self, String> {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "json" => Ok(Self::Json),
            "csv" => Ok(Self::Csv),
            _ => Err(tr("请选择 .json 或 .csv 文件").into()),
        }
    }
    fn parse(self, bytes: &[u8]) -> Result<Vec<Entry>, String> {
        let bytes = bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes);
        let bad = |n: usize| {
            tf!(
                "第 {n} 条记录格式有误，请检查字段和端口",
                "Invalid record {n}. Check fields and port."
            )
        };
        let mut rows = Vec::new();
        let mut add = |row: Row| {
            let n = rows.len() + 1;
            if n > MAX_ROWS {
                return Err(tr("最多导入 5000 条书签，文件不超过 8 MiB").to_owned());
            }
            rows.push(
                row.entry()
                    .map_err(|e| tf!("第 {n} 条 · {e}", "Record {n} · {e}"))?,
            );
            Ok(())
        };
        match self {
            Self::Json => {
                let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| {
                    tf!("JSON 第 {} 行格式有误", "Invalid JSON on line {}", e.line())
                })?;
                let values = match json {
                    serde_json::Value::Array(v) => v,
                    serde_json::Value::Object(mut obj) => match obj.remove("bookmarks") {
                        Some(serde_json::Value::Array(v)) => v,
                        _ => return Err(tr("请使用 JSON 书签数组").into()),
                    },
                    _ => return Err(tr("请使用 JSON 书签数组").into()),
                };
                for (i, mut v) in values.into_iter().enumerate() {
                    if !v.is_object() {
                        return Err(bad(i + 1));
                    }
                    for key in ["port", "端口"] {
                        if let Some(port) = v.get(key).and_then(|s| s.as_str()) {
                            v[key] = if port.trim().is_empty() {
                                serde_json::Value::Null
                            } else {
                                port.trim().parse::<u16>().map_err(|_| bad(i + 1))?.into()
                            };
                        }
                    }
                    add(serde_json::from_value(v).map_err(|_| bad(i + 1))?)?;
                }
            }
            Self::Csv => {
                let mut reader = csv::ReaderBuilder::new()
                    .trim(csv::Trim::Headers)
                    .from_reader(bytes);
                let headers = reader
                    .headers()
                    .map_err(|_| bad(1))?
                    .iter()
                    .map(str::to_ascii_lowercase)
                    .collect::<csv::StringRecord>();
                for (i, r) in reader.records().enumerate() {
                    let mut row: Row = r
                        .and_then(|r| r.deserialize(Some(&headers)))
                        .map_err(|_| bad(i + 1))?;
                    row.protect_csv(false);
                    add(row)?;
                }
            }
        }
        if rows.is_empty() {
            return Err(tr("文件中没有书签").into());
        }
        Ok(rows)
    }

    fn encode(self, mut rows: Vec<Row>) -> Result<Vec<u8>, String> {
        let error = || tr("无法生成书签文件").to_owned();
        if self == Self::Json {
            return serde_json::to_vec_pretty(&rows).map_err(|_| error());
        }
        let mut writer = csv::Writer::from_writer(vec![239, 187, 191]);
        for row in &mut rows {
            row.protect_csv(true);
            writer.serialize(row).map_err(|_| error())?;
        }
        writer.into_inner().map_err(|_| error())
    }
}

fn identity(p: &SftpProfile) -> impl std::hash::Hash + Eq + use<> {
    (
        p.protocol,
        p.nickname.clone(),
        p.host.to_ascii_lowercase(),
        p.port,
        p.username.clone(),
        p.ssh_key_only(),
        p.default_path.clone(),
        p.proxy_jump.clone(),
        p.s3.as_ref().map(|s| s.bucket.clone()),
    )
}

fn prepare(db: &AppStore, path: &Path) -> Result<Plan, String> {
    let error = || tr("无法读取书签文件").to_owned();
    let format = Format::at(path)?;
    if !path.is_file() {
        return Err(error());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| error())?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr("最多导入 5000 条书签，文件不超过 8 MiB").into());
    }
    let mut entries = format.parse(&bytes)?;
    let mut seen = db
        .list_bookmarks()
        .map_err(|_| error())?
        .iter()
        .map(identity)
        .collect::<HashSet<_>>();
    let count = entries.len();
    entries.retain(|e| seen.insert(identity(&e.profile)));
    Ok(Plan {
        skipped: count - entries.len(),
        entries,
    })
}

fn apply(
    db: &AppStore,
    keys: &dyn CredentialStore,
    plan: Plan,
    include: bool,
) -> Result<(), String> {
    let mut staged = Vec::new();
    let mut rows = Vec::new();
    let result = (|| {
        for e in plan.entries {
            let mut p = e.profile;
            if include && let Some(pw) = e.password {
                staged.push(
                    passwords::stage(&mut p, keys, &pw)
                        .map_err(|_| tr("密码保存失败，请检查钥匙串授权或只导入书签"))?,
                );
            }
            rows.push((p, e.group));
        }
        db.import_bookmarks(&rows)
            .map_err(|_| tr("书签导入失败，未写入任何书签").to_owned())
    })();
    if result.is_err() {
        let mut incomplete = false;
        for key in staged {
            incomplete |= keys.delete_password(&key).is_err();
        }
        if incomplete {
            return Err(tr("导入失败，部分新密码无法清理，请检查系统钥匙串").into());
        }
    }
    result
}

fn export(
    db: &AppStore,
    keys: &dyn CredentialStore,
    profiles: &[Arc<SftpProfile>],
    include: bool,
    path: &Path,
) -> Result<(), String> {
    let format = Format::at(path)?;
    if profiles.len() > MAX_ROWS {
        return Err(tr("请按分组导出，每批最多 5000 条、8 MiB").into());
    }
    if path.symlink_metadata().is_ok() {
        return Err(tr("文件已存在，请换一个文件名").into());
    }
    let groups = db.bookmark_groups().map_err(|_| tr("无法读取分组"))?;
    let mut rows = Vec::new();
    for p in profiles {
        if p.proxy_command.is_some() || p.ssh_config_path.is_some() {
            return Err(tr("含本机专用 SSH 配置或 ProxyCommand，无法安全导出").into());
        }
        let group = groups
            .members
            .get(&p.id)
            .and_then(|id| groups.names.iter().find(|(gid, _)| id == gid))
            .map(|(_, n)| n.clone())
            .unwrap_or_default();
        let password = if include
            && !p.ssh_key_only()
            && p.ssh_login.is_some()
            && p.protocol == ProtocolKind::Sftp
        {
            Some(
                passwords::read(p, keys)
                    .ok()
                    .flatten()
                    .ok_or_else(|| tr("无法读取已保存密码，请检查钥匙串或仅导出书签").to_owned())?,
            )
        } else {
            None
        };
        rows.push(Row::export(p, group, password));
    }
    let bytes = format.encode(rows)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr("请按分组导出，每批最多 5000 条、8 MiB").into());
    }
    let failed = |_: std::io::Error| tr("写入失败，请检查文件夹权限").to_owned();
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))).map_err(failed)?;
    tmp.write_all(&bytes).map_err(failed)?;
    tmp.as_file().sync_all().map_err(failed)?;
    tmp.persist_noclobber(path).map_err(|err| {
        if err.error.kind() == std::io::ErrorKind::AlreadyExists {
            tr("文件已存在，请换一个文件名").to_owned()
        } else {
            failed(err.error)
        }
    })?;
    Ok(())
}

impl MySftpApp {
    fn exchange_result(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        let error = result.is_err();
        let text = result.unwrap_or_else(|s| s);
        if self.bookmarks_open {
            self.exchange_notice = Some((text, error));
            cx.notify();
        } else {
            self.set_status(text, error, cx);
        }
    }

    fn show_imported_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.bookmark_category = BookmarkCategory::All;
        self.groups.filter = groups::Filter::All;
        self.bookmark_filter.update(cx, |input, cx| input.clear(cx));
        self.reload_bookmarks();
        cx.emit(BookmarksChanged);
    }

    pub(super) fn import_batch(&mut self, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                tf!(
                    "选择 JSON、CSV 或 .duck 书签",
                    "Choose a JSON, CSV or .duck bookmark file"
                )
                .into(),
            ),
        });
        let bridge = self.bridge.clone();
        let db = self.bridge.store.clone();
        let rt = self.bridge.rt.clone();
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = pick.await else { return };
            let Some(path) = paths.pop() else { return };
            if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("duck")) {
                let result = rt.spawn_blocking(move || bridge.import_duck_file(&path))
                    .await.map_err(|_| tr("无法读取书签文件").to_string())
                    .and_then(|r| r.map_err(|e| tf!("导入 .duck 失败 · {e}", "Could not import .duck bookmark · {e}")));
                let _ = this.update(cx, |s, cx| {
                    let message = result.map(|p| {
                        s.show_imported_bookmarks(cx);
                        tf!("已导入书签 {}", "Imported bookmark {}", p.nickname)
                    });
                    s.exchange_result(message,cx);
                });
                return;
            }
            let source = db.clone();
            let plan = rt.spawn_blocking(move || prepare(&source, &path))
                .await.unwrap_or_else(|_| Err(tr("无法读取书签文件").into()));
            let plan = match plan {
                Ok(plan) => plan,
                Err(err) => {
                    let _ = this.update(cx, |s, cx| s.exchange_result(Err(err), cx));
                    return;
                }
            };
            let count = plan.entries.len();
            let skipped = plan.skipped;
            let key_only = plan.entries.iter().filter(|e| e.profile.ssh_key_only()).count();
            let secrets = plan.entries.iter().filter(|e| e.password.is_some()).count();
            if count == 0 {
                let msg = tf!("已跳过 {skipped} 条重复书签", "Skipped {skipped} duplicate bookmarks");
                let _ = this.update(cx, |s, cx| s.exchange_result(Ok(msg), cx));
                return;
            }
            let detail = tf!(
                "跳过 {skipped} 条重复记录。新增书签中 {key_only} 条仅使用密钥或证书，{secrets} 条包含 SSH 密码。不会覆盖原书签或发起连接。",
                "{skipped} duplicates skipped. New bookmarks: {key_only} key / certificate only, {secrets} with SSH passwords. Existing bookmarks stay unchanged. No connections will be made."
            );
            let title = tf!("导入 {count} 条书签？", "Import {count} bookmarks?");
            let Ok(answer) = window.update(cx, |_, w, cx| {
                w.prompt(gpui::PromptLevel::Info, &title, Some(&detail), &import_buttons(secrets), cx)
            }) else { return };
            let include = match answer.await {
                Ok(1) => secrets > 0,
                Ok(2) if secrets > 0 => false,
                _ => return,
            };
            let result = rt.spawn_blocking(move || apply(&db, &passwords::keychain(), plan, include))
                .await.unwrap_or_else(|_| Err(tr("书签导入失败").into()));
            let _ = this.update(cx, |s, cx| {
                if result.is_ok() {
                    s.show_imported_bookmarks(cx);
                }
                let msg = result.map(|_| tf!(
                    "已导入 {count} 条书签，跳过 {skipped} 条重复记录",
                    "Imported {count} bookmarks, skipped {skipped} duplicates"
                ));
                s.exchange_result(msg, cx);
            });
        }).detach();
    }

    pub(super) fn export_batch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut profiles = Vec::new();
        let needle = self.bookmark_filter.read(cx).value().trim().to_lowercase();
        for (kind, items) in [
            (BookmarkCategory::Sftp, &self.bookmarks.sftp),
            (BookmarkCategory::S3, &self.bookmarks.s3),
            (BookmarkCategory::Ftp, &self.bookmarks.ftp),
        ] {
            if self.bookmark_category == BookmarkCategory::All || self.bookmark_category == kind {
                profiles.extend(
                    items
                        .iter()
                        .filter(|p| bookmark_list::profile_matches(p, &needle))
                        .cloned(),
                );
            }
        }
        let count = profiles.len();
        if count == 0 {
            self.exchange_result(Err(tr("当前筛选下没有已保存的书签").into()), cx);
            return;
        }
        let secrets = profiles
            .iter()
            .filter(|p| {
                p.protocol == ProtocolKind::Sftp && !p.ssh_key_only() && p.ssh_login.is_some()
            })
            .count();
        let choice = w.prompt(
            gpui::PromptLevel::Info,
            &tf!(
                "导出当前筛选的 {count} 条书签",
                "Export {count} filtered bookmarks"
            ),
            Some(tr(
                "仅导出已保存的书签和分组，不含 SSH Config 别名、私钥、云密钥或令牌。",
            )),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new("JSON"),
                gpui::PromptButton::new("CSV"),
            ],
            cx,
        );
        let db = self.bridge.store.clone();
        let rt = self.bridge.rt.clone();
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let ext = match choice.await {
                Ok(1) => "json",
                Ok(2) => "csv",
                _ => return,
            };
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
            let name = format!("OreoTerm-bookmarks-{stamp}.{ext}");
            let picker = cx.update(|cx| cx.prompt_for_new_path(&BackendBridge::download_folder(), Some(&name)));
            let Ok(Ok(Some(mut path))) = picker.await else { return };
            if path.extension().is_none() { path.set_extension(ext); }
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                let msg = tf!("请使用 .{ext} 扩展名", "Use the .{ext} extension");
                let _ = this.update(cx, |s, cx| s.exchange_result(Err(msg), cx));
                return;
            }
            let include = if secrets > 0 {
                let detail = tf!(
                    "有 {secrets} 个已保存的 SSH 密码。含密码文件不加密，任何能读取该文件的人都能看到密码。请妥善保管并在迁移后删除。\n{}",
                    "{secrets} saved SSH passwords. An unencrypted export exposes them to anyone who can read the file. Keep it private and delete it after migration.\n{}",
                    path.display()
                );
                let Ok(answer) = window.update(cx, |_, w, cx| w.prompt(
                    gpui::PromptLevel::Warning, tr("导出时包含 SSH 密码？"), Some(&detail),
                    &[
                        gpui::PromptButton::cancel(tr("取消")),
                        gpui::PromptButton::new(tr("明文导出密码")),
                        gpui::PromptButton::new(tr("不含密码")),
                    ], cx
                )) else { return };
                match answer.await { Ok(1) => true, Ok(2) => false, _ => return }
            } else { false };
            let result = rt.spawn_blocking(move || export(&db, &passwords::keychain(), &profiles, include, &path))
                .await.unwrap_or_else(|_| Err(tr("无法生成书签文件").into()));
            let msg = result.map(|_| if include {
                tf!("已导出 {count} 条书签 · 含 {secrets} 个明文密码", "Exported {count} bookmarks with {secrets} plaintext passwords")
            } else {
                tf!("已导出 {count} 条书签 · 不含密码", "Exported {count} bookmarks without passwords")
            });
            let _ = this.update(cx, |s, cx| s.exchange_result(msg, cx));
        }).detach();
    }
}

// GPUI on macOS focuses the last non-cancel button. Keep that choice password-free.
fn import_buttons(secrets: usize) -> Vec<gpui::PromptButton> {
    let mut buttons = vec![gpui::PromptButton::cancel(tr("取消"))];
    if secrets > 0 {
        buttons.push(gpui::PromptButton::new(tr("导入并记住密码")));
        buttons.push(gpui::PromptButton::new(tr("仅导入书签")));
    } else {
        buttons.push(gpui::PromptButton::new(tr("导入")));
    }
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_store::MemoryCredentialStore;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn csv_and_json_roundtrip_passwords_groups_and_protocols() {
        let keys = MemoryCredentialStore::default();
        let source = AppStore::open_in_memory().unwrap();
        let group = source.save_group(None, "测试,组").unwrap();
        let secret = "=1+2, \"测试\" ";
        let mut p = SftpProfile::new("127.0.0.1");
        p.port = Some(2222);
        p.username = Some("tester".into());
        p.nickname = "演示,机器".into();
        p.proxy_jump = Some("demo@jump:2200,edge".into());
        p.notes = Some("first\nsecond".into());
        passwords::save(&source, &keys, &mut p, Some(group), secret, false).unwrap();
        let mut s3 = SftpProfile::new_s3("bucket.test");
        s3.s3.as_mut().unwrap().session_token = Some("NOT_FOR_EXPORT".into());
        let mut ftp = SftpProfile::new("ftp.test");
        ftp.username = Some("sample".into());
        ftp.protocol = ProtocolKind::FtpsImplicit;
        let list = [Arc::new(p), Arc::new(s3), Arc::new(ftp)];
        let dir = tempfile::tempdir().unwrap();
        for ext in ["csv", "json"] {
            for include in [true, false] {
                let target = AppStore::open_in_memory().unwrap();
                let path = dir.path().join(format!("bookmarks-{include}.{ext}"));
                export(&source, &keys, &list, include, &path).unwrap();
                #[cfg(unix)]
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
                let text = fs::read_to_string(&path).unwrap();
                assert!(!text.contains("NOT_FOR_EXPORT"));
                assert_eq!(text.contains("1+2"), include);
                if include && ext == "csv" {
                    assert!(text.contains("'=1+2"))
                }
                assert!(export(&source, &keys, &list, !include, &path).is_err());
                assert_eq!(fs::read_to_string(&path).unwrap(), text);
                let plan = prepare(&target, &path).unwrap();
                assert_eq!(plan.entries.len(), 3);
                assert_eq!(
                    plan.entries[0].password.as_deref(),
                    include.then_some(secret)
                );
                assert_eq!(plan.entries[0].profile.proxy_jump, list[0].proxy_jump);
                assert_eq!(plan.entries[0].profile.notes, list[0].notes);
                assert!(!plan.entries[1].profile.s3_options().inherit_aws_defaults);
                assert_eq!(plan.entries[2].profile.protocol, ProtocolKind::FtpsImplicit);
                apply(&target, &keys, plan, true).unwrap();
                let saved = target
                    .list_bookmarks()
                    .unwrap()
                    .into_iter()
                    .find(|p| p.protocol == ProtocolKind::Sftp)
                    .unwrap();
                assert_ne!(saved.id, list[0].id);
                assert_eq!(
                    passwords::read(&saved, &keys).unwrap().as_deref(),
                    include.then_some(secret)
                );
                let groups = target.bookmark_groups().unwrap();
                assert_eq!(groups.names[0].1, "测试,组");
                assert_eq!(groups.members[&saved.id], groups.names[0].0);
                assert_eq!(prepare(&target, &path).unwrap().skipped, 3);
            }
        }
    }

    #[test]
    fn missing_password_does_not_silently_create_a_partial_backup() {
        let db = AppStore::open_in_memory().unwrap();
        let mut p = SftpProfile::new("localhost");
        p.use_ssh_config = false;
        let keys = MemoryCredentialStore::default();
        let id = passwords::stage(&mut p, &keys, "sample-only").unwrap();
        keys.delete_password(&id).unwrap();
        let list = [Arc::new(p)];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backup.json");
        assert!(export(&db, &keys, &list, true, &path).is_err());
        assert!(!path.exists());
        export(&db, &keys, &list, false, &path).unwrap();
    }

    #[test]
    fn example_files_match() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples");
        let db = AppStore::open_in_memory().unwrap();
        for ext in ["csv", "json"] {
            let plan = prepare(&db, &samples.join(format!("bookmarks.{ext}"))).unwrap();
            assert_eq!(plan.entries.len(), 2);
            assert!(plan.entries.iter().all(|e| e.password.is_none()));
            assert!(!plan.entries[0].profile.ssh_key_only());
            let alias = &plan.entries[1].profile;
            assert!(alias.ssh_key_only() && alias.use_ssh_config);
            assert!(alias.port.is_none() && alias.username.is_none());
            assert_eq!(
                plan.entries[1].profile.proxy_jump.as_deref(),
                Some("demo@jump.example.com:2222")
            );
        }
    }

    #[test]
    fn key_only_and_auto_bookmarks_can_share_a_target_and_roundtrip() {
        let db = AppStore::open_in_memory().unwrap();
        let keys = MemoryCredentialStore::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input.csv");
        fs::write(
            &path,
            "主机,认证方式,密码\nlab,key,\nlab,证书,\nlab,auto,synthetic",
        )
        .unwrap();
        let plan = prepare(&db, &path).unwrap();
        assert_eq!(plan.skipped, 1);
        assert_eq!(plan.entries.len(), 2);
        apply(&db, &keys, plan, true).unwrap();
        let list: Vec<_> = db
            .list_bookmarks()
            .unwrap()
            .into_iter()
            .map(Arc::new)
            .collect();
        for ext in ["csv", "json"] {
            let path = dir.path().join(format!("roundtrip.{ext}"));
            export(&db, &keys, &list, true, &path).unwrap();
            let target = AppStore::open_in_memory().unwrap();
            let plan = prepare(&target, &path).unwrap();
            assert_eq!(plan.entries.len(), 2);
            let key = plan
                .entries
                .iter()
                .find(|e| e.profile.ssh_key_only())
                .unwrap();
            assert_eq!(key.profile.host, "lab");
            assert!(key.password.is_none() && key.profile.ssh_login.is_none());
            let auto = plan
                .entries
                .iter()
                .find(|e| !e.profile.ssh_key_only())
                .unwrap();
            assert_eq!(auto.password.as_deref(), Some("synthetic"));
            apply(&target, &keys, plan, true).unwrap();
            assert_eq!(prepare(&target, &path).unwrap().skipped, 2);
        }
    }

    #[test]
    fn key_mode_accepts_missing_password_and_rejects_conflicts() {
        let entries = Format::Json.parse(br#"[{"host":"a","auth":"certificate","password":null},{"host":"b","auth":"key"},{"host":"c"}]"#).unwrap();
        assert!(entries[0].profile.ssh_key_only());
        assert!(entries[1].profile.ssh_key_only());
        assert!(!entries[2].profile.ssh_key_only());
        let input = b"host,auth\nlab,PublicKey";
        assert!(Format::Csv.parse(input).unwrap()[0].profile.ssh_key_only());
        for invalid in [
            r#"[{"host":"lab","auth":"key","password":"synthetic"}]"#,
            r#"[{"host":"lab","auth":"keys"}]"#,
            r#"[{"host":"lab","auth":"key","protocol":"s3"}]"#,
            r#"[{"host":"lab","auth":"key","identity_file":"synthetic"}]"#,
        ] {
            let err = Format::Json.parse(invalid.as_bytes()).err().unwrap();
            assert!(!err.contains("synthetic"));
        }
        assert!(
            Format::Csv
                .parse(b"host,auth,password\nlab,key,synthetic")
                .is_err()
        );
    }

    #[test]
    fn accepts_common_templates_and_can_discard_passwords() {
        let db = AppStore::open_in_memory().unwrap();
        let keys = MemoryCredentialStore::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("list.CSV");
        fs::write(&path,"\u{feff}名称,协议,IP,端口,用户名,密码,分组\r\n主机,SSH,localhost,2222,demo, 00012 ,测试\r\n主机,SSH,localhost,2222,demo,other,测试\r\n").unwrap();
        let plan = prepare(&db, &path).unwrap();
        assert_eq!(plan.skipped, 1);
        assert_eq!(plan.entries[0].password.as_deref(), Some(" 00012 "));
        apply(&db, &keys, plan, false).unwrap();
        assert!(db.list_bookmarks().unwrap()[0].ssh_login.is_none());
        let entries=Format::Json.parse(br#"{"bookmarks":[{"name":"Test","ip":"127.0.0.1","user":"demo","port":"2233"},{"host":"::1"}]}"#).unwrap();
        assert_eq!(entries[0].profile.port, Some(2233));
        assert_eq!(entries[1].profile.port, None);
    }

    #[test]
    fn invalid_records_are_redacted_and_never_partially_imported() {
        for input in [
            r#"[{"host":"ok"},{"host":"bad","port":0,"password":"dummy-password"}]"#,
            r#"[{"host":"ok","proxy_command":"dummy-password"}]"#,
            r#"[{"host":"host","protocol":"ftp","username":"demo","password":"dummy-password"}]"#,
            r#"[{"host":"-o","password":"dummy-password"}]"#,
            r#"[{"host":"ok","proxy_jump":"test;echo","password":"dummy-password"}]"#,
        ] {
            let err = Format::Json.parse(input.as_bytes()).err().unwrap();
            assert!(!err.contains("dummy-password"));
        }
        assert!(Format::Csv.parse(b"host,port\na,65536").is_err());
        assert!(Format::Csv.parse(b"host,password\na,b,c").is_err());
        assert!(Format::Csv.parse(b"host\n").is_err());
    }

    #[test]
    fn rollback_on_second_write_cleans_keys_and_new_groups() {
        let db = AppStore::open_in_memory().unwrap();
        let keys = MemoryCredentialStore::default();
        let mut entries = Format::Csv
            .parse(b"host,group,password\na,lab,test\nb,dev,secret")
            .unwrap();
        entries[1].profile.id = entries[0].profile.id;
        struct Audit(MemoryCredentialStore, std::sync::Mutex<Vec<String>>);
        impl CredentialStore for Audit {
            fn get_password(&self, k: &str) -> core_model::CoreResult<Option<String>> {
                self.0.get_password(k)
            }
            fn set_password(&self, k: &str, s: &str) -> core_model::CoreResult<()> {
                self.1.lock().unwrap().push(k.into());
                self.0.set_password(k, s)
            }
            fn delete_password(&self, k: &str) -> core_model::CoreResult<()> {
                self.0.delete_password(k)
            }
        }
        let keys = Audit(keys, Default::default());
        assert!(
            apply(
                &db,
                &keys,
                Plan {
                    entries,
                    skipped: 0
                },
                true
            )
            .is_err()
        );
        let staged = keys.1.lock().unwrap();
        assert_eq!(staged.len(), 2);
        assert!(
            staged
                .iter()
                .all(|k| keys.get_password(k).unwrap().is_none())
        );
        assert!(db.list_bookmarks().unwrap().is_empty());
        assert!(db.bookmark_groups().unwrap().names.is_empty());
    }
}
