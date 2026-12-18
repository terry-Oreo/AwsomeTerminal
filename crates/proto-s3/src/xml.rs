use chrono::{DateTime, Utc};
use core_model::{CoreError, CoreResult};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::io::Cursor;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct S3ErrorBody {
    pub code: String,
    pub message: String,
    pub region: Option<String>,
    pub endpoint: Option<String>,
    pub bucket_name: Option<String>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketInfo {
    pub name: String,
    pub creation_date: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub key: String,
    pub last_modified: Option<DateTime<Utc>>,
    pub etag: Option<String>,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListObjectsPage {
    pub name: Option<String>,
    pub prefix: Option<String>,
    pub marker: Option<String>,
    pub next_marker: Option<String>,
    pub next_continuation_token: Option<String>,
    pub is_truncated: bool,
    pub encoding_type: Option<String>,
    pub contents: Vec<ObjectInfo>,
    pub common_prefixes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteError {
    pub key: String,
    pub code: String,
    pub message: String,
}

pub fn parse_s3_timestamp(s: &str) -> Option<DateTime<Utc>> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    None
}

pub(crate) fn percent_decode_utf8(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_s3_url_field(raw: &str, url_encoded: bool) -> String {
    if !url_encoded {
        return raw.to_string();
    }
    let plus_fixed = raw.replace('+', " ");
    percent_decode_utf8(&plus_fixed)
}

/// Parses an S3 XML `<Error>` response body.
pub fn parse_error_xml(body: &[u8]) -> Option<S3ErrorBody> {
    let text = std::str::from_utf8(body).ok()?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut in_error = false;
    let mut err = S3ErrorBody::default();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "Error" {
                    in_error = true;
                }
                stack.push(tag);
            }
            Ok(Event::Text(e)) if in_error => {
                if let Some(tag) = stack.last() {
                    let val = e.unescape().ok()?.into_owned();
                    match tag.as_str() {
                        "Code" => err.code.push_str(&val),
                        "Message" => err.message.push_str(&val),
                        "Region" => err.region.get_or_insert_with(String::new).push_str(&val),
                        "Endpoint" => err.endpoint.get_or_insert_with(String::new).push_str(&val),
                        "BucketName" => {
                            err.bucket_name
                                .get_or_insert_with(String::new)
                                .push_str(&val)
                        }
                        "RequestId" => err.request_id.get_or_insert_with(String::new).push_str(&val),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }

    (in_error && (!err.code.is_empty() || !err.message.is_empty())).then_some(err)
}

/// Checks if a `200 OK` XML payload (e.g. `CopyObject` or `CompleteMultipartUpload`) actually contains an `<Error>`.
pub fn check_xml_embedded_error(body: &[u8]) -> Option<S3ErrorBody> {
    parse_error_xml(body)
}

/// Parses `ListAllMyBucketsResult` XML (`GET /`).
pub fn parse_list_buckets_xml(body: &[u8]) -> CoreResult<Vec<BucketInfo>> {
    let text = std::str::from_utf8(body)
        .map_err(|e| CoreError::Protocol(format!("invalid UTF-8 in ListBuckets XML: {e}")))?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut buckets = Vec::new();
    let mut cur_name = String::new();
    let mut cur_date = String::new();
    let mut in_bucket = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "Bucket" {
                    in_bucket = true;
                    cur_name.clear();
                    cur_date.clear();
                }
                stack.push(tag);
            }
            Ok(Event::Text(e)) if in_bucket => {
                let val = e
                    .unescape()
                    .map_err(|err| CoreError::Protocol(format!("XML unescape: {err}")))?
                    .into_owned();
                if let Some(tag) = stack.last() {
                    match tag.as_str() {
                        "Name" => cur_name.push_str(&val),
                        "CreationDate" => cur_date.push_str(&val),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "Bucket" && in_bucket {
                    if !cur_name.is_empty() {
                        buckets.push(BucketInfo {
                            name: cur_name.trim().to_string(),
                            creation_date: parse_s3_timestamp(&cur_date),
                        });
                    }
                    in_bucket = false;
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(CoreError::Protocol(format!(
                    "invalid ListBuckets XML: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(buckets)
}

/// Parses both `ListObjectsV2` and legacy `ListObjectsV1` `ListBucketResult` XML payloads.
pub fn parse_list_objects_xml(body: &[u8]) -> CoreResult<ListObjectsPage> {
    let text = std::str::from_utf8(body)
        .map_err(|e| CoreError::Protocol(format!("invalid UTF-8 in ListBucketResult XML: {e}")))?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut page = ListObjectsPage::default();

    let mut in_contents = false;
    let mut cur_key = String::new();
    let mut cur_mtime = String::new();
    let mut cur_etag = String::new();
    let mut cur_size = String::new();

    let mut in_common_prefixes = false;
    let mut cur_cp_prefix = String::new();

    let mut is_truncated_raw = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "Contents" => {
                        in_contents = true;
                        cur_key.clear();
                        cur_mtime.clear();
                        cur_etag.clear();
                        cur_size.clear();
                    }
                    "CommonPrefixes" => {
                        in_common_prefixes = true;
                        cur_cp_prefix.clear();
                    }
                    _ => {}
                }
                stack.push(tag);
            }
            Ok(Event::Text(e)) => {
                let val = e
                    .unescape()
                    .map_err(|err| CoreError::Protocol(format!("XML unescape: {err}")))?
                    .into_owned();
                if let Some(tag) = stack.last() {
                    if in_contents {
                        match tag.as_str() {
                            "Key" => cur_key.push_str(&val),
                            "LastModified" => cur_mtime.push_str(&val),
                            "ETag" => cur_etag.push_str(&val),
                            "Size" => cur_size.push_str(&val),
                            _ => {}
                        }
                    } else if in_common_prefixes {
                        if tag == "Prefix" {
                            cur_cp_prefix.push_str(&val);
                        }
                    } else {
                        match tag.as_str() {
                            "Name" => page.name.get_or_insert_with(String::new).push_str(&val),
                            "Prefix" => page.prefix.get_or_insert_with(String::new).push_str(&val),
                            "Marker" => page.marker.get_or_insert_with(String::new).push_str(&val),
                            "NextMarker" => {
                                page.next_marker
                                    .get_or_insert_with(String::new)
                                    .push_str(&val)
                            }
                            "NextContinuationToken" => {
                                page.next_continuation_token
                                    .get_or_insert_with(String::new)
                                    .push_str(&val)
                            }
                            "IsTruncated" => is_truncated_raw.push_str(&val),
                            "EncodingType" => {
                                page.encoding_type
                                    .get_or_insert_with(String::new)
                                    .push_str(&val)
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "Contents" && in_contents {
                    let size = cur_size.trim().parse::<u64>().unwrap_or(0);
                    let etag = {
                        let trimmed = cur_etag.trim().trim_matches('"');
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    };
                    page.contents.push(ObjectInfo {
                        key: cur_key.clone(),
                        last_modified: parse_s3_timestamp(&cur_mtime),
                        etag,
                        size,
                    });
                    in_contents = false;
                } else if tag == "CommonPrefixes" && in_common_prefixes {
                    if !cur_cp_prefix.is_empty() {
                        page.common_prefixes.push(cur_cp_prefix.clone());
                    }
                    in_common_prefixes = false;
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(CoreError::Protocol(format!(
                    "invalid ListBucketResult XML: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    page.is_truncated = is_truncated_raw.trim().eq_ignore_ascii_case("true");
    let url_encoded = page
        .encoding_type
        .as_deref()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("url"));

    if url_encoded {
        if let Some(p) = &mut page.prefix {
            *p = decode_s3_url_field(p, true);
        }
        if let Some(m) = &mut page.marker {
            *m = decode_s3_url_field(m, true);
        }
        if let Some(nm) = &mut page.next_marker {
            *nm = decode_s3_url_field(nm, true);
        }
        for obj in &mut page.contents {
            obj.key = decode_s3_url_field(&obj.key, true);
        }
        for cp in &mut page.common_prefixes {
            *cp = decode_s3_url_field(cp, true);
        }
    }

    Ok(page)
}

/// Parses `InitiateMultipartUploadResult` (`POST /{key}?uploads`) and returns the `UploadId`.
pub fn parse_initiate_multipart_xml(body: &[u8]) -> CoreResult<String> {
    let text = std::str::from_utf8(body)
        .map_err(|e| CoreError::Protocol(format!("invalid UTF-8 in InitiateMultipart XML: {e}")))?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut upload_id = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => stack.push(local_name(e.name().as_ref())),
            Ok(Event::Text(e)) => {
                if stack.last().map(String::as_str) == Some("UploadId") {
                    let val = e
                        .unescape()
                        .map_err(|err| CoreError::Protocol(format!("XML unescape: {err}")))?;
                    upload_id.push_str(&val);
                }
            }
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(CoreError::Protocol(format!(
                    "invalid InitiateMultipart XML: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    let trimmed = upload_id.trim().to_string();
    if trimmed.is_empty() {
        return Err(CoreError::Protocol(
            "InitiateMultipartUpload response missing UploadId".into(),
        ));
    }
    Ok(trimmed)
}

/// Builds a `<CompleteMultipartUpload>` XML body for `(part_number, etag)` pairs.
pub fn build_complete_multipart_xml(parts: &[(u32, String)]) -> CoreResult<String> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let err_map = |e: std::io::Error| CoreError::Protocol(format!("xml write: {e}"));

    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(err_map)?;
    writer
        .write_event(Event::Start(BytesStart::new("CompleteMultipartUpload")))
        .map_err(err_map)?;

    for (part_num, etag) in parts {
        writer
            .write_event(Event::Start(BytesStart::new("Part")))
            .map_err(err_map)?;
        write_text_tag(&mut writer, "PartNumber", &part_num.to_string())?;
        let clean_etag = etag.trim().trim_matches('"');
        write_text_tag(&mut writer, "ETag", clean_etag)?;
        writer
            .write_event(Event::End(BytesEnd::new("Part")))
            .map_err(err_map)?;
    }

    writer
        .write_event(Event::End(BytesEnd::new("CompleteMultipartUpload")))
        .map_err(err_map)?;
    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| CoreError::Protocol(format!("utf8: {e}")))
}

/// Builds a `<Delete><Quiet>true</Quiet>...</Delete>` XML payload for `POST /{bucket}?delete`.
pub fn build_delete_objects_xml(keys: &[String]) -> CoreResult<String> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let err_map = |e: std::io::Error| CoreError::Protocol(format!("xml write: {e}"));

    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(err_map)?;
    writer
        .write_event(Event::Start(BytesStart::new("Delete")))
        .map_err(err_map)?;
    write_text_tag(&mut writer, "Quiet", "true")?;

    for key in keys {
        writer
            .write_event(Event::Start(BytesStart::new("Object")))
            .map_err(err_map)?;
        write_text_tag(&mut writer, "Key", key)?;
        writer
            .write_event(Event::End(BytesEnd::new("Object")))
            .map_err(err_map)?;
    }

    writer
        .write_event(Event::End(BytesEnd::new("Delete")))
        .map_err(err_map)?;
    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| CoreError::Protocol(format!("utf8: {e}")))
}

/// Parses `<DeleteResult>` `<Error>` entries from `POST /{bucket}?delete`.
pub fn parse_delete_objects_errors_xml(body: &[u8]) -> Vec<DeleteError> {
    let Ok(text) = std::str::from_utf8(body) else {
        return Vec::new();
    };
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<String> = Vec::new();
    let mut errors = Vec::new();
    let mut in_err = false;
    let mut key = String::new();
    let mut code = String::new();
    let mut message = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "Error" {
                    in_err = true;
                    key.clear();
                    code.clear();
                    message.clear();
                }
                stack.push(tag);
            }
            Ok(Event::Text(e)) if in_err => {
                let Ok(val) = e.unescape() else {
                    break;
                };
                if let Some(tag) = stack.last() {
                    match tag.as_str() {
                        "Key" => key.push_str(&val),
                        "Code" => code.push_str(&val),
                        "Message" => message.push_str(&val),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "Error" && in_err {
                    errors.push(DeleteError {
                        key: key.clone(),
                        code: code.clone(),
                        message: message.clone(),
                    });
                    in_err = false;
                }
                stack.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    errors
}

/// Builds `<CreateBucketConfiguration>` XML for non-`us-east-1` regions; returns `None` for `us-east-1`.
pub fn build_create_bucket_xml(region: &str) -> Option<String> {
    if region.is_empty() || region == "us-east-1" {
        return None;
    }
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    let mut root = BytesStart::new("CreateBucketConfiguration");
    root.push_attribute(("xmlns", "http://s3.amazonaws.com/doc/2006-03-01/"));
    writer.write_event(Event::Start(root)).ok()?;
    write_text_tag(&mut writer, "LocationConstraint", region).ok()?;
    writer
        .write_event(Event::End(BytesEnd::new("CreateBucketConfiguration")))
        .ok()?;
    String::from_utf8(writer.into_inner().into_inner()).ok()
}

fn write_text_tag<W: std::io::Write>(
    writer: &mut Writer<W>,
    tag: &str,
    val: &str,
) -> CoreResult<()> {
    let err_map = |e: std::io::Error| CoreError::Protocol(format!("xml write: {e}"));
    writer
        .write_event(Event::Start(BytesStart::new(tag)))
        .map_err(err_map)?;
    writer
        .write_event(Event::Text(BytesText::new(val)))
        .map_err(err_map)?;
    writer
        .write_event(Event::End(BytesEnd::new(tag)))
        .map_err(err_map)?;
    Ok(())
}

fn local_name(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    match s.rsplit_once(':') {
        Some((_, local)) => local.to_string(),
        None => s.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_error_and_embedded_200_error() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <Error>
            <Code>AuthorizationHeaderMalformed</Code>
            <Message>The authorization header is malformed; the region 'us-east-1' is wrong; expecting 'eu-central-1'</Message>
            <Region>eu-central-1</Region>
            <Endpoint>my-bucket.s3.eu-central-1.amazonaws.com</Endpoint>
            <BucketName>my-bucket</BucketName>
        </Error>"#;
        let err = check_xml_embedded_error(xml).unwrap();
        assert_eq!(err.code, "AuthorizationHeaderMalformed");
        assert_eq!(err.region.as_deref(), Some("eu-central-1"));
        assert_eq!(
            err.endpoint.as_deref(),
            Some("my-bucket.s3.eu-central-1.amazonaws.com")
        );
        assert_eq!(err.bucket_name.as_deref(), Some("my-bucket"));
    }

    #[test]
    fn parses_list_buckets() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <ListAllMyBucketsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
            <Buckets>
                <Bucket>
                    <Name>alpha</Name>
                    <CreationDate>2025-01-10T12:00:00.000Z</CreationDate>
                </Bucket>
                <Bucket>
                    <Name>beta</Name>
                    <CreationDate>2026-02-01T00:00:00Z</CreationDate>
                </Bucket>
            </Buckets>
        </ListAllMyBucketsResult>"#;
        let list = parse_list_buckets_xml(xml).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "alpha");
        assert!(list[0].creation_date.is_some());
        assert_eq!(list[1].name, "beta");
    }

    #[test]
    fn parses_v1_and_v2_listing_with_url_encoding_and_plus() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <ListBucketResult>
            <Name>test-bucket</Name>
            <Prefix>docs/</Prefix>
            <Marker>docs/a+file.txt</Marker>
            <NextMarker>docs/report+%E6%8A%A5%E5%91%8A.txt</NextMarker>
            <IsTruncated>true</IsTruncated>
            <EncodingType>url</EncodingType>
            <Contents>
                <Key>docs/a+file%2B1.txt</Key>
                <LastModified>2026-05-01T08:00:00Z</LastModified>
                <ETag>"d41d8cd98f00b204e9800998ecf8427e"</ETag>
                <Size>42</Size>
            </Contents>
            <CommonPrefixes>
                <Prefix>docs/sub+dir/</Prefix>
            </CommonPrefixes>
        </ListBucketResult>"#;
        let page = parse_list_objects_xml(xml).unwrap();
        assert!(page.is_truncated);
        assert_eq!(page.next_marker.as_deref(), Some("docs/report 报告.txt"));
        assert_eq!(page.contents.len(), 1);
        assert_eq!(page.contents[0].key, "docs/a file+1.txt");
        assert_eq!(
            page.contents[0].etag.as_deref(),
            Some("d41d8cd98f00b204e9800998ecf8427e")
        );
        assert_eq!(page.contents[0].size, 42);
        assert_eq!(page.common_prefixes, vec!["docs/sub dir/".to_string()]);
    }

    #[test]
    fn builds_xml_escaped_delete_and_complete_multipart() {
        let del = build_delete_objects_xml(&["a&b<1>.txt".into(), "plain.txt".into()]).unwrap();
        assert!(del.contains("<Quiet>true</Quiet>"));
        assert!(del.contains("<Key>a&amp;b&lt;1&gt;.txt</Key>"));

        let comp = build_complete_multipart_xml(&[(1, "abc".into()), (2, "\"def\"".into())]).unwrap();
        assert!(comp.contains("<PartNumber>1</PartNumber>"));
        assert!(comp.contains("<ETag>abc</ETag>"));
        assert!(comp.contains("<ETag>def</ETag>"));

        assert_eq!(build_create_bucket_xml("us-east-1"), None);
        assert!(build_create_bucket_xml("ap-northeast-1")
            .unwrap()
            .contains("<LocationConstraint>ap-northeast-1</LocationConstraint>"));
    }
}
