//! Direct FTP profiles reuse the stdio adapter, with per-process configuration.
use super::*;
use core_model::{ProtocolKind, SftpProfile};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

pub fn validate(profile: &SftpProfile) -> CoreResult<()> {
    let host = &profile.host;
    if !profile.protocol.is_ftp()
        || host.is_empty()
        || profile.effective_port() == 0
        || host
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "/@?#,\\[]".contains(c))
        || (host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_err())
        || profile
            .username
            .as_deref()
            .is_none_or(|s| s.trim().is_empty() || s.chars().any(char::is_control))
    {
        return Err(CoreError::Config(
            "FTP requires a host, port and username".into(),
        ));
    }
    Ok(())
}

pub(super) async fn client(
    bin: &Path,
    profile: &SftpProfile,
    password: &str,
) -> CoreResult<Command> {
    validate(profile)?;
    if password.is_empty() || password.contains(['\n', '\r', '\0']) {
        return Err(CoreError::Config("Invalid FTP password".into()));
    }
    // rclone expects an obscured password. Pass it through stdin, never argv or a config file.
    let mut child = helper(bin)
        .env_clear()
        .args(["obscure", "-", "--config", EMPTY_CONFIG])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(password.as_bytes())
        .await?;
    let output = child.wait_with_output().await?;
    let encoded = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || encoded.trim().is_empty() {
        return Err(CoreError::Config(
            "Unable to prepare FTP credentials".into(),
        ));
    }
    // Neither named remotes nor inherited RCLONE_* overrides may alter TLS policy.
    let mut cmd = command(bin, "oreoftp:", Some(Path::new(EMPTY_CONFIG)));
    cmd.env_clear();
    // Windows socket providers resolve their DLLs relative to SystemRoot.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    cmd.env("RCLONE_CONFIG_OREOFTP_TYPE", "ftp")
        .env("RCLONE_CONFIG_OREOFTP_HOST", &profile.host)
        .env(
            "RCLONE_CONFIG_OREOFTP_PORT",
            profile.effective_port().to_string(),
        )
        .env(
            "RCLONE_CONFIG_OREOFTP_USER",
            profile.username.as_deref().unwrap(),
        )
        .env("RCLONE_CONFIG_OREOFTP_PASS", encoded.trim())
        .env(
            "RCLONE_CONFIG_OREOFTP_TLS",
            (profile.protocol == ProtocolKind::FtpsImplicit).to_string(),
        )
        .env(
            "RCLONE_CONFIG_OREOFTP_EXPLICIT_TLS",
            (profile.protocol == ProtocolKind::Ftps).to_string(),
        )
        .env("RCLONE_CONTIMEOUT", "12s")
        .env("RCLONE_LOW_LEVEL_RETRIES", "1");
    Ok(cmd)
}

pub async fn connect(profile: &SftpProfile, password: &str) -> CoreResult<SftpSessionHandle> {
    SftpSessionHandle::stdio(client(&executable()?, profile, password).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints_and_ports_are_protocol_specific() {
        let mut p = SftpProfile::new("localhost");
        p.username = Some("test".into());
        assert!(validate(&p).is_err());
        for (kind, port) in [
            (ProtocolKind::Ftp, 21),
            (ProtocolKind::Ftps, 21),
            (ProtocolKind::FtpsImplicit, 990),
        ] {
            p.protocol = kind;
            validate(&p).unwrap();
            assert_eq!(p.effective_port(), port);
        }
        for bad in ["ftp://foo", "host:22", "test@host", "host\r\n", ""] {
            p.host = bad.into();
            assert!(validate(&p).is_err());
        }
    }
}
