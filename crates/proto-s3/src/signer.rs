use crate::config::S3Credentials;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Datelike, Utc, Weekday};
use hmac::{Hmac, Mac};
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type HmacSha256 = Hmac<Sha256>;
type HmacSha1 = Hmac<Sha1>;

pub const EMPTY_PAYLOAD_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

const SIGV2_SUBRESOURCES: &[&str] = &[
    "acl",
    "cors",
    "delete",
    "lifecycle",
    "location",
    "logging",
    "notification",
    "partNumber",
    "policy",
    "requestPayment",
    "response-cache-control",
    "response-content-disposition",
    "response-content-encoding",
    "response-content-language",
    "response-content-type",
    "response-expires",
    "restore",
    "tagging",
    "torrent",
    "uploadId",
    "uploads",
    "versionId",
    "versioning",
    "versions",
    "website",
];

/// AWS-compliant RFC 3986 URI encoding.
/// Unreserved bytes (`A-Za-z0-9-_.~`) are emitted verbatim; `/` is preserved when `!encode_slash`.
pub fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if is_unreserved || (b == b'/' && !encode_slash) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_upper((b >> 4) & 0xF));
            out.push(hex_upper(b & 0xF));
        }
    }
    out
}

#[inline]
fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn md5_base64(data: &[u8]) -> String {
    BASE64.encode(Md5::digest(data))
}

/// Builds an AWS SigV4 canonical query string (`uri_encode(..., true)`, sorted by `(encoded_key, encoded_val)`).
pub fn build_canonical_query(params: &[(String, String)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (uri_encode(k, true), uri_encode(v, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn normalize_header_value(v: &str) -> String {
    v.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn upsert_header(headers: &mut Vec<(String, String)>, name: &str, val: impl Into<String>) {
    let target = name.to_ascii_lowercase();
    let v = val.into();
    if let Some(existing) = headers
        .iter_mut()
        .find(|(k, _)| k.eq_ignore_ascii_case(&target))
    {
        *existing = (target, v);
    } else {
        headers.push((target, v));
    }
}

/// Signs an S3 HTTP request using AWS Signature Version 4 (HMAC-SHA256).
#[allow(clippy::too_many_arguments)]
pub fn sign_v4(
    method: &str,
    canonical_uri: &str,
    query_params: &[(String, String)],
    headers: &mut Vec<(String, String)>,
    payload_hash: &str,
    now: DateTime<Utc>,
    region: &str,
    creds: &S3Credentials,
) {
    let access_key = creds.access_key_id.as_deref().unwrap_or("");
    let secret_key = creds.secret_access_key.as_deref().unwrap_or("");

    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();

    upsert_header(headers, "x-amz-date", &amz_date);
    upsert_header(headers, "x-amz-content-sha256", payload_hash);
    if let Some(token) = creds.session_token.as_deref().filter(|s| !s.is_empty()) {
        upsert_header(headers, "x-amz-security-token", token);
    }

    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (k, v) in headers.iter() {
        grouped
            .entry(k.to_ascii_lowercase())
            .or_default()
            .push(normalize_header_value(v));
    }

    let mut canonical_headers = String::new();
    let mut signed_names = Vec::with_capacity(grouped.len());
    for (k, vals) in grouped {
        canonical_headers.push_str(&k);
        canonical_headers.push(':');
        canonical_headers.push_str(&vals.join(","));
        canonical_headers.push('\n');
        signed_names.push(k);
    }
    let signed_headers = signed_names.join(";");
    let canonical_query = build_canonical_query(query_params);

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method.to_ascii_uppercase(),
        canonical_uri,
        canonical_query,
        canonical_headers,
        signed_headers,
        payload_hash
    );

    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let hashed_req = sha256_hex(canonical_request.as_bytes());
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{hashed_req}");

    let signature = v4_signature(secret_key, &date_stamp, region, &string_to_sign);

    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    upsert_header(headers, "authorization", auth);
}

fn v4_signature(secret_key: &str, date_stamp: &str, region: &str, string_to_sign: &str) -> String {
    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()))
}

pub(crate) fn presign_get(
    host: &str,
    uri: &str,
    region: &str,
    creds: &S3Credentials,
    now: DateTime<Utc>,
    seconds: u32,
) -> String {
    let date = now.format("%Y%m%d").to_string();
    let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let scope = format!("{date}/{region}/s3/aws4_request");
    let key = creds.access_key_id.as_deref().unwrap_or_default();
    let mut params = vec![
        ("X-Amz-Algorithm".into(), "AWS4-HMAC-SHA256".into()),
        ("X-Amz-Credential".into(), format!("{key}/{scope}")),
        ("X-Amz-Date".into(), timestamp.clone()),
        ("X-Amz-Expires".into(), seconds.to_string()),
        ("X-Amz-SignedHeaders".into(), "host".into()),
    ];
    if let Some(token) = creds.session_token.as_ref().filter(|t| !t.is_empty()) {
        params.push(("X-Amz-Security-Token".into(), token.clone()));
    }
    let query = build_canonical_query(&params);
    let request = format!("GET\n{uri}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
    let digest = sha256_hex(request.as_bytes());
    let message = format!("AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{digest}");
    let signature = v4_signature(
        creds.secret_access_key.as_deref().unwrap_or_default(),
        &date,
        region,
        &message,
    );
    format!("{query}&X-Amz-Signature={signature}")
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key size");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Formats a UTC timestamp in strict English RFC 2822 form (`Tue, 27 Mar 2007 19:36:42 +0000`).
pub fn format_rfc2822_gmt(dt: DateTime<Utc>) -> String {
    let wd = match dt.weekday() {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    };
    let month = match dt.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "Jan",
    };
    format!(
        "{wd}, {:02} {month} {:04} {:02}:{:02}:{:02} +0000",
        dt.format("%d"),
        dt.format("%Y"),
        dt.format("%H"),
        dt.format("%M"),
        dt.format("%S")
    )
}

/// Signs an S3 HTTP request using legacy AWS Signature Version 2 (HMAC-SHA1).
pub fn sign_v2(
    method: &str,
    virtual_host_bucket: Option<&str>,
    canonical_uri: &str,
    query_params: &[(String, String)],
    headers: &mut Vec<(String, String)>,
    now: DateTime<Utc>,
    creds: &S3Credentials,
) {
    let access_key = creds.access_key_id.as_deref().unwrap_or("");
    let secret_key = creds.secret_access_key.as_deref().unwrap_or("");

    let date_str = format_rfc2822_gmt(now);
    upsert_header(headers, "date", &date_str);
    if let Some(token) = creds.session_token.as_deref().filter(|s| !s.is_empty()) {
        upsert_header(headers, "x-amz-security-token", token);
    }

    let mut content_md5 = String::new();
    let mut content_type = String::new();
    let mut amz_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for (k, v) in headers.iter() {
        let kl = k.to_ascii_lowercase();
        if kl == "content-md5" {
            content_md5 = v.trim().to_string();
        } else if kl == "content-type" {
            content_type = v.trim().to_string();
        } else if kl.starts_with("x-amz-") {
            amz_headers
                .entry(kl)
                .or_default()
                .push(normalize_header_value(v));
        }
    }

    let mut canonical_amz_headers = String::new();
    for (k, vals) in amz_headers {
        canonical_amz_headers.push_str(&k);
        canonical_amz_headers.push(':');
        canonical_amz_headers.push_str(&vals.join(","));
        canonical_amz_headers.push('\n');
    }

    let mut canonical_resource = match virtual_host_bucket {
        Some(bucket) => {
            if canonical_uri.starts_with('/') {
                format!("/{bucket}{canonical_uri}")
            } else {
                format!("/{bucket}/{canonical_uri}")
            }
        }
        None => canonical_uri.to_string(),
    };

    let mut subresources: Vec<(&str, &str)> = query_params
        .iter()
        .filter_map(|(k, v)| {
            SIGV2_SUBRESOURCES
                .contains(&k.as_str())
                .then_some((k.as_str(), v.as_str()))
        })
        .collect();
    subresources.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(b.1)));

    if !subresources.is_empty() {
        canonical_resource.push('?');
        for (idx, (k, v)) in subresources.iter().enumerate() {
            if idx > 0 {
                canonical_resource.push('&');
            }
            canonical_resource.push_str(k);
            if !v.is_empty() {
                canonical_resource.push('=');
                canonical_resource.push_str(v);
            }
        }
    }

    let string_to_sign = format!(
        "{}\n{}\n{}\n{}\n{}{}",
        method.to_ascii_uppercase(),
        content_md5,
        content_type,
        date_str,
        canonical_amz_headers,
        canonical_resource
    );

    let mut mac = HmacSha1::new_from_slice(secret_key.as_bytes()).expect("HMAC accepts any key");
    mac.update(string_to_sign.as_bytes());
    let sig = BASE64.encode(mac.finalize().into_bytes());

    upsert_header(headers, "authorization", format!("AWS {access_key}:{sig}"));
}

/// Computes the expected SigV2 signature for a given request (shared with mock-server tests).
pub fn expected_v2_signature(
    method: &str,
    virtual_host_bucket: Option<&str>,
    canonical_uri: &str,
    query_params: &[(String, String)],
    headers: &[(String, String)],
    date_header: &str,
    secret_key: &str,
) -> String {
    let mut content_md5 = String::new();
    let mut content_type = String::new();
    let mut amz_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for (k, v) in headers {
        let kl = k.to_ascii_lowercase();
        if kl == "content-md5" {
            content_md5 = v.trim().to_string();
        } else if kl == "content-type" {
            content_type = v.trim().to_string();
        } else if kl.starts_with("x-amz-") {
            amz_headers
                .entry(kl)
                .or_default()
                .push(normalize_header_value(v));
        }
    }

    let mut canonical_amz_headers = String::new();
    for (k, vals) in amz_headers {
        canonical_amz_headers.push_str(&k);
        canonical_amz_headers.push(':');
        canonical_amz_headers.push_str(&vals.join(","));
        canonical_amz_headers.push('\n');
    }

    let mut canonical_resource = match virtual_host_bucket {
        Some(bucket) => {
            if canonical_uri.starts_with('/') {
                format!("/{bucket}{canonical_uri}")
            } else {
                format!("/{bucket}/{canonical_uri}")
            }
        }
        None => canonical_uri.to_string(),
    };

    let mut subresources: Vec<(&str, &str)> = query_params
        .iter()
        .filter_map(|(k, v)| {
            SIGV2_SUBRESOURCES
                .contains(&k.as_str())
                .then_some((k.as_str(), v.as_str()))
        })
        .collect();
    subresources.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(b.1)));

    if !subresources.is_empty() {
        canonical_resource.push('?');
        for (idx, (k, v)) in subresources.iter().enumerate() {
            if idx > 0 {
                canonical_resource.push('&');
            }
            canonical_resource.push_str(k);
            if !v.is_empty() {
                canonical_resource.push('=');
                canonical_resource.push_str(v);
            }
        }
    }

    let string_to_sign = format!(
        "{}\n{}\n{}\n{}\n{}{}",
        method.to_ascii_uppercase(),
        content_md5,
        content_type,
        date_header,
        canonical_amz_headers,
        canonical_resource
    );

    let mut mac = HmacSha1::new_from_slice(secret_key.as_bytes()).expect("HMAC accepts any key");
    mac.update(string_to_sign.as_bytes());
    BASE64.encode(mac.finalize().into_bytes())
}

/// Verifies an incoming SigV4 signature against `secret_key` (also shared with mock-server tests).
pub fn expected_v4_signature(
    method: &str,
    canonical_uri: &str,
    query_params: &[(String, String)],
    headers: &[(String, String)],
    signed_headers: &[&str],
    payload_hash: &str,
    amz_date: &str,
    region: &str,
    secret_key: &str,
) -> String {
    let mut header_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (k, v) in headers {
        header_map
            .entry(k.to_ascii_lowercase())
            .or_default()
            .push(normalize_header_value(v));
    }

    let mut canonical_headers = String::new();
    for sh in signed_headers {
        let key = sh.to_ascii_lowercase();
        let vals = header_map
            .get(&key)
            .map(|v| v.join(","))
            .unwrap_or_default();
        canonical_headers.push_str(&key);
        canonical_headers.push(':');
        canonical_headers.push_str(&vals);
        canonical_headers.push('\n');
    }

    let signed_headers_str = signed_headers.join(";");
    let canonical_query = build_canonical_query(query_params);
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method.to_ascii_uppercase(),
        canonical_uri,
        canonical_query,
        canonical_headers,
        signed_headers_str,
        payload_hash
    );

    let date_stamp = &amz_date[..8.min(amz_date.len())];
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let hashed_req = sha256_hex(canonical_request.as_bytes());
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{hashed_req}");

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn test_creds() -> S3Credentials {
        S3Credentials {
            access_key_id: Some("AKIAIOSFODNN7EXAMPLE".into()),
            secret_access_key: Some("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into()),
            session_token: None,
        }
    }

    #[test]
    fn aws_presigned_download_vector_and_temporary_token() {
        // AWS S3 query-string authentication example, 2013-05-24.
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let mut creds = test_creds();
        let sign = |creds: &S3Credentials| {
            presign_get(
                "examplebucket.s3.amazonaws.com",
                "/test.txt",
                "us-east-1",
                creds,
                now,
                86400,
            )
        };
        let query = sign(&creds);
        assert!(query.ends_with(
            "X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        ));
        creds.session_token = Some("a+/=".into());
        let temporary = sign(&creds);
        assert!(temporary.contains("X-Amz-Security-Token=a%2B%2F%3D"));
        assert_ne!(
            temporary.split("Signature=").last(),
            query.split("Signature=").last()
        );
    }

    #[test]
    fn rfc3986_encoding_handles_specials_and_utf8() {
        assert_eq!(uri_encode("a b+c(1).txt", false), "a%20b%2Bc%281%29.txt");
        assert_eq!(
            uri_encode("/dir/a+b/报告.txt", false),
            "/dir/a%2Bb/%E6%8A%A5%E5%91%8A.txt"
        );
        assert_eq!(uri_encode("a/b", true), "a%2Fb");
    }

    #[test]
    fn aws_sigv4_get_object_vector() {
        // Official AWS S3 SigV4 docs example: GET Object
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let mut headers = vec![
            ("host".into(), "examplebucket.s3.amazonaws.com".into()),
            ("range".into(), "bytes=0-9".into()),
        ];
        sign_v4(
            "GET",
            "/test.txt",
            &[],
            &mut headers,
            EMPTY_PAYLOAD_SHA256,
            now,
            "us-east-1",
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn aws_sigv4_get_bucket_lifecycle_vector() {
        // Official AWS S3 SigV4 docs example: GetBucketLifecycle (?lifecycle=)
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let mut headers = vec![("host".into(), "examplebucket.s3.amazonaws.com".into())];
        let query = vec![("lifecycle".into(), String::new())];
        sign_v4(
            "GET",
            "/",
            &query,
            &mut headers,
            EMPTY_PAYLOAD_SHA256,
            now,
            "us-east-1",
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"
        );
    }

    #[test]
    fn aws_sigv4_put_object_vector() {
        // Official AWS S3 SigV4 docs example: PUT Object
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let payload_hash = sha256_hex(b"Welcome to Amazon S3.");
        let mut headers = vec![
            ("host".into(), "examplebucket.s3.amazonaws.com".into()),
            ("date".into(), "Fri, 24 May 2013 00:00:00 GMT".into()),
            ("x-amz-storage-class".into(), "REDUCED_REDUNDANCY".into()),
        ];
        let canonical_uri = uri_encode("/test$file.text", false);
        sign_v4(
            "PUT",
            &canonical_uri,
            &[],
            &mut headers,
            &payload_hash,
            now,
            "us-east-1",
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class, Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
        );
    }

    #[test]
    fn aws_sigv2_object_get_vector() {
        // Official AWS S3 REST Auth SigV2 docs example: Object GET
        let now = Utc.with_ymd_and_hms(2007, 3, 27, 19, 36, 42).unwrap();
        let mut headers = vec![("host".into(), "johnsmith.s3.amazonaws.com".into())];
        sign_v2(
            "GET",
            Some("johnsmith"),
            "/photos/puppy.jpg",
            &[],
            &mut headers,
            now,
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            auth,
            "AWS AKIAIOSFODNN7EXAMPLE:bWq2s1WEIj+Ydj0vQ697zp+IXMU="
        );
    }

    #[test]
    fn aws_sigv2_object_put_vector() {
        // Official AWS S3 REST Auth SigV2 docs example: Object PUT with Content-Type
        let now = Utc.with_ymd_and_hms(2007, 3, 27, 21, 15, 45).unwrap();
        let mut headers = vec![
            ("host".into(), "johnsmith.s3.amazonaws.com".into()),
            ("content-type".into(), "image/jpeg".into()),
        ];
        sign_v2(
            "PUT",
            Some("johnsmith"),
            "/photos/puppy.jpg",
            &[],
            &mut headers,
            now,
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            auth,
            "AWS AKIAIOSFODNN7EXAMPLE:MyyxeRY7whkBe+bq8fHCL/2kKUg="
        );
    }

    #[test]
    fn aws_sigv2_list_ignores_non_subresources() {
        // Official AWS S3 REST Auth SigV2 docs example: List (?prefix=photos&max-keys=50&marker=puppy)
        let now = Utc.with_ymd_and_hms(2007, 3, 27, 19, 42, 41).unwrap();
        let mut headers = vec![("host".into(), "johnsmith.s3.amazonaws.com".into())];
        let query = vec![
            ("prefix".into(), "photos".into()),
            ("max-keys".into(), "50".into()),
            ("marker".into(), "puppy".into()),
        ];
        sign_v2(
            "GET",
            Some("johnsmith"),
            "/",
            &query,
            &mut headers,
            now,
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            auth,
            "AWS AKIAIOSFODNN7EXAMPLE:htDYFYduRNen8P9ZfE/s9SuKy0U="
        );
    }

    #[test]
    fn aws_sigv2_subresource_acl_and_amz_headers_vector() {
        let now = Utc.with_ymd_and_hms(2007, 3, 27, 19, 44, 46).unwrap();
        let mut headers = vec![
            ("host".into(), "johnsmith.s3.amazonaws.com".into()),
            ("content-md5".into(), "1B2M2Y8AsgTpgAmY7PhCfg==".into()),
            ("x-amz-meta-author".into(), "Alice".into()),
        ];
        let query = vec![
            ("acl".into(), String::new()),
            ("prefix".into(), "ignored".into()),
        ];
        sign_v2(
            "PUT",
            Some("johnsmith"),
            "/",
            &query,
            &mut headers,
            now,
            &test_creds(),
        );
        let auth = headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .unwrap()
            .1
            .clone();
        let date_hdr = headers.iter().find(|(k, _)| k == "date").unwrap().1.clone();
        assert_eq!(date_hdr, "Tue, 27 Mar 2007 19:44:46 +0000");
        let expected_sig = expected_v2_signature(
            "PUT",
            Some("johnsmith"),
            "/",
            &query,
            &headers,
            &date_hdr,
            test_creds().secret_access_key.as_deref().unwrap(),
        );
        assert_eq!(auth, format!("AWS AKIAIOSFODNN7EXAMPLE:{expected_sig}"));
    }
}
