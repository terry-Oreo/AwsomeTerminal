use core_model::{
    CoreError, CoreResult, ProtocolKind, S3AddressingStyle, S3ListApiVersion, S3Options,
    S3SignatureVersion, SftpProfile,
};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use uuid::Uuid;

/// Parses a Cyberduck `.duck` Apple XML property list bookmark into an `SftpProfile`.
pub fn import_duck_plist(xml: &str) -> CoreResult<SftpProfile> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut dict_depth: usize = 0;
    let mut in_key = false;
    let mut in_value_tag: Option<String> = None;
    let mut in_array = false;
    let mut current_key: Option<String> = None;

    let mut scalars: HashMap<String, String> = HashMap::new();
    let mut arrays: HashMap<String, Vec<String>> = HashMap::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match name.as_str() {
                    "dict" => dict_depth += 1,
                    "key" if dict_depth == 1 => in_key = true,
                    "array" if dict_depth == 1 => {
                        in_array = true;
                        if let Some(k) = &current_key {
                            arrays.entry(k.clone()).or_default();
                        }
                    }
                    "string" | "integer" | "real" if dict_depth == 1 => {
                        in_value_tag = Some(name);
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if dict_depth == 1 {
                    if name == "true" {
                        if let Some(k) = current_key.take() {
                            scalars.insert(k, "true".into());
                        }
                    } else if name == "false" {
                        if let Some(k) = current_key.take() {
                            scalars.insert(k, "false".into());
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                let text = e
                    .unescape()
                    .map_err(|err| CoreError::Store(format!("xml unescape: {err}")))?
                    .into_owned();
                if in_key {
                    current_key = Some(text);
                } else if in_value_tag.is_some() {
                    if in_array {
                        if let Some(k) = &current_key {
                            arrays.entry(k.clone()).or_default().push(text);
                        }
                    } else if let Some(k) = current_key.take() {
                        scalars.insert(k, text);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match name.as_str() {
                    "dict" => dict_depth = dict_depth.saturating_sub(1),
                    "key" => in_key = false,
                    "array" => {
                        in_array = false;
                        current_key = None;
                    }
                    "string" | "integer" | "real" => in_value_tag = None,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(CoreError::Store(format!("invalid .duck plist XML: {err}"))),
            _ => {}
        }
        buf.clear();
    }

    let proto_lower = scalars
        .get("Protocol")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "sftp".to_string());

    let is_s3 = matches!(proto_lower.as_str(), "s3" | "s3-http" | "s3s");
    if !is_s3 && proto_lower != "sftp" {
        return Err(CoreError::Unsupported(format!(
            "bookmark protocol '{proto_lower}' is not supported (expected sftp or s3)"
        )));
    }

    let host = scalars
        .get("Hostname")
        .cloned()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| {
            if is_s3 {
                "s3.amazonaws.com".to_string()
            } else {
                String::new()
            }
        });
    if host.is_empty() {
        return Err(CoreError::Store(".duck bookmark missing Hostname".into()));
    }

    let mut profile = if is_s3 {
        let mut p = SftpProfile::new_s3(host.clone());
        let mut s3 = S3Options::default();
        s3.use_tls = match scalars.get("S3 TLS").map(|s| s.as_str()) {
            Some("false") => false,
            Some("true") => true,
            _ => proto_lower != "s3-http",
        };
        if let Some(region) = scalars.get("Region").filter(|s| !s.is_empty()) {
            s3.region = region.clone();
        }
        if let Some(bucket) = scalars.get("S3 Bucket").filter(|s| !s.is_empty()) {
            s3.bucket = Some(bucket.clone());
        }
        if let Some(sig) = scalars.get("S3 Signature Version") {
            s3.signature_version = match sig.to_ascii_lowercase().as_str() {
                "v4" => S3SignatureVersion::V4,
                "v2" => S3SignatureVersion::V2,
                "anonymous" => S3SignatureVersion::Anonymous,
                _ => S3SignatureVersion::Auto,
            };
        }
        if let Some(style) = scalars.get("S3 Addressing Style") {
            s3.addressing_style = match style.to_ascii_lowercase().as_str() {
                "path" => S3AddressingStyle::Path,
                "virtual_hosted" | "virtual" => S3AddressingStyle::VirtualHosted,
                _ => S3AddressingStyle::Auto,
            };
        }
        if let Some(list_api) = scalars.get("S3 List API") {
            s3.list_api_version = match list_api.to_ascii_lowercase().as_str() {
                "v2" => S3ListApiVersion::V2,
                "v1" => S3ListApiVersion::V1,
                _ => S3ListApiVersion::Auto,
            };
        }
        if scalars.get("S3 Allow Invalid Certs").map(|s| s.as_str()) == Some("true") {
            s3.allow_invalid_certs = true;
        }
        p.s3 = Some(s3);
        p
    } else {
        SftpProfile::new(host.clone())
    };
    if let Some(uuid_str) = scalars.get("UUID") {
        if let Ok(parsed) = Uuid::parse_str(uuid_str) {
            profile.id = parsed;
        }
    }
    if let Some(nick) = scalars.get("Nickname").filter(|s| !s.is_empty()) {
        profile.nickname = nick.clone();
    }
    if let Some(port_s) = scalars.get("Port") {
        if let Ok(p) = port_s.parse::<u16>() {
            profile.port = Some(p);
        }
    }
    if let Some(user) = scalars.get("Username").filter(|s| !s.is_empty()) {
        profile.username = Some(user.clone());
    }
    if let Some(path) = scalars.get("Path").filter(|s| !s.is_empty()) {
        profile.default_path = Some(path.clone());
    }
    if let Some(key_file) = scalars.get("Private Key File").filter(|s| !s.is_empty()) {
        profile.identity_file = Some(PathBuf::from(key_file));
    }
    if let Some(comment) = scalars.get("Comment").filter(|s| !s.is_empty()) {
        profile.notes = Some(comment.clone());
    }
    if let Some(labels) = arrays.get("Labels") {
        profile.tags = labels.clone();
    }

    Ok(profile)
}

/// Exports an `SftpProfile` into Cyberduck's native `.duck` XML property list format.
pub fn export_duck_plist(profile: &SftpProfile) -> CoreResult<String> {
    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b'\t', 1);
    let err_map = |e: std::io::Error| CoreError::Store(format!("xml write: {e}"));

    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(err_map)?;
    writer
        .write_event(Event::DocType(BytesText::from_escaped(
            " plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\"",
        )))
        .map_err(err_map)?;

    let mut plist = BytesStart::new("plist");
    plist.push_attribute(("version", "1.0"));
    writer.write_event(Event::Start(plist)).map_err(err_map)?;
    writer
        .write_event(Event::Start(BytesStart::new("dict")))
        .map_err(err_map)?;

    let proto_str = match profile.protocol {
        ProtocolKind::Sftp => "sftp",
        ProtocolKind::Ftp | ProtocolKind::Ftps | ProtocolKind::FtpsImplicit => {
            return Err(CoreError::Unsupported("FTP .duck export is unavailable".into()));
        }
        ProtocolKind::S3 => {
            if profile.s3_options().use_tls {
                "s3"
            } else {
                "s3-http"
            }
        }
    };
    write_kv(&mut writer, "Protocol", proto_str)?;
    write_kv(&mut writer, "UUID", &profile.id.to_string())?;
    write_kv(&mut writer, "Nickname", &profile.nickname)?;
    write_kv(&mut writer, "Hostname", &profile.host)?;
    write_kv(
        &mut writer,
        "Port",
        &profile.effective_port().to_string(),
    )?;
    if let Some(user) = &profile.username {
        write_kv(&mut writer, "Username", user)?;
    }
    if let Some(path) = &profile.default_path {
        write_kv(&mut writer, "Path", path)?;
    }
    if let Some(key) = &profile.identity_file {
        write_kv(&mut writer, "Private Key File", &key.to_string_lossy())?;
    }
    if profile.is_s3() {
        let s3 = profile.s3_options();
        write_kv(&mut writer, "Region", &s3.region)?;
        if let Some(b) = &s3.bucket {
            write_kv(&mut writer, "S3 Bucket", b)?;
        }
        write_kv(
            &mut writer,
            "S3 TLS",
            if s3.use_tls { "true" } else { "false" },
        )?;
        let sig_s = match s3.signature_version {
            S3SignatureVersion::Auto => "auto",
            S3SignatureVersion::V4 => "v4",
            S3SignatureVersion::V2 => "v2",
            S3SignatureVersion::Anonymous => "anonymous",
        };
        write_kv(&mut writer, "S3 Signature Version", sig_s)?;
        let style_s = match s3.addressing_style {
            S3AddressingStyle::Auto => "auto",
            S3AddressingStyle::Path => "path",
            S3AddressingStyle::VirtualHosted => "virtual_hosted",
        };
        write_kv(&mut writer, "S3 Addressing Style", style_s)?;
        let list_s = match s3.list_api_version {
            S3ListApiVersion::Auto => "auto",
            S3ListApiVersion::V2 => "v2",
            S3ListApiVersion::V1 => "v1",
        };
        write_kv(&mut writer, "S3 List API", list_s)?;
        if s3.allow_invalid_certs {
            write_kv(&mut writer, "S3 Allow Invalid Certs", "true")?;
        }
    }
    if let Some(notes) = &profile.notes {
        write_kv(&mut writer, "Comment", notes)?;
    }
    if !profile.tags.is_empty() {
        write_tag(&mut writer, "key", "Labels")?;
        writer
            .write_event(Event::Start(BytesStart::new("array")))
            .map_err(err_map)?;
        for tag in &profile.tags {
            write_tag(&mut writer, "string", tag)?;
        }
        writer
            .write_event(Event::End(BytesEnd::new("array")))
            .map_err(err_map)?;
    }

    writer
        .write_event(Event::End(BytesEnd::new("dict")))
        .map_err(err_map)?;
    writer
        .write_event(Event::End(BytesEnd::new("plist")))
        .map_err(err_map)?;

    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| CoreError::Store(format!("utf8: {e}")))
}

fn write_kv<W: std::io::Write>(
    writer: &mut Writer<W>,
    key: &str,
    val: &str,
) -> CoreResult<()> {
    write_tag(writer, "key", key)?;
    write_tag(writer, "string", val)?;
    Ok(())
}

fn write_tag<W: std::io::Write>(
    writer: &mut Writer<W>,
    tag: &str,
    text: &str,
) -> CoreResult<()> {
    let err_map = |e: std::io::Error| CoreError::Store(format!("xml write: {e}"));
    writer
        .write_event(Event::Start(BytesStart::new(tag)))
        .map_err(err_map)?;
    writer
        .write_event(Event::Text(BytesText::new(text)))
        .map_err(err_map)?;
    writer
        .write_event(Event::End(BytesEnd::new(tag)))
        .map_err(err_map)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duck_plist_round_trip() {
        let mut p = SftpProfile::new("files.example.org");
        p.nickname = "Files Org".into();
        p.port = Some(2222);
        p.username = Some("terry".into());
        p.default_path = Some("/srv/uploads".into());
        p.identity_file = Some(PathBuf::from("~/.ssh/id_ed25519"));
        p.notes = Some("Production SFTP".into());
        p.tags = vec!["work".into(), "sftp".into()];

        let xml = export_duck_plist(&p).unwrap();
        assert!(xml.contains("<string>sftp</string>"));
        let parsed = import_duck_plist(&xml).unwrap();
        assert_eq!(parsed.id, p.id);
        assert_eq!(parsed.nickname, p.nickname);
        assert_eq!(parsed.host, p.host);
        assert_eq!(parsed.port, p.port);
        assert_eq!(parsed.username, p.username);
        assert_eq!(parsed.default_path, p.default_path);
        assert_eq!(parsed.identity_file, p.identity_file);
        assert_eq!(parsed.notes, p.notes);
        assert_eq!(parsed.tags, p.tags);
    }

    #[test]
    fn s3_duck_plist_round_trip() {
        let mut p = SftpProfile::new_s3("minio.local");
        p.nickname = "Legacy MinIO".into();
        p.port = Some(9000);
        p.username = Some("AKIA123".into());
        p.default_path = Some("/backups".into());
        p.s3 = Some(S3Options {
            region: "eu-west-1".into(),
            bucket: Some("archive".into()),
            use_tls: false,
            allow_invalid_certs: true,
            signature_version: S3SignatureVersion::V2,
            addressing_style: S3AddressingStyle::Path,
            list_api_version: S3ListApiVersion::V1,
            ..Default::default()
        });

        let xml = export_duck_plist(&p).unwrap();
        assert!(xml.contains("<string>s3-http</string>"));
        let parsed = import_duck_plist(&xml).unwrap();
        assert!(parsed.is_s3());
        assert_eq!(parsed.host, "minio.local");
        assert_eq!(parsed.port, Some(9000));
        assert_eq!(parsed.username.as_deref(), Some("AKIA123"));
        let s3 = parsed.s3_options();
        assert!(!s3.use_tls);
        assert!(s3.allow_invalid_certs);
        assert_eq!(s3.region, "eu-west-1");
        assert_eq!(s3.bucket.as_deref(), Some("archive"));
        assert_eq!(s3.signature_version, S3SignatureVersion::V2);
        assert_eq!(s3.addressing_style, S3AddressingStyle::Path);
        assert_eq!(s3.list_api_version, S3ListApiVersion::V1);

        // Also test standard Cyberduck S3 plist import
        let cyberduck_s3 = r#"<?xml version="1.0" encoding="UTF-8"?>
        <plist version="1.0"><dict>
            <key>Protocol</key><string>s3</string>
            <key>Nickname</key><string>AWS Prod</string>
            <key>Hostname</key><string>s3.ap-northeast-1.amazonaws.com</string>
            <key>Username</key><string>AKIAPROD</string>
            <key>Region</key><string>ap-northeast-1</string>
        </dict></plist>"#;
        let cd = import_duck_plist(cyberduck_s3).unwrap();
        assert!(cd.is_s3());
        assert_eq!(cd.s3_options().region, "ap-northeast-1");
        assert!(cd.s3_options().use_tls);
    }
}
