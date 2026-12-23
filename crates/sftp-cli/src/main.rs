use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use clap::{Args, Parser, Subcommand, ValueEnum};
use core_model::{
    ArchiveFormat, ChecksumAlgo, ConflictPolicy, CoreError, CoreResult, FileKind, ProtocolKind,
    RemotePath, S3AddressingStyle, S3ListApiVersion, S3Options, S3SignatureVersion, SftpProfile,
    TransferOptions,
};
use core_proto::{
    ChmodOptions, ConflictContext, ConflictResolution, FindQuery, HostKeyDecision, HostKeyPrompt,
    HostKeyStatus, InteractionHandler, KeyboardInteractivePrompt, ProtocolSession, RateLimiter,
    TransferMetrics,
};
use core_store::{
    AppStore, CredentialStore, default_db_path, export_duck_plist, import_duck_plist,
    s3_account_key, sftp_account_key,
};
use core_transfer::{
    EditorSyncEvent, ExternalEditorSession, SyncCompareMode, SyncDirection, SyncOptions,
    TokenBucketLimiter, TransferManager, execute_sync, plan_sync,
};
use core_vfs::{VfsEvent, detect_local_editors, mount_remote_folder, open_path_in_editor};
use proto_s3::{S3Credentials, parse_s3_uri};
use proto_sftp::AuthCredentials;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;
use url::Url;

#[derive(Parser, Debug)]
#[command(
    name = "mysftp",
    version,
    about = "High-performance Rust SFTP & S3 client with Cyberduck feature parity"
)]
struct Cli {
    /// Target URI (sftp://..., s3://..., s3+http://..., s3+https://...) or SSH host alias
    #[arg(long, short = 't', global = true)]
    target: Option<String>,

    /// Saved bookmark nickname or host
    #[arg(long, short = 'b', global = true)]
    bookmark: Option<String>,

    #[arg(long, short = 'u', global = true)]
    user: Option<String>,

    #[arg(long, short = 'P', global = true)]
    port: Option<u16>,

    #[arg(long, short = 'i', global = true)]
    identity: Option<PathBuf>,

    #[arg(long, global = true)]
    password: Option<String>,

    #[arg(long, global = true)]
    passphrase: Option<String>,

    #[arg(long, global = true)]
    known_hosts: Option<PathBuf>,

    #[arg(long, global = true)]
    ssh_config: Option<PathBuf>,

    /// S3 endpoint hostname or URL (e.g. s3.amazonaws.com or http://127.0.0.1:9000)
    #[arg(long, global = true)]
    s3_endpoint: Option<String>,

    /// S3 region (e.g. us-east-1, ap-northeast-1)
    #[arg(long, global = true)]
    s3_region: Option<String>,

    /// Pin S3 session to a single bucket (otherwise '/' lists all buckets)
    #[arg(long, global = true)]
    s3_bucket: Option<String>,

    /// S3 Access Key ID
    #[arg(long, global = true)]
    s3_access_key: Option<String>,

    /// S3 Secret Access Key
    #[arg(long, global = true)]
    s3_secret_key: Option<String>,

    /// S3 temporary Session Token (STS)
    #[arg(long, global = true)]
    s3_session_token: Option<String>,

    /// AWS shared config/credentials profile name (~/.aws/credentials)
    #[arg(long, global = true)]
    s3_profile: Option<String>,

    /// S3 signature version (auto negotiates SigV4 -> SigV2)
    #[arg(long, value_enum, global = true)]
    s3_sig: Option<S3SigArg>,

    /// S3 addressing style (auto, path, virtual-hosted)
    #[arg(long, value_enum, global = true)]
    s3_style: Option<S3StyleArg>,

    /// S3 list objects API version (auto negotiates V2 -> V1)
    #[arg(long, value_enum, global = true)]
    s3_list_api: Option<S3ListApiArg>,

    /// Use plain HTTP instead of HTTPS for S3
    #[arg(long, global = true)]
    s3_http: bool,

    /// Allow self-signed / invalid TLS certificates for S3
    #[arg(long, global = true)]
    s3_insecure: bool,

    /// Automatically trust and save unknown host keys (TOFU)
    #[arg(long, global = true)]
    tofu: bool,

    /// Pipelined SFTP concurrency depth
    #[arg(long, default_value_t = 32, global = true)]
    pipeline: usize,

    /// SFTP read/write chunk size in bytes
    #[arg(long, default_value_t = 65536, global = true)]
    chunk_size: usize,

    /// Bandwidth cap in bytes/sec (applies to upload and download)
    #[arg(long, global = true)]
    limit: Option<u64>,

    /// Path to SQLite store database
    #[arg(long, global = true)]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// List remote directory entries
    Ls {
        #[arg(short = 'l', long)]
        long: bool,
        #[arg(short = 'a', long)]
        all: bool,
        #[arg(default_value = ".")]
        remote: String,
    },
    /// Stat a remote path (following symlinks)
    Stat { remote: String },
    /// Stat a remote path without following symlinks
    Lstat { remote: String },
    /// Download a remote file or directory
    Get {
        #[arg(short = 'r', long)]
        recursive: bool,
        #[arg(long)]
        resume: bool,
        #[arg(long, value_enum)]
        verify: Option<ChecksumArg>,
        remote: String,
        local: PathBuf,
    },
    /// Upload a local file or directory
    Put {
        #[arg(short = 'r', long)]
        recursive: bool,
        /// Resume SFTP by offset. S3 skips identical objects and re-uploads changed ones in full.
        #[arg(long)]
        resume: bool,
        #[arg(long, value_enum)]
        verify: Option<ChecksumArg>,
        local: PathBuf,
        remote: String,
    },
    /// Synchronize local and remote directories
    Sync {
        #[arg(value_enum)]
        direction: SyncDirArg,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        delete: bool,
        #[arg(long, value_enum, default_value_t = CompareArg::SizeMtime)]
        compare: CompareArg,
        local: PathBuf,
        remote: String,
    },
    /// Create a remote directory
    Mkdir {
        #[arg(short = 'p', long)]
        parents: bool,
        #[arg(long)]
        mode: Option<String>,
        remote: String,
    },
    /// Create an empty remote file or update if missing
    Touch { remote: String },
    /// Remove a remote file or directory
    Rm {
        #[arg(short = 'r', long)]
        recursive: bool,
        remote: String,
    },
    /// Rename or move a remote file/directory
    Mv { from: String, to: String },
    /// Copy files directly on the remote server
    Cp {
        #[arg(short = 'r', long)]
        recursive: bool,
        src: String,
        dst: String,
    },
    /// Create a remote symbolic link or hardlink
    Ln {
        #[arg(short = 's', long)]
        symbolic: bool,
        target: String,
        link_path: String,
    },
    /// Read the target of a remote symbolic link
    Readlink { remote: String },
    /// Change remote POSIX permissions (octal e.g. 755)
    Chmod {
        #[arg(short = 'R', long)]
        recursive: bool,
        #[arg(long)]
        dirs_only: bool,
        #[arg(long)]
        files_only: bool,
        mode: String,
        remote: String,
    },
    /// Change remote file owner/group
    Chown {
        #[arg(long)]
        uid: Option<u32>,
        #[arg(long)]
        gid: Option<u32>,
        remote: String,
    },
    /// Set remote atime/mtime (Unix seconds)
    Utime {
        #[arg(long)]
        atime: Option<i64>,
        #[arg(long)]
        mtime: Option<i64>,
        remote: String,
    },
    /// Show remote filesystem quota / disk space
    Df {
        #[arg(default_value = ".")]
        remote: String,
    },
    /// Compute remote file checksum
    Checksum {
        #[arg(long, value_enum, default_value_t = ChecksumArg::Sha256)]
        algo: ChecksumArg,
        remote: String,
    },
    /// Search remote directory tree
    Find {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        min_size: Option<u64>,
        #[arg(long)]
        max_size: Option<u64>,
        #[arg(long, value_enum)]
        kind: Option<KindArg>,
        #[arg(long)]
        max_depth: Option<usize>,
        #[arg(default_value = ".")]
        remote: String,
    },
    /// Compress remote paths into an archive on the server
    Compress {
        #[arg(long, value_enum, default_value_t = ArchiveArg::TarGz)]
        format: ArchiveArg,
        archive: String,
        #[arg(required = true)]
        sources: Vec<String>,
    },
    /// Expand a remote archive on the server
    Uncompress { archive: String, dest_dir: String },
    /// Execute a command on the remote host
    Exec {
        #[arg(required = true, trailing_var_arg = true)]
        cmd: Vec<String>,
    },
    /// Edit a remote file locally and auto-upload on save
    Edit { remote: String },
    /// Mount a remote folder lazily (files download on demand) and open in a local editor
    EditFolder {
        /// Editor name or id (e.g. zed, vscode, cursor, finder)
        #[arg(long)]
        editor: Option<String>,
        /// Optional parent directory for the mount point
        #[arg(long)]
        mount_dir: Option<PathBuf>,
        remote: String,
    },
    /// Manage saved bookmarks and Cyberduck .duck files
    Bookmark(BookmarkArgs),
    /// Benchmark pipelined SFTP upload and download throughput
    Bench {
        #[arg(long, default_value_t = 16)]
        size_mb: usize,
        #[arg(default_value = ".")]
        remote_dir: String,
    },
}

#[derive(Args, Debug)]
struct BookmarkArgs {
    #[command(subcommand)]
    action: BookmarkCmd,
}

#[derive(Subcommand, Debug)]
enum BookmarkCmd {
    List,
    Add {
        nickname: String,
        host: String,
        #[arg(long, value_enum, default_value_t = ProtocolArg::Sftp)]
        protocol: ProtocolArg,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        user: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        identity: Option<PathBuf>,
        #[arg(long)]
        region: Option<String>,
        #[arg(long)]
        bucket: Option<String>,
        #[arg(long, value_enum)]
        s3_sig: Option<S3SigArg>,
        #[arg(long, value_enum)]
        s3_style: Option<S3StyleArg>,
        #[arg(long, value_enum)]
        s3_list_api: Option<S3ListApiArg>,
        #[arg(long)]
        s3_http: bool,
        #[arg(long)]
        s3_insecure: bool,
        #[arg(long)]
        secret_key: Option<String>,
    },
    Remove {
        name: String,
    },
    ImportDuck {
        file: PathBuf,
    },
    ExportDuck {
        name: String,
        file: PathBuf,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum ProtocolArg {
    Sftp,
    S3,
}

impl From<ProtocolArg> for ProtocolKind {
    fn from(v: ProtocolArg) -> Self {
        match v {
            ProtocolArg::Sftp => Self::Sftp,
            ProtocolArg::S3 => Self::S3,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum S3SigArg {
    Auto,
    V4,
    V2,
    Anonymous,
}

impl From<S3SigArg> for S3SignatureVersion {
    fn from(v: S3SigArg) -> Self {
        match v {
            S3SigArg::Auto => Self::Auto,
            S3SigArg::V4 => Self::V4,
            S3SigArg::V2 => Self::V2,
            S3SigArg::Anonymous => Self::Anonymous,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum S3StyleArg {
    Auto,
    Path,
    VirtualHosted,
}

impl From<S3StyleArg> for S3AddressingStyle {
    fn from(v: S3StyleArg) -> Self {
        match v {
            S3StyleArg::Auto => Self::Auto,
            S3StyleArg::Path => Self::Path,
            S3StyleArg::VirtualHosted => Self::VirtualHosted,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum S3ListApiArg {
    Auto,
    V2,
    V1,
}

impl From<S3ListApiArg> for S3ListApiVersion {
    fn from(v: S3ListApiArg) -> Self {
        match v {
            S3ListApiArg::Auto => Self::Auto,
            S3ListApiArg::V2 => Self::V2,
            S3ListApiArg::V1 => Self::V1,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum ChecksumArg {
    Sha256,
    Sha1,
    Md5,
}

impl From<ChecksumArg> for ChecksumAlgo {
    fn from(v: ChecksumArg) -> Self {
        match v {
            ChecksumArg::Sha256 => Self::Sha256,
            ChecksumArg::Sha1 => Self::Sha1,
            ChecksumArg::Md5 => Self::Md5,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum SyncDirArg {
    Upload,
    Download,
    Mirror,
}

impl From<SyncDirArg> for SyncDirection {
    fn from(v: SyncDirArg) -> Self {
        match v {
            SyncDirArg::Upload => Self::Upload,
            SyncDirArg::Download => Self::Download,
            SyncDirArg::Mirror => Self::Mirror,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CompareArg {
    SizeMtime,
    Size,
    Checksum,
}

impl From<CompareArg> for SyncCompareMode {
    fn from(v: CompareArg) -> Self {
        match v {
            CompareArg::SizeMtime => Self::SizeAndMtime,
            CompareArg::Size => Self::SizeOnly,
            CompareArg::Checksum => Self::Checksum,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum KindArg {
    File,
    Dir,
    Symlink,
}

impl From<KindArg> for FileKind {
    fn from(v: KindArg) -> Self {
        match v {
            KindArg::File => Self::File,
            KindArg::Dir => Self::Directory,
            KindArg::Symlink => Self::Symlink,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum ArchiveArg {
    TarGz,
    TarBz2,
    TarXz,
    Tar,
    Zip,
}

impl From<ArchiveArg> for ArchiveFormat {
    fn from(v: ArchiveArg) -> Self {
        match v {
            ArchiveArg::TarGz => Self::TarGz,
            ArchiveArg::TarBz2 => Self::TarBz2,
            ArchiveArg::TarXz => Self::TarXz,
            ArchiveArg::Tar => Self::Tar,
            ArchiveArg::Zip => Self::Zip,
        }
    }
}

struct CliInteractionHandler {
    tofu: bool,
    password: Option<String>,
    passphrase: Option<String>,
}

#[async_trait]
impl InteractionHandler for CliInteractionHandler {
    async fn verify_host_key(&self, prompt: HostKeyPrompt) -> CoreResult<HostKeyDecision> {
        match prompt.status {
            HostKeyStatus::Unknown if self.tofu => Ok(HostKeyDecision::AcceptAndSave),
            HostKeyStatus::Unknown => {
                eprint!(
                    "Unknown host key for {}:{} ({} {}). Trust and save? [y/N]: ",
                    prompt.host, prompt.port, prompt.algorithm, prompt.fingerprint_sha256
                );
                std::io::stderr().flush().ok();
                let line = read_line_stdin().unwrap_or_default();
                if matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    Ok(HostKeyDecision::AcceptAndSave)
                } else {
                    Ok(HostKeyDecision::Reject)
                }
            }
            HostKeyStatus::Changed { line } => {
                eprintln!(
                    "WARNING: Host key changed for {}:{} (known_hosts line {line})! Rejecting.",
                    prompt.host, prompt.port
                );
                Ok(HostKeyDecision::Reject)
            }
        }
    }

    async fn prompt_password(&self, username: &str, host: &str) -> CoreResult<String> {
        if let Some(pw) = &self.password {
            return Ok(pw.clone());
        }
        eprint!("{username}@{host}'s password: ");
        std::io::stderr().flush().ok();
        read_line_stdin().ok_or_else(|| CoreError::AuthFailed("no password input".into()))
    }

    async fn prompt_passphrase(&self, key_path: &str) -> CoreResult<String> {
        if let Some(pp) = &self.passphrase {
            return Ok(pp.clone());
        }
        eprint!("Passphrase for key {key_path}: ");
        std::io::stderr().flush().ok();
        read_line_stdin().ok_or_else(|| CoreError::AuthFailed("no passphrase input".into()))
    }

    async fn prompt_keyboard_interactive(
        &self,
        name: &str,
        instructions: &str,
        prompts: Vec<KeyboardInteractivePrompt>,
    ) -> CoreResult<Vec<String>> {
        if !name.is_empty() {
            eprintln!("{name}");
        }
        if !instructions.is_empty() {
            eprintln!("{instructions}");
        }
        let mut out = Vec::with_capacity(prompts.len());
        for p in prompts {
            eprint!("{}", p.prompt);
            std::io::stderr().flush().ok();
            let ans = read_line_stdin()
                .ok_or_else(|| CoreError::AuthFailed("no keyboard-interactive input".into()))?;
            out.push(ans);
        }
        Ok(out)
    }

    async fn resolve_conflict(&self, ctx: ConflictContext) -> CoreResult<ConflictResolution> {
        eprint!(
            "Conflict: {} -> {} exists. [o]verwrite / [r]esume / [s]kip / re[n]ame: ",
            ctx.local_path.display(),
            ctx.remote_path
        );
        std::io::stderr().flush().ok();
        let line = read_line_stdin().unwrap_or_default();
        Ok(match line.trim().to_ascii_lowercase().as_str() {
            "r" | "resume" => ConflictResolution::Resume,
            "s" | "skip" => ConflictResolution::Skip,
            "n" | "rename" => ConflictResolution::Rename,
            "c" | "cancel" => ConflictResolution::Cancel,
            _ => ConflictResolution::Overwrite,
        })
    }
}

fn read_line_stdin() -> Option<String> {
    let mut s = String::new();
    std::io::stdin().lock().read_line(&mut s).ok()?;
    Some(s.trim_end_matches(&['\r', '\n'][..]).to_string())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let db_path = cli.db.clone().unwrap_or_else(default_db_path);
    let store = Arc::new(AppStore::open(&db_path).context("open SQLite store")?);

    if let Commands::Bookmark(b_args) = &cli.command {
        return handle_bookmark_cmd(&store, &b_args.action);
    }

    let (profile, default_remote, mut s3_creds) = resolve_profile(&cli, &store)?;
    if profile.protocol.is_ftp() {
        anyhow::bail!("Open FTP and FTPS bookmarks in OreoTerm File Transfer");
    }
    let cred_store = default_credential_store();

    let interaction: Arc<dyn InteractionHandler> = Arc::new(CliInteractionHandler {
        tofu: cli.tofu,
        password: cli.password.clone(),
        passphrase: cli.passphrase.clone(),
    });

    let session: Arc<dyn ProtocolSession> = if profile.is_s3() {
        if s3_creds.secret_access_key.is_none() {
            let key = s3_account_key(
                &profile.host,
                profile.effective_port(),
                profile.username.as_deref().unwrap_or(""),
            );
            s3_creds.secret_access_key = cred_store.get_password(&key).ok().flatten();
        }
        Arc::new(proto_s3::connect_s3(&profile, &s3_creds).await?)
    } else {
        let key = sftp_account_key(
            &profile.host,
            profile.port.unwrap_or(22),
            profile.username.as_deref().unwrap_or(""),
        );
        let saved_pw = if profile.ssh_key_only() {
            None
        } else {
            cred_store.get_password(&key).ok().flatten()
        };
        let creds = AuthCredentials {
            password: cli.password.clone().or(saved_pw),
            passphrase: cli.passphrase.clone(),
        };
        let sftp_sess =
            proto_sftp::connect_sftp(&profile, &creds, Arc::clone(&interaction)).await?;
        Arc::new(sftp_sess)
    };
    let is_s3 = profile.is_s3();
    let limiter: Option<Arc<dyn RateLimiter>> = cli
        .limit
        .map(|bps| Arc::new(TokenBucketLimiter::new(Some(bps))) as Arc<dyn RateLimiter>);
    let manager = Arc::new(TransferManager::new(
        4,
        Some(Arc::clone(&store)),
        Arc::clone(&interaction),
    ));
    let cancel = CancellationToken::new();

    match cli.command {
        Commands::Ls { long, all, remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let mut rx = session.list_stream(&rpath, 256).await?;
            while let Some(batch) = rx.recv().await {
                for entry in batch? {
                    if !all && entry.name.starts_with('.') {
                        continue;
                    }
                    if long {
                        let kind_ch = match entry.kind {
                            FileKind::Directory => 'd',
                            FileKind::Symlink => 'l',
                            _ => '-',
                        };
                        let perms = entry
                            .metadata
                            .permissions
                            .map(|p| p.symbolic_string())
                            .unwrap_or_else(|| "---------".into());
                        let size = entry.metadata.size.unwrap_or(0);
                        let mtime = entry
                            .metadata
                            .mtime
                            .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
                            .unwrap_or_else(|| "-".into());
                        let link = entry
                            .metadata
                            .symlink_target
                            .as_deref()
                            .map(|t| format!(" -> {t}"))
                            .unwrap_or_default();
                        println!("{kind_ch}{perms} {:>10} {mtime} {}{link}", size, entry.name);
                    } else {
                        println!("{}", entry.name);
                    }
                }
            }
        }
        Commands::Stat { remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            println!("{:#?}", session.stat(&rpath).await?);
        }
        Commands::Lstat { remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            println!("{:#?}", session.lstat(&rpath).await?);
        }
        Commands::Get {
            recursive,
            resume,
            verify,
            remote,
            local,
        } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let opts = TransferOptions {
                conflict_policy: if resume {
                    ConflictPolicy::Resume
                } else {
                    ConflictPolicy::Overwrite
                },
                verify_checksum: verify.map(Into::into),
                recursive,
                ..Default::default()
            };
            if recursive {
                let recs = manager
                    .download_dir(session.as_ref(), &rpath, &local, &opts, limiter, cancel)
                    .await?;
                println!("Downloaded {} file(s).", recs.len());
            } else {
                let rec = manager
                    .download_file(session.as_ref(), &rpath, &local, &opts, limiter, cancel)
                    .await?;
                println!(
                    "Downloaded {} bytes to {}",
                    rec.transferred_bytes,
                    rec.local_path.display()
                );
            }
        }
        Commands::Put {
            recursive,
            resume,
            verify,
            local,
            remote,
        } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let opts = TransferOptions {
                conflict_policy: if resume {
                    ConflictPolicy::Resume
                } else {
                    ConflictPolicy::Overwrite
                },
                verify_checksum: verify.map(Into::into),
                recursive,
                ..Default::default()
            };
            if recursive {
                let recs = manager
                    .upload_dir(session.as_ref(), &local, &rpath, &opts, limiter, cancel)
                    .await?;
                println!("Uploaded {} file(s).", recs.len());
            } else {
                let rec = manager
                    .upload_file(session.as_ref(), &local, &rpath, &opts, limiter, cancel)
                    .await?;
                println!(
                    "Uploaded {} bytes to {}",
                    rec.transferred_bytes, rec.remote_path
                );
            }
        }
        Commands::Sync {
            direction,
            dry_run,
            delete,
            compare,
            local,
            remote,
        } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let opts = SyncOptions {
                direction: direction.into(),
                compare: compare.into(),
                delete_extra: delete,
                dry_run,
            };
            let plan = plan_sync(session.as_ref(), &local, &rpath, &opts).await?;
            let report =
                execute_sync(session.as_ref(), &manager, &plan, &opts, limiter, cancel).await?;
            println!("{report:?}");
            if !dry_run && !report.conflicts.is_empty() {
                bail!(
                    "sync skipped {} conflicting or changed paths, review and retry",
                    report.conflicts.len()
                );
            }
        }
        Commands::Mkdir {
            parents,
            mode,
            remote,
        } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let mode_num = mode
                .as_deref()
                .map(|m| u32::from_str_radix(m, 8))
                .transpose()
                .context("invalid octal mode")?;
            if parents {
                session.mkdir_all(&rpath, mode_num).await?;
            } else {
                session.mkdir(&rpath, mode_num).await?;
            }
        }
        Commands::Touch { remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            session.touch(&rpath).await?;
        }
        Commands::Rm { recursive, remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            if recursive {
                let n = session.remove_recursive(&rpath).await?;
                println!("Removed {n} entry(ies).");
            } else {
                let entry = session.lstat(&rpath).await?;
                if entry.kind == FileKind::Directory {
                    session.remove_dir(&rpath).await?;
                } else {
                    session.remove_file(&rpath).await?;
                }
            }
        }
        Commands::Mv { from, to } => {
            session
                .rename(&RemotePath::new(from), &RemotePath::new(to))
                .await?;
        }
        Commands::Cp {
            recursive,
            src,
            dst,
        } => {
            session
                .server_copy(&RemotePath::new(src), &RemotePath::new(dst), recursive)
                .await?;
        }
        Commands::Ln {
            symbolic,
            target,
            link_path,
        } => {
            let lp = RemotePath::new(link_path);
            if symbolic {
                session.symlink(&lp, &target).await?;
            } else {
                session.hardlink(&RemotePath::new(target), &lp).await?;
            }
        }
        Commands::Readlink { remote } => {
            println!("{}", session.readlink(&RemotePath::new(remote)).await?);
        }
        Commands::Chmod {
            recursive,
            dirs_only,
            files_only,
            mode,
            remote,
        } => {
            let m = u32::from_str_radix(&mode, 8).context("invalid octal mode")?;
            session
                .chmod(
                    &RemotePath::new(remote),
                    ChmodOptions {
                        mode: m,
                        recursive,
                        dirs_only,
                        files_only,
                    },
                )
                .await?;
        }
        Commands::Chown { uid, gid, remote } => {
            session.chown(&RemotePath::new(remote), uid, gid).await?;
        }
        Commands::Utime {
            atime,
            mtime,
            remote,
        } => {
            session
                .set_timestamps(&RemotePath::new(remote), atime, mtime)
                .await?;
        }
        Commands::Df { remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            match session.quota(&rpath).await? {
                Some(q) => println!("{q:#?}"),
                None => println!("Quota unavailable on server"),
            }
        }
        Commands::Checksum { algo, remote } => {
            let sum = session
                .checksum(&RemotePath::new(remote), algo.into())
                .await?;
            println!("{sum}");
        }
        Commands::Find {
            name,
            min_size,
            max_size,
            kind,
            max_depth,
            remote,
        } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let entries = session
                .find(
                    &rpath,
                    &FindQuery {
                        name_glob: name,
                        min_size,
                        max_size,
                        kind: kind.map(Into::into),
                        max_depth,
                    },
                )
                .await?;
            for e in entries {
                println!("{}", e.path);
            }
        }
        Commands::Compress {
            format,
            archive,
            sources,
        } => {
            let srcs: Vec<RemotePath> = sources.into_iter().map(RemotePath::new).collect();
            session
                .compress(&srcs, &RemotePath::new(archive), format.into())
                .await?;
        }
        Commands::Uncompress { archive, dest_dir } => {
            session
                .uncompress(&RemotePath::new(archive), &RemotePath::new(dest_dir))
                .await?;
        }
        Commands::Exec { cmd } => {
            let joined = cmd.join(" ");
            let out = session.exec_command(&joined).await?;
            std::io::stdout().write_all(&out.stdout)?;
            std::io::stderr().write_all(&out.stderr)?;
            if let Some(code) = out.exit_code {
                if code != 0 {
                    std::process::exit(code as i32);
                }
            }
        }
        Commands::Edit { remote } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let tmp = tempfile_dir()?;
            let mut editor =
                ExternalEditorSession::start(session.as_ref(), &manager, &rpath, &tmp).await?;
            println!(
                "Editing {} locally at {} (watching for saves; Ctrl-C to stop)...",
                rpath,
                editor.local_path.display()
            );
            let editor_bin = std::env::var("EDITOR").unwrap_or_else(|_| "vi".to_string());
            let mut child = tokio::process::Command::new(&editor_bin)
                .arg(&editor.local_path)
                .spawn()
                .with_context(|| format!("launch editor `{editor_bin}`"))?;

            let watch_cancel = cancel.clone();
            loop {
                tokio::select! {
                    status = child.wait() => {
                        let _ = status;
                        // Flush one short grace window for trailing FS event
                        let grace = tokio::time::timeout(
                            std::time::Duration::from_millis(400),
                            editor.process_next_save(session.as_ref(), &manager, &watch_cancel),
                        ).await;
                        if let Ok(Ok(Some(EditorSyncEvent::Uploaded { bytes, .. }))) = grace {
                            println!("Uploaded final save ({bytes} bytes).");
                        }
                        break;
                    }
                    ev = editor.process_next_save(session.as_ref(), &manager, &watch_cancel) => {
                        match ev? {
                            Some(EditorSyncEvent::Uploaded { bytes, .. }) => {
                                println!("Auto-uploaded {bytes} bytes to {rpath}");
                            }
                            Some(EditorSyncEvent::RemoteConflict { .. }) => {
                                eprintln!("WARNING: Remote file changed externally; skipped auto-upload.");
                            }
                            Some(EditorSyncEvent::Error(e)) => eprintln!("Sync error: {e}"),
                            None => break,
                        }
                    }
                }
            }
        }
        Commands::EditFolder {
            editor,
            mount_dir,
            remote,
        } => {
            let rpath = resolve_path(&remote, default_remote.as_deref(), is_s3);
            let sess_arc: Arc<dyn ProtocolSession> = Arc::clone(&session);
            let label = rpath.file_name().unwrap_or("remote").to_string();
            let mount = mount_remote_folder(sess_arc, rpath.clone(), label, mount_dir).await?;
            println!(
                "Mounted {} at {} (on-demand lazy mode: 0 files downloaded until opened).",
                rpath,
                mount.mount_point().display()
            );

            let editors = detect_local_editors();
            let chosen = if let Some(req) = editor {
                let req_l = req.to_lowercase();
                editors
                    .into_iter()
                    .find(|e| {
                        e.id.to_lowercase() == req_l || e.name.to_lowercase().contains(&req_l)
                    })
                    .context(format!("editor `{req}` not found"))?
            } else {
                editors
                    .into_iter()
                    .find(|e| e.supports_folders)
                    .context("no local editor detected")?
            };

            println!(
                "Opening in {}... Press Ctrl-C to flush changes and unmount.",
                chosen.name
            );
            open_path_in_editor(&chosen, mount.mount_point())?;

            let mut ev_rx = mount.subscribe_events();
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {
                        println!("\nFlushing pending writes and unmounting...");
                        break;
                    }
                    ev = ev_rx.recv() => {
                        if let Ok(event) = ev {
                            match event {
                                VfsEvent::FileHydrated { remote_path, bytes } => {
                                    println!("[按需下载] {remote_path} ({bytes} bytes)");
                                }
                                VfsEvent::FileUploaded { remote_path, bytes } => {
                                    println!("[自动回传] {remote_path} ({bytes} bytes)");
                                }
                                VfsEvent::FileUploadError { remote_path, error } => {
                                    eprintln!("[回传失败] {remote_path}: {error}");
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }

            mount.unmount().await?;
            println!("Unmounted cleanly.");
        }
        Commands::Bench {
            size_mb,
            remote_dir,
        } => {
            let dir = tempfile_dir()?;
            let local_src = dir.join("bench_payload.bin");
            let local_dst = dir.join("bench_download.bin");
            let total_bytes = size_mb * 1024 * 1024;
            let payload = vec![0xA5u8; total_bytes];
            std::fs::write(&local_src, &payload)?;

            let rpath = resolve_path(&remote_dir, default_remote.as_deref(), is_s3)
                .join(format!("mysftp_bench_{}.bin", std::process::id()));

            let t0 = Instant::now();
            session
                .upload_from_file(
                    &local_src,
                    &rpath,
                    0,
                    None,
                    Arc::new(TransferMetrics::new(total_bytes as u64)),
                    limiter.clone(),
                    cancel.clone(),
                )
                .await?;
            let up_secs = t0.elapsed().as_secs_f64().max(1e-6);

            let t1 = Instant::now();
            session
                .download_to_file(
                    &rpath,
                    &local_dst,
                    0,
                    Arc::new(TransferMetrics::new(total_bytes as u64)),
                    limiter,
                    cancel,
                )
                .await?;
            let down_secs = t1.elapsed().as_secs_f64().max(1e-6);
            let _ = session.remove_file(&rpath).await;

            println!(
                "Bench ({size_mb} MiB, pipeline={}): upload {:.2} MiB/s, download {:.2} MiB/s",
                cli.pipeline,
                size_mb as f64 / up_secs,
                size_mb as f64 / down_secs
            );
        }
        Commands::Bookmark(_) => unreachable!(),
    }

    Ok(())
}

fn handle_bookmark_cmd(store: &AppStore, action: &BookmarkCmd) -> Result<()> {
    match action {
        BookmarkCmd::List => {
            for b in store.list_bookmarks()? {
                let proto = b.protocol.scheme();
                println!(
                    "[{proto}]\t{}\t{}@{}:{}",
                    b.nickname,
                    b.username.as_deref().unwrap_or(""),
                    b.host,
                    b.effective_port()
                );
            }
        }
        BookmarkCmd::Add {
            nickname,
            host,
            protocol,
            port,
            user,
            path,
            identity,
            region,
            bucket,
            s3_sig,
            s3_style,
            s3_list_api,
            s3_http,
            s3_insecure,
            secret_key,
        } => {
            let proto: ProtocolKind = (*protocol).into();
            let mut p = match proto {
                ProtocolKind::Sftp => SftpProfile::new(host),
                ProtocolKind::Ftp | ProtocolKind::Ftps | ProtocolKind::FtpsImplicit => {
                    anyhow::bail!("Use OreoTerm File Transfer")
                }
                ProtocolKind::S3 => SftpProfile::new_s3(host),
            };
            p.nickname = nickname.clone();
            p.port = *port;
            p.username = user.clone();
            p.default_path = path.clone();
            p.identity_file = identity.clone();
            if proto == ProtocolKind::S3 {
                let mut s3 = S3Options::default();
                if let Some(r) = region {
                    s3.region = r.clone();
                }
                s3.bucket = bucket.clone();
                if let Some(sig) = s3_sig {
                    s3.signature_version = (*sig).into();
                }
                if let Some(st) = s3_style {
                    s3.addressing_style = (*st).into();
                }
                if let Some(la) = s3_list_api {
                    s3.list_api_version = (*la).into();
                }
                if *s3_http {
                    s3.use_tls = false;
                }
                if *s3_insecure {
                    s3.allow_invalid_certs = true;
                }
                p.s3 = Some(s3);
                if let Some(sk) = secret_key {
                    let cred_store = default_credential_store();
                    let k = s3_account_key(
                        &p.host,
                        p.effective_port(),
                        p.username.as_deref().unwrap_or(""),
                    );
                    cred_store.set_password(&k, sk)?;
                }
            }
            store.upsert_bookmark(&p)?;
            println!("Saved bookmark `{}` ({})", p.nickname, p.id);
        }
        BookmarkCmd::Remove { name } => {
            let Some(b) = store.find_bookmark_by_name(name)? else {
                bail!("bookmark not found: {name}");
            };
            store.delete_bookmark(b.id)?;
            println!("Removed bookmark `{}`", b.nickname);
        }
        BookmarkCmd::ImportDuck { file } => {
            let xml = std::fs::read_to_string(file)?;
            let p = import_duck_plist(&xml)?;
            store.upsert_bookmark(&p)?;
            println!("Imported `.duck` bookmark `{}` ({})", p.nickname, p.host);
        }
        BookmarkCmd::ExportDuck { name, file } => {
            let Some(b) = store.find_bookmark_by_name(name)? else {
                bail!("bookmark not found: {name}");
            };
            let xml = export_duck_plist(&b)?;
            std::fs::write(file, xml)?;
            println!("Exported `{}` to {}", b.nickname, file.display());
        }
    }
    Ok(())
}

fn resolve_profile(
    cli: &Cli,
    store: &AppStore,
) -> Result<(SftpProfile, Option<String>, S3Credentials)> {
    let has_s3_flags = cli.s3_endpoint.is_some()
        || cli.s3_region.is_some()
        || cli.s3_bucket.is_some()
        || cli.s3_access_key.is_some()
        || cli.s3_secret_key.is_some()
        || cli.s3_session_token.is_some()
        || cli.s3_profile.is_some()
        || cli.s3_sig.is_some()
        || cli.s3_style.is_some()
        || cli.s3_list_api.is_some()
        || cli.s3_http
        || cli.s3_insecure;

    let (mut profile, mut s3_creds) = if let Some(bm_name) = &cli.bookmark {
        let b = store
            .find_bookmark_by_name(bm_name)?
            .with_context(|| format!("bookmark not found: {bm_name}"))?;
        (b, S3Credentials::default())
    } else if let Some(target) = &cli.target {
        if target.starts_with("s3://")
            || target.starts_with("s3+http://")
            || target.starts_with("s3+https://")
        {
            parse_s3_uri(target)?
        } else if target.starts_with("sftp://") {
            let url = Url::parse(target).context("invalid sftp:// URI")?;
            let host = url
                .host_str()
                .context("sftp:// URI missing host")?
                .to_string();
            let mut p = SftpProfile::new(host);
            p.port = url.port();
            if !url.username().is_empty() {
                p.username = Some(url.username().to_string());
            }
            if !url.path().is_empty() && url.path() != "/" {
                p.default_path = Some(url.path().to_string());
            }
            (p, S3Credentials::default())
        } else if has_s3_flags {
            (SftpProfile::new_s3(target), S3Credentials::default())
        } else {
            (SftpProfile::new(target), S3Credentials::default())
        }
    } else if has_s3_flags {
        let ep = cli.s3_endpoint.as_deref().unwrap_or("s3.amazonaws.com");
        (SftpProfile::new_s3(ep), S3Credentials::default())
    } else {
        bail!("must specify --target <sftp://...|s3://...|host> or --bookmark <name>");
    };

    if has_s3_flags {
        profile.protocol = ProtocolKind::S3;
        let mut s3 = profile.s3.take().unwrap_or_default();
        if let Some(ep) = &cli.s3_endpoint {
            profile.host = ep.clone();
        }
        if let Some(r) = &cli.s3_region {
            s3.region = r.clone();
        }
        if let Some(b) = &cli.s3_bucket {
            s3.bucket = Some(b.clone());
        }
        if let Some(ak) = &cli.s3_access_key {
            profile.username = Some(ak.clone());
            s3_creds.access_key_id = Some(ak.clone());
        }
        if let Some(sk) = &cli.s3_secret_key {
            s3_creds.secret_access_key = Some(sk.clone());
        }
        if let Some(tok) = &cli.s3_session_token {
            s3.session_token = Some(tok.clone());
            s3_creds.session_token = Some(tok.clone());
        }
        if let Some(prof) = &cli.s3_profile {
            s3.aws_profile = Some(prof.clone());
        }
        if let Some(sig) = cli.s3_sig {
            s3.signature_version = sig.into();
        }
        if let Some(style) = cli.s3_style {
            s3.addressing_style = style.into();
        }
        if let Some(la) = cli.s3_list_api {
            s3.list_api_version = la.into();
        }
        if cli.s3_http {
            s3.use_tls = false;
        }
        if cli.s3_insecure {
            s3.allow_invalid_certs = true;
        }
        profile.s3 = Some(s3);
    }

    if let Some(u) = &cli.user {
        profile.username = Some(u.clone());
        if profile.is_s3() && s3_creds.access_key_id.is_none() {
            s3_creds.access_key_id = Some(u.clone());
        }
    }
    if let Some(port) = cli.port {
        profile.port = Some(port);
    }
    if let Some(id) = &cli.identity {
        profile.identity_file = Some(id.clone());
    }
    if let Some(kh) = &cli.known_hosts {
        profile.known_hosts_path = Some(kh.clone());
    }
    if let Some(sc) = &cli.ssh_config {
        profile.ssh_config_path = Some(sc.clone());
    }
    profile.pipeline_depth = cli.pipeline;
    profile.chunk_size = cli.chunk_size;
    let default_remote = profile.default_path.clone();
    Ok((profile, default_remote, s3_creds))
}

fn resolve_path(arg: &str, default_remote: Option<&str>, is_s3: bool) -> RemotePath {
    if arg == "." {
        if let Some(def) = default_remote {
            return RemotePath::new(def);
        }
        if is_s3 {
            return RemotePath::root();
        }
    }
    RemotePath::new(arg)
}

fn tempfile_dir() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("mysftp-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn default_credential_store() -> Box<dyn CredentialStore> {
    #[cfg(target_os = "macos")]
    {
        Box::new(core_store::MacOsKeychainStore::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(core_store::MemoryCredentialStore::default())
    }
}
