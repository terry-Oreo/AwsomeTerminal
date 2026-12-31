use core_model::{CoreError, CoreResult, SftpProfile};
use ssh2_config::{ParseRule, SshConfig};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A parsed hop from `ProxyJump` (`[user@]host[:port]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpHop {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

impl JumpHop {
    pub fn parse_list(raw: &str) -> CoreResult<Vec<Self>> {
        if raw.eq_ignore_ascii_case("none") {
            return Ok(Vec::new());
        }
        raw.split(',').map(Self::parse).collect()
    }

    pub fn parse(raw: &str) -> CoreResult<Self> {
        let invalid = || CoreError::Config(format!("invalid ProxyJump hop: {raw:?}"));
        let s = raw.strip_prefix("ssh://").unwrap_or(raw);
        let (user, address) = match s.split_once('@') {
            Some(("", _)) => return Err(invalid()),
            Some((u, hp)) => (Some(u.to_string()), hp),
            None => (None, s),
        };
        let (host, suffix) = if let Some(rest) = address.strip_prefix('[') {
            let (h, suffix) = rest.split_once(']').ok_or_else(invalid)?;
            h.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
            (h, suffix)
        } else {
            address.split_at(address.find(':').unwrap_or(address.len()))
        };
        if host.is_empty()
            || host.starts_with('-')
            || host.eq_ignore_ascii_case("none")
            || host.contains(['[', ']', '@'])
            || s.contains([',', '/', '\0'])
            || s.chars().any(char::is_whitespace)
        {
            return Err(invalid());
        }
        let port = if suffix.is_empty() {
            None
        } else {
            let digits = suffix.strip_prefix(':').ok_or_else(invalid)?;
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            Some(
                digits
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(invalid)?,
            )
        };
        Ok(Self {
            user,
            host: host.into(),
            port,
        })
    }
}

/// Preserve Host matching and let OpenSSH apply per-hop options and identities.
pub fn terminal_args(p: &SftpProfile, directory: Option<&str>) -> Vec<String> {
    let mut args = vec!["-t".to_string()];
    if !p.use_ssh_config {
        let empty = if cfg!(windows) { "NUL" } else { "/dev/null" };
        args.extend(["-F".into(), empty.into()]);
    } else if let Some(path) = &p.ssh_config_path {
        args.extend(["-F".into(), path.to_string_lossy().into_owned()]);
    }
    if let Some(port) = p.port {
        args.extend(["-p".into(), port.to_string()]);
    }
    if let Some(user) = p.username.as_ref().filter(|u| !u.is_empty()) {
        args.extend(["-l".into(), user.clone()]);
    }
    if p.ssh_key_only() {
        // Do not use BatchMode: host confirmation and key passphrases still matter.
        args.push("-oPreferredAuthentications=publickey".into());
    }
    if let Some(key) = &p.identity_file {
        args.extend(["-i".into(), key.to_string_lossy().into_owned()]);
    }
    if p.identities_only {
        args.push("-oIdentitiesOnly=yes".into());
    }
    if !p.use_ssh_agent {
        args.push("-oIdentityAgent=none".into());
    }
    if let Some(path) = &p.known_hosts_path {
        args.push(format!("-oUserKnownHostsFile=\"{}\"", path.display()));
    }
    if let Some(cmd) = &p.proxy_command {
        args.push(format!("-oProxyCommand={cmd}"));
    }
    if let Some(jump) = &p.proxy_jump {
        args.extend(["-J".into(), jump.clone()]);
    }
    args.extend(["--".into(), p.host.clone()]);
    if let Some(dir) = directory.filter(|d| d.starts_with('/')) {
        args.push(format!(
            "cd {} && exec \"$SHELL\" -l",
            core_model::shell_quote_str(dir)
        ));
    }
    args
}

/// Fully resolved SFTP connection configuration after merging `SftpProfile` with `~/.ssh/config`.
#[derive(Debug, Clone)]
pub struct ResolvedSftpConfig {
    pub original_host: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub default_path: Option<String>,
    pub identity_files: Vec<PathBuf>,
    pub certificate_files: Vec<PathBuf>,
    pub identities_only: bool,
    pub use_ssh_agent: bool,
    pub identity_agent: Option<String>,
    pub proxy_jump: Vec<JumpHop>,
    pub proxy_command: Option<String>,
    pub preferred_auths: Vec<String>,
    pub known_hosts_path: PathBuf,
    pub connect_timeout: Duration,
    pub keepalive_interval: Option<Duration>,
    pub keepalive_max: usize,
    pub compression: bool,
    pub pipeline_depth: usize,
    pub chunk_size: usize,
    pub max_connections: usize,
    pub bandwidth_limit_up_bps: Option<u64>,
    pub bandwidth_limit_down_bps: Option<u64>,
    pub follow_symlinks: bool,
    pub ssh_config_path: Option<PathBuf>,
    pub use_ssh_config: bool,
    pub(crate) terminal_args: Vec<String>,
}

impl ResolvedSftpConfig {
    pub fn from_profile(profile: &SftpProfile) -> CoreResult<Self> {
        let ssh_cfg = if profile.use_ssh_config {
            load_ssh_config(profile.ssh_config_path.as_deref())?
        } else {
            None
        };

        let params = ssh_cfg.as_ref().map(|c| c.query(&profile.host));

        let hostname = params
            .as_ref()
            .and_then(|p| p.host_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| profile.host.clone());

        let port = profile
            .port
            .or_else(|| params.as_ref().and_then(|p| p.port))
            .unwrap_or(22);

        let username = profile
            .username
            .clone()
            .filter(|u| !u.is_empty())
            .or_else(|| params.as_ref().and_then(|p| p.user.clone()))
            .or_else(|| std::env::var("USER").ok())
            .or_else(|| std::env::var("USERNAME").ok())
            .unwrap_or_else(|| "root".to_string());

        let mut identity_files = Vec::new();
        if let Some(explicit) = &profile.identity_file {
            identity_files.push(expand_tilde(explicit));
        }
        if let Some(cfg_files) = params.as_ref().and_then(|p| p.identity_file.as_ref()) {
            for f in cfg_files {
                let expanded = expand_tilde(f);
                if !identity_files.contains(&expanded) {
                    identity_files.push(expanded);
                }
            }
        }

        let certificate_files = params
            .as_ref()
            .and_then(|p| p.certificate_file.as_deref())
            .unwrap_or_default()
            .iter()
            .map(|path| expand_tilde(path))
            .collect();

        let identities_only = profile.identities_only
            || params
                .as_ref()
                .and_then(|p| p.identities_only)
                .unwrap_or(false);

        if !identities_only {
            for default_name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
                if let Some(home) = dirs::home_dir() {
                    let candidate = home.join(".ssh").join(default_name);
                    if candidate.exists() && !identity_files.contains(&candidate) {
                        identity_files.push(candidate);
                    }
                }
            }
        }

        let identity_agent = params
            .as_ref()
            .and_then(|p| p.identity_agent.clone())
            .map(|s| expand_tilde_str(&s))
            .or_else(|| std::env::var("SSH_AUTH_SOCK").ok())
            .or_else(|| cfg!(windows).then(|| r"\\.\pipe\openssh-ssh-agent".into()));

        let use_ssh_agent = profile.use_ssh_agent
            && !matches!(identity_agent.as_deref(), Some("none") | Some("NONE"));

        let configured_jump = params
            .as_ref()
            .and_then(|p| p.proxy_jump.as_ref())
            .map(|v| v.join(","));
        let jump = profile.proxy_jump.as_ref().or_else(|| {
            if profile.proxy_command.is_none() {
                configured_jump.as_ref()
            } else {
                None
            }
        });
        let proxy_jump = jump
            .map(|value| JumpHop::parse_list(value))
            .transpose()?
            .unwrap_or_default();
        let proxy_command = profile
            .proxy_command
            .clone()
            .or_else(|| {
                if profile.proxy_jump.is_none() {
                    params.as_ref().and_then(|p| p.proxy_command.clone())
                } else {
                    None
                }
            })
            .filter(|c| !c.eq_ignore_ascii_case("none"));
        if let Some(cmd) = &proxy_command
            && (cmd.trim().is_empty() || !proxy_jump.is_empty())
        {
            return Err(CoreError::Config(
                "empty ProxyCommand or conflicting ProxyJump and ProxyCommand".into(),
            ));
        }

        let preferred_auths = if !profile.preferred_auths.is_empty() {
            profile.preferred_auths.clone()
        } else if let Some(pref) = params
            .as_ref()
            .and_then(|p| p.preferred_authentications.as_ref())
        {
            pref.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            vec![
                "publickey".to_string(),
                "keyboard-interactive".to_string(),
                "password".to_string(),
            ]
        };

        let known_hosts_path = profile
            .known_hosts_path
            .as_ref()
            .map(|p| expand_tilde(p))
            .or_else(|| {
                params
                    .as_ref()
                    .and_then(|p| p.user_known_hosts_file.as_ref())
                    .and_then(|v| v.first())
                    .map(|s| PathBuf::from(expand_tilde_str(s)))
            })
            .unwrap_or_else(default_known_hosts_path);

        let connect_timeout = params
            .as_ref()
            .and_then(|p| p.connect_timeout)
            .unwrap_or_else(|| Duration::from_secs(profile.connect_timeout_secs.max(1)));

        let keepalive_interval = params
            .as_ref()
            .and_then(|p| p.server_alive_interval)
            .or_else(|| {
                (profile.keepalive_interval_secs > 0)
                    .then(|| Duration::from_secs(profile.keepalive_interval_secs))
            });

        let keepalive_max = params
            .as_ref()
            .and_then(|p| p.server_alive_count_max)
            .unwrap_or(3);

        let compression = params.as_ref().and_then(|p| p.compression).unwrap_or(false);

        let mut launch = profile.clone();
        launch.port = Some(port);
        launch.username = Some(username.clone());
        launch.proxy_jump = jump.cloned();
        let terminal_args = terminal_args(&launch, None);

        Ok(Self {
            terminal_args,
            original_host: profile.host.clone(),
            hostname,
            port,
            username,
            default_path: profile.default_path.clone(),
            identity_files,
            certificate_files,
            identities_only,
            use_ssh_agent,
            identity_agent,
            proxy_jump,
            proxy_command,
            preferred_auths,
            known_hosts_path,
            connect_timeout,
            keepalive_interval,
            keepalive_max,
            compression,
            pipeline_depth: profile.pipeline_depth.clamp(1, 128),
            chunk_size: profile.chunk_size.clamp(4096, 256 * 1024),
            max_connections: profile.max_connections.max(1),
            bandwidth_limit_up_bps: profile.bandwidth_limit_up_bps,
            bandwidth_limit_down_bps: profile.bandwidth_limit_down_bps,
            follow_symlinks: profile.follow_symlinks,
            ssh_config_path: profile.ssh_config_path.clone(),
            use_ssh_config: profile.use_ssh_config,
        })
    }

    /// Like OpenSSH -J a,b, the explicit path to b wins. The first hop
    /// can itself be an alias behind a further bastion. Resolve before dialing.
    pub(crate) fn jump_chain(&self) -> CoreResult<Vec<Self>> {
        let mut chain = Vec::new();
        let mut pending = self.proxy_jump.clone();
        while let Some(hop) = pending.pop() {
            let cfg = self.for_jump_hop(&hop)?;
            if chain.len() >= 32
                || std::iter::once(self).chain(chain.iter()).any(|prev| {
                    prev.original_host.eq_ignore_ascii_case(&cfg.original_host)
                        && prev.port == cfg.port
                        && prev.username == cfg.username
                })
            {
                return Err(CoreError::Config(
                    "cyclic or excessive ProxyJump chain".into(),
                ));
            }
            if pending.is_empty() {
                pending.clone_from(&cfg.proxy_jump);
            }
            chain.push(cfg);
        }
        chain.reverse();
        Ok(chain)
    }

    /// Creates a `ResolvedSftpConfig` for an intermediate `ProxyJump` hop, respecting `~/.ssh/config`.
    pub fn for_jump_hop(&self, hop: &JumpHop) -> CoreResult<Self> {
        let mut hop_profile = SftpProfile::new(&hop.host);
        hop_profile.port = hop.port;
        hop_profile.username = hop.user.clone();
        hop_profile.known_hosts_path = Some(self.known_hosts_path.clone());
        hop_profile.use_ssh_config = self.use_ssh_config;
        hop_profile.ssh_config_path = self.ssh_config_path.clone();
        hop_profile.use_ssh_agent = self.use_ssh_agent;
        hop_profile.connect_timeout_secs = self.connect_timeout.as_secs().max(1);
        Self::from_profile(&hop_profile)
    }
}

fn load_ssh_config(override_path: Option<&Path>) -> CoreResult<Option<SshConfig>> {
    if let Some(path) = override_path {
        return read_config(path, false);
    }
    let home = dirs::home_dir()
        .ok_or_else(|| CoreError::Config("cannot locate SSH config directory".into()))?;
    read_config(&home.join(".ssh/config"), true)
}

// Only a genuinely absent default config is optional. A permission error or
// broken symlink must not turn a configured jump into a direct connection.
fn read_config(path: &Path, optional: bool) -> CoreResult<Option<SshConfig>> {
    if optional && let Err(e) = path.symlink_metadata() {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(CoreError::Config(format!(
            "cannot inspect {}: {e}",
            path.display()
        )));
    }
    let file = File::open(path)
        .map_err(|e| CoreError::Config(format!("cannot open {}: {e}", path.display())))?;
    let mut reader = BufReader::new(file);
    let cfg = SshConfig::default()
        .parse(&mut reader, ParseRule::ALLOW_UNKNOWN_FIELDS)
        .map_err(|e| CoreError::Config(format!("failed to parse {}: {e}", path.display())))?;
    Ok(Some(cfg))
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    PathBuf::from(expand_tilde_str(&s))
}

pub fn expand_tilde_str(s: &str) -> String {
    if s == "~" {
        if let Some(home) = dirs::home_dir() {
            return home.to_string_lossy().into_owned();
        }
    } else if let Some(rest) = s
        .strip_prefix('~')
        .and_then(|s| s.strip_prefix(std::path::is_separator))
    {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).to_string_lossy().into_owned();
        }
    }
    s.to_string()
}

pub fn default_known_hosts_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".ssh")
        .join("known_hosts")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    #[cfg(windows)]
    fn windows_openssh_paths() {
        let mut profile = SftpProfile::new("server");
        profile.use_ssh_config = false;
        let args = terminal_args(&profile, None);
        assert!(args.windows(2).any(|args| args == ["-F", "NUL"]));
        assert_eq!(
            expand_tilde(Path::new(r"~\.ssh\id_ed25519")),
            dirs::home_dir().unwrap().join(r".ssh\id_ed25519")
        );
    }

    #[test]
    #[cfg(unix)]
    fn only_absent_default_config_may_be_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        assert!(read_config(&path, true).unwrap().is_none());
        assert!(load_ssh_config(Some(&path)).is_err());
        std::os::unix::fs::symlink(dir.path().join("missing"), &path).unwrap();
        assert!(read_config(&path, true).is_err());
    }

    #[test]
    fn jump_list_rejects_broken_routes() {
        for value in [
            "", ",", "x,", ",x", "a,,b", "none,b", "@host", "u@", "h:0", "h:65536", "[::1]bad",
            "[::1]:0", "user@a@b", "a b", "a:-1",
        ] {
            assert!(JumpHop::parse_list(value).is_err(), "{value}");
        }
        let hops = JumpHop::parse_list("a,dev@[::1]:2022").unwrap();
        assert_eq!(hops[1].host, "::1");
        assert_eq!(hops[1].port, Some(2022));
        assert!(JumpHop::parse_list("none").unwrap().is_empty());
    }

    #[test]
    fn nested_jump_and_cycle_are_resolved_before_dialing() {
        let mut file = NamedTempFile::new().unwrap();
        writeln!(file, "Host end\n ProxyJump inner\nHost inner\n ProxyJump bob@outer:2233\nHost outer\n Port 2200").unwrap();
        let mut p = SftpProfile::new("end");
        p.ssh_config_path = Some(file.path().into());
        let chain = ResolvedSftpConfig::from_profile(&p)
            .unwrap()
            .jump_chain()
            .unwrap();
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].port, 2233);
        assert_eq!(chain[0].username, "bob");
        writeln!(file, " ProxyJump inner").unwrap();
        assert!(
            ResolvedSftpConfig::from_profile(&p)
                .unwrap()
                .jump_chain()
                .is_err()
        );
        p.use_ssh_config = false;
        p.proxy_jump = Some("outer".into());
        let chain = ResolvedSftpConfig::from_profile(&p)
            .unwrap()
            .jump_chain()
            .unwrap();
        assert_eq!(chain[0].port, 22);
    }

    #[test]
    fn resolves_ssh_config_alias_and_jump() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(
            f,
            "Host prod-alias\n  HostName 10.20.30.40\n  Port 2222\n  User deploy\n  IdentityFile ~/.ssh/id_prod\n  IdentitiesOnly yes\n  ProxyJump bastion@jump.internal:2200\n  PreferredAuthentications publickey,password\n"
        )
        .unwrap();

        let mut profile = SftpProfile::new("prod-alias");
        profile.ssh_config_path = Some(f.path().to_path_buf());
        let resolved = ResolvedSftpConfig::from_profile(&profile).unwrap();

        assert_eq!(resolved.hostname, "10.20.30.40");
        assert_eq!(resolved.port, 2222);
        assert_eq!(resolved.username, "deploy");
        assert!(resolved.identities_only);
        assert_eq!(resolved.proxy_jump.len(), 1);
        assert_eq!(resolved.proxy_jump[0].host, "jump.internal");
        assert_eq!(resolved.proxy_jump[0].port, Some(2200));
        assert_eq!(resolved.proxy_jump[0].user.as_deref(), Some("bastion"));
        assert_eq!(
            resolved.preferred_auths,
            vec!["publickey".to_string(), "password".to_string()]
        );
    }
}
