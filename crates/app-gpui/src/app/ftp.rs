use super::*;

pub(super) fn parse(raw: &str) -> Result<SftpProfile, &'static str> {
    let invalid = tr("请填写 ftp://用户@主机 或 ftps://用户@主机，密码在连接时输入。");
    if raw.chars().any(char::is_control) {
        return Err(invalid);
    }
    let url = Url::parse(raw).map_err(|_| invalid)?;
    let protocol = match url.scheme() {
        "ftp" => ProtocolKind::Ftp,
        "ftps" => ProtocolKind::Ftps,
        "ftps-implicit" => ProtocolKind::FtpsImplicit,
        _ => return Err(invalid),
    };
    if url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(invalid);
    }
    let decode = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8()
            .map(|s| s.into_owned())
            .map_err(|_| invalid)
    };
    let mut p = SftpProfile::new(url.host_str().ok_or(invalid)?.trim_matches(['[', ']']));
    p.protocol = protocol;
    p.username = Some(decode(url.username())?);
    p.port = url.port();
    let path = decode(url.path())?;
    if path.chars().any(char::is_control) {
        return Err(invalid);
    }
    if !path.is_empty() {
        p.default_path = Some(path);
    }
    proto_sftp::rclone::ftp::validate(&p).map_err(|_| invalid)?;
    Ok(p)
}

pub(super) fn address(p: &SftpProfile) -> String {
    let host = if p.host.contains(':') {
        format!("[{}]", p.host)
    } else {
        p.host.clone()
    };
    let Ok(mut url) = Url::parse(&format!(
        "{}://{host}:{}",
        p.protocol.scheme(),
        p.effective_port()
    )) else {
        return format!("{}://{host}", p.protocol.scheme());
    };
    let _ = url.set_username(
        &p.username
            .as_deref()
            .unwrap_or_default()
            .replace('%', "%25"),
    );
    url.set_path(&p.default_path.as_deref().unwrap_or("/").replace('%', "%25"));
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ftp_uri_preserves_mode_and_rejects_embedded_secrets() {
        for raw in [
            "ftp://a:p@host",
            "ftp://host",
            "ftps://a@host:0",
            "ftp://a@host/%00",
            "ftp://a@host/?pass=1",
            "sftp://a@host",
        ] {
            assert!(parse(raw).is_err(), "{raw}");
        }
        for raw in [
            "ftp://a@host",
            "ftps://a%40b@localhost:2221/中文%20dir",
            "ftps-implicit://a@[::1]/%25a",
        ] {
            let p = parse(raw).unwrap();
            let back = parse(&address(&p)).unwrap();
            assert_eq!(p.protocol, back.protocol);
            assert_eq!(p.effective_port(), back.effective_port());
            assert_eq!(p.username, back.username);
            assert_eq!(p.default_path, back.default_path);
        }
    }
}
