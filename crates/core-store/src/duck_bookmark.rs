use core_model::{CoreError, CoreResult, SftpProfile};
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

    if let Some(proto) = scalars.get("Protocol") {
        if !proto.eq_ignore_ascii_case("sftp") {
            return Err(CoreError::Unsupported(format!(
                "bookmark protocol '{proto}' is not sftp"
            )));
        }
    }

    let host = scalars
        .get("Hostname")
        .cloned()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| CoreError::Store(".duck bookmark missing Hostname".into()))?;

    let mut profile = SftpProfile::new(host.clone());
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

    write_kv(&mut writer, "Protocol", "sftp")?;
    write_kv(&mut writer, "UUID", &profile.id.to_string())?;
    write_kv(&mut writer, "Nickname", &profile.nickname)?;
    write_kv(&mut writer, "Hostname", &profile.host)?;
    write_kv(
        &mut writer,
        "Port",
        &profile.port.unwrap_or(22).to_string(),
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
}
