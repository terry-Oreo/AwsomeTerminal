use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::Utc;
use core_model::{
    ChecksumAlgo, ConflictPolicy, FileKind, RemotePath, S3AddressingStyle, S3ListApiVersion,
    S3Options, S3SignatureVersion, SftpProfile, TransferOptions,
};
use core_proto::{FindQuery, NonInteractiveHandler, ProtocolSession, TransferMetrics};
use core_transfer::{
    SyncCompareMode, SyncDirection, SyncOptions, TransferManager, execute_sync, part_file_path,
    plan_sync,
};
use md5::Md5;
use proto_s3::signer::{expected_v2_signature, expected_v4_signature, md5_base64, sha256_hex};
use proto_s3::{
    EffectiveAddressing, EffectiveListApi, EffectiveSigVersion, S3Credentials, connect_s3,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MockServerMode {
    ModernV4,
    LegacyV2,
    SilentV1Quirk,
    RegionRedirect,
    AnonymousPublic,
}

#[derive(Clone)]
struct MockObject {
    data: Vec<u8>,
    etag: String,
    sha256_b64: String,
    mtime_rfc3339: String,
}

struct MockState {
    mode: MockServerMode,
    expected_region: String,
    access_key: String,
    secret_key: String,
    max_keys_cap: usize,
    buckets: BTreeMap<String, BTreeMap<String, MockObject>>,
    multiparts: HashMap<String, (String, String, BTreeMap<u32, (Vec<u8>, String)>)>,
    fail_second_part: bool,
    replace_on_get: Option<(usize, MockObject)>,
    get_conditions: Vec<Option<String>>,
    omit_head_etag: bool,
    next_upload_id: u64,
    requests_log: Vec<(String, String)>,
}

impl MockState {
    fn new(mode: MockServerMode) -> Self {
        let mut buckets = BTreeMap::new();
        buckets.insert("test-bucket".to_string(), BTreeMap::new());
        Self {
            mode,
            expected_region: if mode == MockServerMode::RegionRedirect {
                "eu-central-1".to_string()
            } else {
                "us-east-1".to_string()
            },
            access_key: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            max_keys_cap: 2,
            buckets,
            multiparts: HashMap::new(),
            fail_second_part: false,
            replace_on_get: None,
            get_conditions: Vec::new(),
            omit_head_etag: false,
            next_upload_id: 1,
            requests_log: Vec::new(),
        }
    }
}

struct MockS3Server {
    addr: SocketAddr,
    _state: Arc<Mutex<MockState>>,
    handle: JoinHandle<()>,
}

impl Drop for MockS3Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

impl MockS3Server {
    async fn start(mode: MockServerMode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(MockState::new(mode)));
        let st = Arc::clone(&state);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let st_conn = Arc::clone(&st);
                tokio::spawn(async move {
                    let _ = handle_conn(stream, st_conn).await;
                });
            }
        });
        Self {
            addr,
            _state: state,
            handle,
        }
    }

    fn profile(&self, bucket: Option<&str>) -> SftpProfile {
        let mut p = SftpProfile::new_s3("127.0.0.1");
        p.port = Some(self.addr.port());
        p.username = Some("AKIAIOSFODNN7EXAMPLE".into());
        p.s3 = Some(S3Options {
            use_tls: false,
            bucket: bucket.map(str::to_string),
            region: "us-east-1".into(),
            signature_version: S3SignatureVersion::Auto,
            addressing_style: S3AddressingStyle::Auto,
            list_api_version: S3ListApiVersion::Auto,
            multipart_threshold: 5 * 1024 * 1024,
            multipart_chunk_size: 5 * 1024 * 1024,
            multipart_concurrency: 2,
            ..Default::default()
        });
        p
    }

    fn creds(&self) -> S3Credentials {
        S3Credentials {
            access_key_id: Some("AKIAIOSFODNN7EXAMPLE".into()),
            secret_access_key: Some("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into()),
            session_token: None,
        }
    }
}

async fn handle_conn(mut stream: TcpStream, state: Arc<Mutex<MockState>>) -> std::io::Result<()> {
    loop {
        let Some((method, raw_target, headers, body)) = read_http_request(&mut stream).await?
        else {
            break;
        };
        let resp = process_request(&state, &method, &raw_target, &headers, &body);
        stream.write_all(&resp).await?;
        stream.flush().await?;
    }
    Ok(())
}

async fn read_http_request(
    stream: &mut TcpStream,
) -> std::io::Result<Option<(String, String, Vec<(String, String)>, Vec<u8>)>> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let head_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    let mut headers = Vec::new();
    let mut content_len = 0usize;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim().to_string();
            if kl == "content-length" {
                content_len = vt.parse::<usize>().unwrap_or(0);
            }
            headers.push((kl, vt));
        }
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let mut chunk = vec![0u8; (content_len - body.len()).min(65536)];
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);

    Ok(Some((method, target, headers, body)))
}

fn process_request(
    state: &Arc<Mutex<MockState>>,
    method: &str,
    raw_target: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Vec<u8> {
    let (raw_path, raw_query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target, ""),
    };

    let query_params: Vec<(String, String)> = if raw_query.is_empty() {
        Vec::new()
    } else {
        raw_query
            .split('&')
            .filter(|s| !s.is_empty())
            .map(|pair| match pair.split_once('=') {
                Some((k, v)) => (pct_decode(k), pct_decode(v)),
                None => (pct_decode(pair), String::new()),
            })
            .collect()
    };

    let host_hdr = headers
        .iter()
        .find(|(k, _)| k == "host")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let host_only = host_hdr.split(':').next().unwrap_or(host_hdr);

    // Detect Virtual-Hosted-Style vs Path-Style
    let (vhost_bucket, bucket_opt, key_opt) = if let Some(b) = host_only.strip_suffix(".127.0.0.1")
    {
        let k = raw_path.trim_start_matches('/');
        let k_dec = (!k.is_empty()).then(|| pct_decode(k));
        (Some(b.to_string()), Some(b.to_string()), k_dec)
    } else {
        let trimmed = raw_path.trim_start_matches('/');
        if trimmed.is_empty() {
            (None, None, None)
        } else if let Some((b, k)) = trimmed.split_once('/') {
            let k_dec = (!k.is_empty()).then(|| pct_decode(k));
            (None, Some(pct_decode(b)), k_dec)
        } else {
            (None, Some(pct_decode(trimmed)), None)
        }
    };

    let mut st = state.lock().unwrap();
    st.requests_log
        .push((method.to_string(), raw_target.to_string()));

    // Verify Authentication according to server mode
    if let Some(err_resp) = verify_auth(
        &st,
        method,
        raw_path,
        &query_params,
        headers,
        body,
        vhost_bucket.as_deref(),
    ) {
        return err_resp;
    }

    let has_q = |name: &str| query_params.iter().any(|(k, _)| k == name);
    let get_q = |name: &str| {
        query_params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };

    // Service root: ListBuckets
    if bucket_opt.is_none() {
        if method == "GET" {
            let mut xml = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListAllMyBucketsResult><Buckets>",
            );
            for b in st.buckets.keys() {
                xml.push_str(&format!(
                    "<Bucket><Name>{}</Name><CreationDate>2026-01-01T00:00:00Z</CreationDate></Bucket>",
                    xml_escape(b)
                ));
            }
            xml.push_str("</Buckets></ListAllMyBucketsResult>");
            return http_resp(200, "OK", &[], xml.into_bytes());
        }
        return xml_error(405, "MethodNotAllowed", "Unsupported on root", None);
    }

    let bucket = bucket_opt.unwrap();

    // Bucket-level operations (no object key)
    if key_opt.is_none() {
        if has_q("delete") && method == "POST" {
            if st.mode == MockServerMode::LegacyV2 {
                return xml_error(
                    501,
                    "NotImplemented",
                    "Batch delete unsupported on legacy S3",
                    None,
                );
            }
            let expected_md5 = md5_base64(body);
            let got_md5 = headers
                .iter()
                .find(|(k, _)| k == "content-md5")
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            if got_md5 != expected_md5 {
                return xml_error(400, "InvalidDigest", "Missing or invalid Content-MD5", None);
            }
            let keys = parse_delete_keys_xml(body);
            let Some(bmap) = st.buckets.get_mut(&bucket) else {
                return xml_error(404, "NoSuchBucket", "Bucket not found", None);
            };
            for k in keys {
                bmap.remove(&k);
            }
            return http_resp(
                200,
                "OK",
                &[],
                b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><DeleteResult></DeleteResult>".to_vec(),
            );
        }

        match method {
            "HEAD" => {
                if st.buckets.contains_key(&bucket) {
                    return http_resp(200, "OK", &[], Vec::new());
                }
                return xml_error(404, "NoSuchBucket", "Bucket not found", None);
            }
            "PUT" => {
                st.buckets.entry(bucket).or_default();
                return http_resp(200, "OK", &[], Vec::new());
            }
            "DELETE" => {
                let Some(bmap) = st.buckets.get(&bucket) else {
                    return xml_error(404, "NoSuchBucket", "Bucket not found", None);
                };
                if !bmap.is_empty() {
                    return xml_error(409, "BucketNotEmpty", "Bucket not empty", None);
                }
                st.buckets.remove(&bucket);
                return http_resp(204, "No Content", &[], Vec::new());
            }
            "GET" => {
                let is_v2_req = get_q("list-type") == Some("2");
                if is_v2_req && st.mode == MockServerMode::LegacyV2 {
                    return xml_error(501, "NotImplemented", "ListObjectsV2 unsupported", None);
                }
                let Some(bmap) = st.buckets.get(&bucket) else {
                    return xml_error(404, "NoSuchBucket", "Bucket not found", None);
                };
                let prefix = get_q("prefix").unwrap_or("");
                let delimiter = get_q("delimiter");
                let max_keys = get_q("max-keys")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1000)
                    .min(st.max_keys_cap);

                let after_cursor = if is_v2_req && st.mode != MockServerMode::SilentV1Quirk {
                    get_q("continuation-token").map(|s| s.to_string())
                } else {
                    get_q("marker").map(|s| s.to_string())
                };

                // Build unified sorted items (keys and common prefixes)
                let mut entries: Vec<(String, bool, Option<&MockObject>)> = Vec::new();
                let mut seen_cp = std::collections::BTreeSet::new();
                for (k, obj) in bmap {
                    if !k.starts_with(prefix) {
                        continue;
                    }
                    let rest = &k[prefix.len()..];
                    if let Some(d) = delimiter {
                        if let Some(pos) = rest.find(d) {
                            let cp = format!("{}{}{}", prefix, &rest[..pos], d);
                            if seen_cp.insert(cp.clone()) {
                                entries.push((cp, true, None));
                            }
                            continue;
                        }
                    }
                    entries.push((k.clone(), false, Some(obj)));
                }
                entries.sort_by(|a, b| a.0.cmp(&b.0));

                let filtered: Vec<_> = entries
                    .into_iter()
                    .filter(|(name, _, _)| match &after_cursor {
                        Some(cur) => name.as_str() > cur.as_str(),
                        None => true,
                    })
                    .collect();

                let truncated = filtered.len() > max_keys;
                let page_items: Vec<_> = filtered.into_iter().take(max_keys).collect();

                let mut xml =
                    String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult>");
                xml.push_str(&format!("<Name>{}</Name>", xml_escape(&bucket)));
                xml.push_str(&format!(
                    "<Prefix>{}</Prefix>",
                    xml_escape(&url_encode_s3(prefix))
                ));
                xml.push_str("<EncodingType>url</EncodingType>");
                xml.push_str(&format!("<IsTruncated>{truncated}</IsTruncated>"));

                let last_name = page_items.last().map(|(n, _, _)| n.clone());
                if truncated {
                    if is_v2_req && st.mode != MockServerMode::SilentV1Quirk {
                        if let Some(last) = &last_name {
                            xml.push_str(&format!(
                                "<NextContinuationToken>{}</NextContinuationToken>",
                                xml_escape(last)
                            ));
                        }
                    } else if st.mode == MockServerMode::SilentV1Quirk {
                        if let Some(last) = &last_name {
                            xml.push_str(&format!(
                                "<NextMarker>{}</NextMarker>",
                                xml_escape(&url_encode_s3(last))
                            ));
                        }
                    }
                    // LegacyV2 intentionally omits <NextMarker> to exercise client's last-key fallback!
                }

                for (name, is_cp, obj_opt) in page_items {
                    if is_cp {
                        xml.push_str(&format!(
                            "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
                            xml_escape(&url_encode_s3(&name))
                        ));
                    } else if let Some(obj) = obj_opt {
                        xml.push_str(&format!(
                            "<Contents><Key>{}</Key><LastModified>{}</LastModified><ETag>\"{}\"</ETag><Size>{}</Size></Contents>",
                            xml_escape(&url_encode_s3(&name)),
                            obj.mtime_rfc3339,
                            obj.etag,
                            obj.data.len()
                        ));
                    }
                }
                xml.push_str("</ListBucketResult>");
                return http_resp(200, "OK", &[], xml.into_bytes());
            }
            _ => return xml_error(405, "MethodNotAllowed", "Unsupported bucket op", None),
        }
    }

    // Object-level operations
    let key = key_opt.unwrap();

    if has_q("uploads") && method == "POST" {
        if st.mode == MockServerMode::LegacyV2 {
            return xml_error(501, "NotImplemented", "Multipart upload unsupported", None);
        }
        if !st.buckets.contains_key(&bucket) {
            return xml_error(404, "NoSuchBucket", "Bucket not found", None);
        }
        let uid = format!("upload-{}", st.next_upload_id);
        st.next_upload_id += 1;
        st.multiparts
            .insert(uid.clone(), (bucket, key, BTreeMap::new()));
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><InitiateMultipartUploadResult><UploadId>{uid}</UploadId></InitiateMultipartUploadResult>"
        );
        return http_resp(200, "OK", &[], xml.into_bytes());
    }

    if let Some(uid) = get_q("uploadId") {
        let uid_str = uid.to_string();
        if method == "PUT" {
            let pnum = get_q("partNumber")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1);
            if pnum == 2 && st.fail_second_part {
                return xml_error(500, "InternalError", "interrupted", None);
            }
            let Some((_, _, parts)) = st.multiparts.get_mut(&uid_str) else {
                return xml_error(404, "NoSuchUpload", "No such upload", None);
            };
            let etag = hex::encode(Md5::digest(body));
            parts.insert(pnum, (body.to_vec(), etag.clone()));
            return http_resp(200, "OK", &[("ETag", &format!("\"{etag}\""))], Vec::new());
        } else if method == "POST" {
            let Some((b, k, parts)) = st.multiparts.remove(&uid_str) else {
                return xml_error(404, "NoSuchUpload", "No such upload", None);
            };
            let mut combined = Vec::new();
            for (_, (pdata, _)) in parts {
                combined.extend_from_slice(&pdata);
            }
            let obj = build_mock_object(combined, true);
            let etag = obj.etag.clone();
            st.buckets.entry(b).or_default().insert(k, obj);
            let xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><CompleteMultipartUploadResult><ETag>\"{etag}\"</ETag></CompleteMultipartUploadResult>"
            );
            return http_resp(200, "OK", &[], xml.into_bytes());
        } else if method == "DELETE" {
            st.multiparts.remove(&uid_str);
            return http_resp(204, "No Content", &[], Vec::new());
        }
    }

    match method {
        "HEAD" => {
            let Some(obj) = st.buckets.get(&bucket).and_then(|m| m.get(&key)) else {
                return xml_error(404, "NoSuchKey", "Not found", None);
            };
            let len_str = obj.data.len().to_string();
            let etag_hdr = format!("\"{}\"", obj.etag);
            let mut hdrs = vec![
                ("Content-Length", len_str.as_str()),
                ("Last-Modified", obj.mtime_rfc3339.as_str()),
            ];
            if !st.omit_head_etag {
                hdrs.push(("ETag", etag_hdr.as_str()));
            }
            let wants_checksum = headers
                .iter()
                .any(|(k, v)| k == "x-amz-checksum-mode" && v == "ENABLED");
            if wants_checksum && st.mode == MockServerMode::ModernV4 {
                hdrs.push(("x-amz-checksum-sha256", obj.sha256_b64.as_str()));
            }
            http_resp(200, "OK", &hdrs, Vec::new())
        }
        "GET" => {
            // Simulate a service which ignores If-Match. The client must still
            // check the response revision on every request.
            let condition = headers
                .iter()
                .find(|(k, _)| k == "if-match")
                .map(|(_, v)| v.clone());
            st.get_conditions.push(condition);
            if st
                .replace_on_get
                .as_ref()
                .is_some_and(|(n, _)| *n == st.get_conditions.len())
            {
                let (_, replacement) = st.replace_on_get.take().unwrap();
                st.buckets
                    .get_mut(&bucket)
                    .unwrap()
                    .insert(key.clone(), replacement);
            }
            let Some(obj) = st.buckets.get(&bucket).and_then(|m| m.get(&key)) else {
                return xml_error(404, "NoSuchKey", "Not found", None);
            };
            let etag_hdr = format!("\"{}\"", obj.etag);
            if let Some((_, range_val)) = headers.iter().find(|(k, _)| k == "range") {
                if let Some(spec) = range_val.strip_prefix("bytes=") {
                    let (s_str, e_str) = spec.split_once('-').unwrap_or((spec, ""));
                    let start = s_str.parse::<usize>().unwrap_or(0);
                    if start >= obj.data.len() && !obj.data.is_empty() {
                        return xml_error(416, "InvalidRange", "Range out of bounds", None);
                    }
                    let end = if e_str.is_empty() {
                        obj.data.len().saturating_sub(1)
                    } else {
                        e_str
                            .parse::<usize>()
                            .unwrap_or(obj.data.len().saturating_sub(1))
                            .min(obj.data.len().saturating_sub(1))
                    };
                    let slice = if obj.data.is_empty() {
                        Vec::new()
                    } else {
                        obj.data[start..=end].to_vec()
                    };
                    let cl = slice.len().to_string();
                    let cr = format!("bytes {start}-{end}/{}", obj.data.len());
                    return http_resp(
                        206,
                        "Partial Content",
                        &[
                            ("Content-Length", &cl),
                            ("Content-Range", &cr),
                            ("ETag", &etag_hdr),
                        ],
                        slice,
                    );
                }
            }
            let cl = obj.data.len().to_string();
            http_resp(
                200,
                "OK",
                &[("Content-Length", &cl), ("ETag", &etag_hdr)],
                obj.data.clone(),
            )
        }
        "PUT" => {
            if headers
                .iter()
                .any(|(k, v)| k == "if-none-match" && v == "*")
                && st
                    .buckets
                    .get(&bucket)
                    .is_some_and(|b| b.contains_key(&key))
            {
                return xml_error(412, "PreconditionFailed", "Already exists", None);
            }
            if let Some((_, copy_src)) = headers.iter().find(|(k, _)| k == "x-amz-copy-source") {
                let trimmed = copy_src.trim_start_matches('/');
                let Some((sb, sk_enc)) = trimmed.split_once('/') else {
                    return xml_error(400, "InvalidArgument", "Bad copy source", None);
                };
                let sb = pct_decode(sb);
                let sk = pct_decode(sk_enc);
                let Some(src_obj) = st.buckets.get(&sb).and_then(|m| m.get(&sk)).cloned() else {
                    return xml_error(404, "NoSuchKey", "Copy source missing", None);
                };
                let etag = src_obj.etag.clone();
                st.buckets.entry(bucket).or_default().insert(key, src_obj);
                let xml = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><CopyObjectResult><ETag>\"{etag}\"</ETag></CopyObjectResult>"
                );
                return http_resp(200, "OK", &[], xml.into_bytes());
            }
            if !st.buckets.contains_key(&bucket) {
                return xml_error(404, "NoSuchBucket", "Bucket not found", None);
            }
            let obj = build_mock_object(body.to_vec(), false);
            let etag_hdr = format!("\"{}\"", obj.etag);
            st.buckets.get_mut(&bucket).unwrap().insert(key, obj);
            http_resp(200, "OK", &[("ETag", &etag_hdr)], Vec::new())
        }
        "DELETE" => {
            let Some(bmap) = st.buckets.get_mut(&bucket) else {
                return xml_error(404, "NoSuchBucket", "Bucket not found", None);
            };
            bmap.remove(&key);
            http_resp(204, "No Content", &[], Vec::new())
        }
        _ => xml_error(405, "MethodNotAllowed", "Unsupported method", None),
    }
}

fn verify_auth(
    st: &MockState,
    method: &str,
    canonical_uri: &str,
    query_params: &[(String, String)],
    headers: &[(String, String)],
    body: &[u8],
    vhost_bucket: Option<&str>,
) -> Option<Vec<u8>> {
    if st.mode == MockServerMode::AnonymousPublic {
        return None;
    }

    let auth = headers
        .iter()
        .find(|(k, _)| k == "authorization")
        .map(|(_, v)| v.as_str());

    let Some(auth_val) = auth else {
        return Some(xml_error(
            403,
            "AccessDenied",
            "Missing Authorization",
            None,
        ));
    };

    if let Some(rest) = auth_val.strip_prefix("AWS4-HMAC-SHA256 ") {
        if st.mode == MockServerMode::LegacyV2 {
            return Some(xml_error(
                400,
                "InvalidRequest",
                "SigV4 is not supported on this legacy S3 endpoint",
                None,
            ));
        }

        let mut cred_part = "";
        let mut signed_hdrs_part = "";
        let mut sig_part = "";
        for kv in rest.split(',') {
            let kv = kv.trim();
            if let Some(v) = kv.strip_prefix("Credential=") {
                cred_part = v;
            } else if let Some(v) = kv.strip_prefix("SignedHeaders=") {
                signed_hdrs_part = v;
            } else if let Some(v) = kv.strip_prefix("Signature=") {
                sig_part = v;
            }
        }
        let cred_fields: Vec<&str> = cred_part.split('/').collect();
        if cred_fields.len() < 4 || cred_fields[0] != st.access_key {
            return Some(xml_error(403, "InvalidAccessKeyId", "Bad access key", None));
        }
        let req_region = cred_fields[2];
        if req_region != st.expected_region {
            return Some(xml_error(
                400,
                "AuthorizationHeaderMalformed",
                &format!("expecting region '{}'", st.expected_region),
                Some(&st.expected_region),
            ));
        }

        let amz_date = headers
            .iter()
            .find(|(k, _)| k == "x-amz-date")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let payload_hash = headers
            .iter()
            .find(|(k, _)| k == "x-amz-content-sha256")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        if payload_hash != "UNSIGNED-PAYLOAD" && payload_hash != sha256_hex(body) {
            return Some(xml_error(
                400,
                "XAmzContentSHA256Mismatch",
                "Payload SHA256 mismatch",
                None,
            ));
        }

        let signed_hdrs: Vec<&str> = signed_hdrs_part.split(';').collect();
        let expected = expected_v4_signature(
            method,
            canonical_uri,
            query_params,
            headers,
            &signed_hdrs,
            payload_hash,
            amz_date,
            req_region,
            &st.secret_key,
        );
        if expected != sig_part {
            return Some(xml_error(
                403,
                "SignatureDoesNotMatch",
                "SigV4 signature mismatch",
                None,
            ));
        }
        return None;
    }

    if let Some(rest) = auth_val.strip_prefix("AWS ") {
        let Some((ak, sig)) = rest.split_once(':') else {
            return Some(xml_error(
                403,
                "SignatureDoesNotMatch",
                "Malformed SigV2",
                None,
            ));
        };
        if ak != st.access_key {
            return Some(xml_error(403, "InvalidAccessKeyId", "Bad access key", None));
        }
        let date_hdr = headers
            .iter()
            .find(|(k, _)| k == "date")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let expected = expected_v2_signature(
            method,
            vhost_bucket,
            canonical_uri,
            query_params,
            headers,
            date_hdr,
            &st.secret_key,
        );
        if expected != sig {
            return Some(xml_error(
                403,
                "SignatureDoesNotMatch",
                "SigV2 signature mismatch",
                None,
            ));
        }
        return None;
    }

    Some(xml_error(403, "AccessDenied", "Unknown auth scheme", None))
}

fn build_mock_object(data: Vec<u8>, multipart: bool) -> MockObject {
    let md5_hex = hex::encode(Md5::digest(&data));
    let etag = if multipart {
        format!("{md5_hex}-2")
    } else {
        md5_hex
    };
    let sha256_b64 = BASE64.encode(Sha256::digest(&data));
    MockObject {
        data,
        etag,
        sha256_b64,
        mtime_rfc3339: Utc::now().to_rfc3339(),
    }
}

fn parse_delete_keys_xml(body: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(body) else {
        return Vec::new();
    };
    let mut reader = Reader::from_str(text);
    let mut in_key = false;
    let mut keys = Vec::new();
    let mut cur = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.name().as_ref() == b"Key" => {
                in_key = true;
                cur.clear();
            }
            Ok(Event::Text(e)) if in_key => {
                if let Ok(t) = e.unescape() {
                    cur.push_str(&t);
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"Key" => {
                keys.push(cur.clone());
                in_key = false;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    keys
}

fn url_encode_s3(input: &str) -> String {
    proto_s3::signer::uri_encode(input, false)
}

fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_error(status: u16, code: &str, msg: &str, region: Option<&str>) -> Vec<u8> {
    let reg_tag = region
        .map(|r| format!("<Region>{}</Region>", xml_escape(r)))
        .unwrap_or_default();
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{}</Code><Message>{}</Message>{reg_tag}</Error>",
        xml_escape(code),
        xml_escape(msg)
    );
    let reason = match status {
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        416 => "Range Not Satisfiable",
        501 => "Not Implemented",
        _ => "Error",
    };
    let mut hdrs = Vec::new();
    if let Some(r) = region {
        hdrs.push(("x-amz-bucket-region", r));
    }
    http_resp(status, reason, &hdrs, xml.into_bytes())
}

fn http_resp(status: u16, reason: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Vec<u8> {
    let has_cl = headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    let mut out = format!("HTTP/1.1 {status} {reason}\r\nConnection: keep-alive\r\n");
    if !has_cl {
        out.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let mut raw = out.into_bytes();
    raw.extend_from_slice(&body);
    raw
}

#[tokio::test]
async fn modern_s3_sigv4_v2_listing_multipart_batch_delete_and_transfer() {
    let server = MockS3Server::start(MockServerMode::ModernV4).await;
    let profile = server.profile(None);
    let creds = server.creds();

    let sess = connect_s3(&profile, &creds).await.unwrap();
    let info = sess.negotiated_info();
    assert_eq!(info.sig_version, EffectiveSigVersion::V4);
    assert_eq!(info.addressing, EffectiveAddressing::Path);
    assert_eq!(info.list_api, EffectiveListApi::V2);

    // Service root lists buckets
    let root_entries = sess.list(&RemotePath::root()).await.unwrap();
    assert_eq!(root_entries.len(), 1);
    assert_eq!(root_entries[0].name, "test-bucket");

    // Create bucket + multiple objects including UTF-8 & special chars (forcing multi-page V2 listing)
    sess.mkdir(&RemotePath::new("/extra-bucket"), None)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    let names = [
        "alpha.txt",
        "beta+1 (copy).txt",
        "报告 2026+v1.txt",
        "sub/nested.txt",
        "sub/two.txt",
    ];
    for name in &names {
        let local_f = tmp.path().join("src.bin");
        std::fs::write(&local_f, format!("content-of-{name}").as_bytes()).unwrap();
        sess.upload_from_file(
            &local_f,
            &RemotePath::new(format!("/test-bucket/{name}")),
            0,
            None,
            Arc::new(TransferMetrics::new(0)),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    }

    // List bucket root (max_keys=2 forces 2+ pages)
    let bucket_list = sess.list(&RemotePath::new("/test-bucket")).await.unwrap();
    let listed_names: Vec<_> = bucket_list.iter().map(|e| e.name.as_str()).collect();
    assert!(listed_names.contains(&"alpha.txt"));
    assert!(listed_names.contains(&"beta+1 (copy).txt"));
    assert!(listed_names.contains(&"报告 2026+v1.txt"));
    assert!(listed_names.contains(&"sub"));

    // Verify x-amz-checksum-sha256 header & range read
    let report_path = RemotePath::new("/test-bucket/报告 2026+v1.txt");
    let got_sha = sess
        .checksum(&report_path, ChecksumAlgo::Sha256)
        .await
        .unwrap();
    let expected_sha = sha256_hex("content-of-报告 2026+v1.txt".as_bytes());
    assert_eq!(got_sha, expected_sha);

    let slice = sess.read_range(&report_path, 8, 6).await.unwrap();
    assert_eq!(&slice[..], b"of-\xe6\x8a\xa5");

    // Server copy + rename
    let copied = RemotePath::new("/test-bucket/copied.txt");
    sess.server_copy(&RemotePath::new("/test-bucket/alpha.txt"), &copied, false)
        .await
        .unwrap();
    assert!(sess.exists(&copied).await.unwrap());
    let renamed = RemotePath::new("/test-bucket/renamed.txt");
    sess.rename(&copied, &renamed).await.unwrap();
    assert!(!sess.exists(&copied).await.unwrap());
    assert!(sess.exists(&renamed).await.unwrap());

    // Multipart upload (> 5 MiB threshold -> 2 parts)
    let big_len = 5 * 1024 * 1024 + 128 * 1024;
    let big_data: Vec<u8> = (0..big_len).map(|i| (i % 251) as u8).collect();
    let big_local = tmp.path().join("big.bin");
    std::fs::write(&big_local, &big_data).unwrap();
    let big_remote = RemotePath::new("/test-bucket/big.bin");
    sess.upload_from_file(
        &big_local,
        &big_remote,
        0,
        None,
        Arc::new(TransferMetrics::new(big_len as u64)),
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let big_stat = sess.stat(&big_remote).await.unwrap();
    assert_eq!(big_stat.metadata.size, Some(big_len as u64));

    let range_count = || {
        server
            ._state
            .lock()
            .unwrap()
            .requests_log
            .iter()
            .filter(|(method, target)| {
                method == "GET" && target.starts_with("/test-bucket/big.bin")
            })
            .count()
    };
    let before = range_count();
    let segmented = tmp.path().join("segmented.bin");
    let metrics = Arc::new(TransferMetrics::new(0));
    sess.download_to_file(
        &big_remote,
        &segmented,
        0,
        metrics.clone(),
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(range_count() - before, 2);
    assert_eq!(metrics.snapshot().bytes_transferred, big_len as u64);
    assert_eq!(std::fs::read(segmented).unwrap(), big_data);

    // Download via TransferManager with .part resume + checksum verification
    let dl_local = tmp.path().join("big_dl.bin");
    let part = part_file_path(&dl_local);
    std::fs::write(&part, &big_data[..1024 * 1024]).unwrap();

    let tm = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::default()));
    let rec = tm
        .download_file(
            &sess,
            &big_remote,
            &dl_local,
            &TransferOptions {
                conflict_policy: ConflictPolicy::Resume,
                verify_checksum: Some(ChecksumAlgo::Sha256),
                ..Default::default()
            },
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(rec.transferred_bytes, big_len as u64);
    assert_eq!(std::fs::read(&dl_local).unwrap(), big_data);

    // Find with glob
    let found = sess
        .find(
            &RemotePath::new("/test-bucket"),
            &FindQuery {
                name_glob: Some("*.txt".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(found.iter().any(|e| e.name == "nested.txt"));
    assert!(found.iter().all(|e| e.kind == FileKind::File));

    // Recursive delete (exercises POST ?delete batch endpoint)
    let deleted = sess
        .remove_recursive(&RemotePath::new("/test-bucket/sub"))
        .await
        .unwrap();
    assert_eq!(deleted, 2);
    assert!(
        !sess
            .exists(&RemotePath::new("/test-bucket/sub"))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn legacy_s3_auto_negotiates_sigv2_v1_single_put_and_single_delete() {
    let server = MockS3Server::start(MockServerMode::LegacyV2).await;
    // Connect with Auto everything & pinned bucket
    let profile = server.profile(Some("test-bucket"));
    let creds = server.creds();

    let sess = connect_s3(&profile, &creds).await.unwrap();
    let info = sess.negotiated_info();
    assert_eq!(info.sig_version, EffectiveSigVersion::V2);
    assert_eq!(info.addressing, EffectiveAddressing::Path);

    let tmp = tempfile::tempdir().unwrap();
    // Upload 5 objects (> max_keys=2) to exercise ListObjectsV1 without <NextMarker>
    for i in 1..=5 {
        let lf = tmp.path().join(format!("f{i}.txt"));
        std::fs::write(&lf, format!("legacy-data-{i}")).unwrap();
        sess.upload_from_file(
            &lf,
            &RemotePath::new(format!("/dir/file_{i}.txt")),
            0,
            None,
            Arc::new(TransferMetrics::new(0)),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    }

    let entries = sess.list(&RemotePath::new("/dir")).await.unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(sess.negotiated_info().list_api, EffectiveListApi::V1);

    // Upload >5 MiB file: legacy server returns 501 on POST ?uploads -> falls back to single PUT!
    let big_len = 5 * 1024 * 1024 + 64 * 1024;
    let big_data = vec![0x5Au8; big_len];
    let big_local = tmp.path().join("legacy_big.bin");
    std::fs::write(&big_local, &big_data).unwrap();
    let big_remote = RemotePath::new("/dir/legacy_big.bin");
    sess.upload_from_file(
        &big_local,
        &big_remote,
        0,
        None,
        Arc::new(TransferMetrics::new(big_len as u64)),
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(!sess.negotiated_info().supports_multipart);
    assert_eq!(
        sess.stat(&big_remote).await.unwrap().metadata.size,
        Some(big_len as u64)
    );

    // Legacy checksums: MD5 from ETag, SHA-256 via streaming fallback
    let f1_remote = RemotePath::new("/dir/file_1.txt");
    let md5_sum = sess.checksum(&f1_remote, ChecksumAlgo::Md5).await.unwrap();
    assert_eq!(md5_sum, hex::encode(Md5::digest(b"legacy-data-1")));
    let sha_sum = sess
        .checksum(&f1_remote, ChecksumAlgo::Sha256)
        .await
        .unwrap();
    assert_eq!(sha_sum, sha256_hex(b"legacy-data-1"));

    // Recursive delete: legacy server rejects POST ?delete with 501 -> falls back to single DELETE!
    let removed = sess
        .remove_recursive(&RemotePath::new("/dir"))
        .await
        .unwrap();
    assert_eq!(removed, 6);
    assert!(!sess.negotiated_info().supports_batch_delete);
    assert!(sess.list(&RemotePath::root()).await.unwrap().is_empty());
}

#[tokio::test]
async fn silent_v1_quirk_pagination_completes_all_pages() {
    let server = MockS3Server::start(MockServerMode::SilentV1Quirk).await;
    let profile = server.profile(Some("test-bucket"));
    let creds = server.creds();

    let sess = connect_s3(&profile, &creds).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..5 {
        let lf = tmp.path().join(format!("q{i}.txt"));
        std::fs::write(&lf, b"quirk").unwrap();
        sess.upload_from_file(
            &lf,
            &RemotePath::new(format!("/item_{i}.txt")),
            0,
            None,
            Arc::new(TransferMetrics::new(0)),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    }

    let entries = sess.list(&RemotePath::root()).await.unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(sess.negotiated_info().list_api, EffectiveListApi::V1);
}

#[tokio::test]
async fn region_redirect_auto_adjusts_and_sync_works() {
    let server = MockS3Server::start(MockServerMode::RegionRedirect).await;
    // Start with wrong region us-east-1; server requires eu-central-1
    let profile = server.profile(Some("test-bucket"));
    let creds = server.creds();

    let sess = connect_s3(&profile, &creds).await.unwrap();
    assert_eq!(sess.negotiated_info().region, "eu-central-1");

    // Verify core-transfer directory sync works end-to-end against S3SessionHandle
    let local_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(local_dir.path().join("nested")).unwrap();
    std::fs::write(local_dir.path().join("a.txt"), b"hello-a").unwrap();
    std::fs::write(local_dir.path().join("nested/b.txt"), b"hello-b").unwrap();

    let tm = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::default()));
    let sync_opts = SyncOptions {
        direction: SyncDirection::Upload,
        compare: SyncCompareMode::SizeOnly,
        delete_extra: false,
        dry_run: false,
    };
    let plan = plan_sync(
        &sess,
        local_dir.path(),
        &RemotePath::new("/sync"),
        &sync_opts,
    )
    .await
    .unwrap();
    let report = execute_sync(
        &sess,
        &tm,
        &plan,
        &sync_opts,
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(report.uploaded, 2);

    let remote_b = sess
        .read_range(&RemotePath::new("/sync/nested/b.txt"), 0, 100)
        .await
        .unwrap();
    assert_eq!(&remote_b[..], b"hello-b");
}

#[tokio::test]
async fn anonymous_public_s3_access_works_without_credentials() {
    let server = MockS3Server::start(MockServerMode::AnonymousPublic).await;
    let mut profile = server.profile(Some("test-bucket"));
    profile.username = None;
    profile.s3.as_mut().unwrap().signature_version = S3SignatureVersion::Anonymous;

    let sess = connect_s3(&profile, &S3Credentials::default())
        .await
        .unwrap();
    assert_eq!(
        sess.negotiated_info().sig_version,
        EffectiveSigVersion::Anonymous
    );

    sess.touch(&RemotePath::new("/public.txt")).await.unwrap();
    assert!(sess.exists(&RemotePath::new("/public.txt")).await.unwrap());
}

async fn fixture(key: &str) -> (MockS3Server, impl ProtocolSession) {
    let server = MockS3Server::start(MockServerMode::ModernV4).await;
    server
        ._state
        .lock()
        .unwrap()
        .buckets
        .get_mut("test-bucket")
        .unwrap()
        .insert(key.into(), build_mock_object(b"abc".to_vec(), false));
    let session = connect_s3(&server.profile(Some("test-bucket")), &server.creds())
        .await
        .unwrap();
    (server, session)
}

#[tokio::test]
async fn regression_touch_existing() {
    let (_server, sess) = fixture("f").await;
    let f = RemotePath::new("/f");
    assert!(matches!(
        sess.touch(&f).await,
        Err(core_model::CoreError::AlreadyExists(_))
    ));
    assert_eq!(sess.stat(&f).await.unwrap().metadata.size, Some(3));
}

#[tokio::test]
async fn regression_move_inside_self() {
    let (server, sess) = fixture("a/f").await;
    let result = sess
        .rename(&RemotePath::new("/a"), &RemotePath::new("/a/b"))
        .await;
    let state = server._state.lock().unwrap();
    let keys = state.buckets["test-bucket"].keys().collect::<Vec<_>>();
    assert!(result.is_err());
    assert_eq!(keys, ["a/f"]);
}

#[tokio::test]
async fn resume_rejects_a_revision_change_during_prefix_stream_or_parallel_ranges() {
    const MIB: usize = 1024 * 1024;
    // Replace an equal-sized object at the indicated GET boundary.
    for (size, partial, replace_at) in [
        (3, 1, 2),
        (2 * MIB, MIB + 1, 2),
        (6 * MIB, 1, 2),
        (6 * MIB, 1, 3),
    ] {
        let (server, sess) = fixture("f").await;
        let old = build_mock_object(vec![b'a'; size], false);
        let condition = format!("\"{}\"", old.etag);
        {
            let mut state = server._state.lock().unwrap();
            state
                .buckets
                .get_mut("test-bucket")
                .unwrap()
                .insert("f".into(), old);
            state.replace_on_get = Some((replace_at, build_mock_object(vec![b'X'; size], false)));
        }
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("out");
        std::fs::write(&dest, b"keep me").unwrap();
        std::fs::write(part_file_path(&dest), vec![b'a'; partial]).unwrap();
        let tm = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::default()));
        let result = tm
            .download_file(
                &sess,
                &RemotePath::new("/f"),
                &dest,
                &TransferOptions {
                    conflict_policy: ConflictPolicy::Resume,
                    ..Default::default()
                },
                None,
                CancellationToken::new(),
            )
            .await;
        assert!(
            matches!(result, Err(core_model::CoreError::Protocol(ref msg)) if msg.contains("revision changed")),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), b"keep me");
        let state = server._state.lock().unwrap();
        assert!(state.replace_on_get.is_none());
        assert!(
            state
                .get_conditions
                .iter()
                .all(|c| c.as_ref() == Some(&condition))
        );
    }
}

#[tokio::test]
async fn resume_without_etag_restarts_with_one_get() {
    let (server, sess) = fixture("f").await;
    server._state.lock().unwrap().omit_head_etag = true;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::write(part_file_path(&dest), b"a").unwrap();
    let tm = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::default()));
    tm.download_file(
        &sess,
        &RemotePath::new("/f"),
        &dest,
        &TransferOptions {
            conflict_policy: ConflictPolicy::Resume,
            ..Default::default()
        },
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    assert_eq!(server._state.lock().unwrap().get_conditions, [None]);
}

#[tokio::test]
async fn regression_resume_oversized() {
    let (_server, sess) = fixture("f").await;
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("out");
    std::fs::write(part_file_path(&dest), b"stale").unwrap();
    let tm = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::default()));
    let r = tm
        .download_file(
            &sess,
            &RemotePath::new("/f"),
            &dest,
            &TransferOptions {
                conflict_policy: ConflictPolicy::Resume,
                ..Default::default()
            },
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dest).unwrap(),
        "abc",
        "state={:?} bytes={}",
        r.state,
        r.transferred_bytes
    );
}

#[tokio::test]
async fn regression_delete_prefix_keeps_file() {
    let (server, sess) = fixture("a/f").await;
    server
        ._state
        .lock()
        .unwrap()
        .buckets
        .get_mut("test-bucket")
        .unwrap()
        .insert("a".into(), build_mock_object(b"other".to_vec(), false));
    let entries = sess.list(&RemotePath::root()).await.unwrap();
    let dir = entries
        .iter()
        .find(|e| e.kind == FileKind::Directory && e.name == "a")
        .unwrap();
    let count = sess.remove_recursive(&dir.path).await.unwrap();
    assert_eq!(count, 1);
    assert!(sess.remove_dir_recursive(&dir.path).await.is_err());
    assert!(
        sess.exists(&RemotePath::new("/a")).await.unwrap(),
        "deleted {count} objects"
    );
}

#[test]
fn regression_uri() {
    let (p, _) = proto_s3::parse_s3_uri("s3://bucket/a%20b").unwrap();
    assert_eq!(p.default_path.as_deref(), Some("/a b"));
}

#[tokio::test]
async fn regression_sync_missing_local_source() {
    let (_server, sess) = fixture("keep").await;
    let tmp = tempfile::tempdir().unwrap();
    let options = SyncOptions {
        direction: SyncDirection::Upload,
        delete_extra: true,
        ..Default::default()
    };
    let plan = plan_sync(
        &sess,
        &tmp.path().join("missing"),
        &RemotePath::root(),
        &options,
    )
    .await;
    assert!(plan.is_err(), "missing source must stop planning: {plan:?}");
}

#[tokio::test]
async fn regression_sync_missing_remote_source() {
    let (_server, sess) = fixture("keep").await;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("local"), b"keep").unwrap();
    let options = SyncOptions {
        direction: SyncDirection::Download,
        delete_extra: true,
        ..Default::default()
    };
    let plan = plan_sync(&sess, tmp.path(), &RemotePath::new("/missing"), &options).await;
    assert!(plan.is_err(), "missing source must stop planning: {plan:?}");
}

#[tokio::test]
async fn regression_upload_resume_checks_content() {
    let (_server, sess) = fixture("f").await;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("in");
    std::fs::write(&src, b"xyz").unwrap();
    let tm = TransferManager::new(2, None, Arc::new(NonInteractiveHandler::default()));
    let f = RemotePath::new("/f");
    let r = tm
        .upload_file(
            &sess,
            &src,
            &f,
            &TransferOptions {
                conflict_policy: ConflictPolicy::Resume,
                verify_checksum: Some(ChecksumAlgo::Sha256),
                ..Default::default()
            },
            None,
            CancellationToken::new(),
        )
        .await;
    let rec = r.unwrap();
    assert_eq!(
        sess.read_range(&f, 0, 3).await.unwrap().as_ref(),
        b"xyz",
        "state={:?}",
        rec.state
    );
}

#[tokio::test]
async fn move_prefix_keeps_siblings_and_copies_all_pages() {
    let (server, sess) = fixture("a/f").await;
    for key in ["a/sub/item", "a/z", "a2/keep"] {
        sess.touch(&RemotePath::new(key)).await.unwrap();
    }
    sess.rename(&RemotePath::new("/a"), &RemotePath::new("/archive"))
        .await
        .unwrap();
    let state = server._state.lock().unwrap();
    let keys = state.buckets["test-bucket"]
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        ["a2/keep", "archive/f", "archive/sub/item", "archive/z"]
    );
}

#[tokio::test]
async fn s3_resume_replaces_partial_object_and_reports_full_size() {
    let (_server, sess) = fixture("f").await;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("in");
    std::fs::write(&src, b"abcdef").unwrap();
    let tm = TransferManager::new(1, None, Arc::new(NonInteractiveHandler::default()));
    let f = RemotePath::new("/f");
    let opts = TransferOptions {
        conflict_policy: ConflictPolicy::Resume,
        ..Default::default()
    };
    let rec = tm
        .upload_file(&sess, &src, &f, &opts, None, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(rec.transferred_bytes, 6);
    assert_eq!(sess.read_range(&f, 0, 6).await.unwrap().as_ref(), b"abcdef");
}

#[tokio::test]
async fn multipart_reconnect_only_sends_missing_and_modified_parts() {
    let server = MockS3Server::start(MockServerMode::ModernV4).await;
    let mut profile = server.profile(Some("test-bucket"));
    profile.s3.as_mut().unwrap().multipart_concurrency = 1;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("file");
    let mut bytes = vec![4u8; 5 * 1024 * 1024 + 32];
    for modified in [false, true] {
        let remote = RemotePath::new(format!("/resume-{modified}"));
        std::fs::write(&path, &bytes).unwrap();
        server._state.lock().unwrap().fail_second_part = true;
        for retry in [false, true] {
            let session = connect_s3(&profile, &server.creds())
                .await
                .unwrap()
                .with_upload_cache(tmp.path().join("parts"));
            if retry {
                let mut state = server._state.lock().unwrap();
                state.requests_log.clear();
                state.fail_second_part = false;
                if modified {
                    bytes[0] += 1;
                    std::fs::write(&path, &bytes).unwrap();
                }
            }
            let result = session
                .upload_from_file(
                    &path,
                    &remote,
                    0,
                    None,
                    Arc::new(TransferMetrics::new(0)),
                    None,
                    CancellationToken::new(),
                )
                .await;
            assert_eq!(result.is_ok(), retry, "{result:?}");
        }
        let state = server._state.lock().unwrap();
        let sent = state
            .requests_log
            .iter()
            .filter(|(m, t)| m == "PUT" && t.contains("partNumber"))
            .count();
        assert_eq!(sent, if modified { 2 } else { 1 });
        assert_eq!(
            state.buckets["test-bucket"][remote.file_name().unwrap()].data,
            bytes
        );
        assert!(state.multiparts.is_empty());
    }
}

#[tokio::test]
async fn vendor_presets_sign_local_requests_with_the_selected_region() {
    use proto_s3::S3Preset;
    for service in S3Preset::ALL {
        let server = MockS3Server::start(MockServerMode::ModernV4).await;
        let mut profile = server.profile(None);
        let mut options = service.options();
        server._state.lock().unwrap().expected_region = options.region.clone();
        // Only the mock transport changes. Real HTTPS bucket URLs are tested offline.
        options.use_tls = false;
        profile.s3 = Some(options);
        let session = connect_s3(&profile, &server.creds()).await.unwrap();
        assert_eq!(
            session.negotiated_info().sig_version,
            EffectiveSigVersion::V4
        );
        assert_eq!(session.negotiated_info().region, service.options().region);
        assert_eq!(session.list(&RemotePath::root()).await.unwrap().len(), 1);
    }
    let server = MockS3Server::start(MockServerMode::LegacyV2).await;
    let mut profile = server.profile(None);
    let mut options = S3Preset::Huawei.options();
    options.use_tls = false;
    profile.s3 = Some(options);
    let session = connect_s3(&profile, &server.creds()).await.unwrap();
    assert_eq!(
        session.negotiated_info().sig_version,
        EffectiveSigVersion::V2
    );
}

#[tokio::test]
async fn sync_handles_timestamp_precision_and_rejects_changed_etags() {
    use core_transfer::SyncAction;
    let (server, sess) = fixture("file").await;
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("file");
    let manager = TransferManager::new(1, None, Arc::new(NonInteractiveHandler::default()));
    let options = SyncOptions {
        direction: SyncDirection::Download,
        ..Default::default()
    };
    let update = |bytes: &[u8], timestamp: &str| {
        let mut object = build_mock_object(bytes.to_vec(), false);
        object.mtime_rfc3339 = timestamp.to_string();
        server
            ._state
            .lock()
            .unwrap()
            .buckets
            .get_mut("test-bucket")
            .unwrap()
            .insert("file".to_string(), object);
    };
    let root = RemotePath::root();
    // ListObjects can return sub-second precision while HEAD rounds to seconds.
    update(b"abc", "2024-01-01T00:00:00.123Z");
    let plan = plan_sync(&sess, dir.path(), &root, &options).await.unwrap();
    update(b"abc", "Mon, 01 Jan 2024 00:00:00 GMT");
    let report = execute_sync(
        &sess,
        &manager,
        &plan,
        &options,
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(report.downloaded, 1);
    assert_eq!(std::fs::read(&local).unwrap(), b"abc");

    // A pure timestamp change must not cause an endless loop of updates.
    update(b"abc", "2024-01-05T00:00:00Z");
    let plan = plan_sync(&sess, dir.path(), &root, &options).await.unwrap();
    assert_eq!(plan.actions, [SyncAction::Skip("file".into())]);

    // The new object has the same size and timestamp, but a different ETag.
    std::fs::remove_file(&local).unwrap();
    let plan = plan_sync(&sess, dir.path(), &root, &options).await.unwrap();
    update(b"xyz", "2024-01-05T00:00:00Z");
    let report = execute_sync(
        &sess,
        &manager,
        &plan,
        &options,
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(report.conflicts, [local.clone()]);
    assert!(!local.exists());
}
