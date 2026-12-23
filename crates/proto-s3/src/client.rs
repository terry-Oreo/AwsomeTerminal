pub mod properties;
use crate::config::{ResolvedS3Config, is_dns_compatible_bucket};
use crate::signer::{EMPTY_PAYLOAD_SHA256, md5_base64, sha256_hex, sign_v2, sign_v4, uri_encode};
use crate::xml::{
    BucketInfo, ListObjectsPage, S3ErrorBody, build_complete_multipart_xml,
    build_create_bucket_xml, build_delete_objects_xml, check_xml_embedded_error,
    parse_delete_objects_errors_xml, parse_error_xml, parse_initiate_multipart_xml,
    parse_list_buckets_xml, parse_list_objects_xml, parse_s3_timestamp,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use core_model::{CoreError, CoreResult, S3AddressingStyle, S3ListApiVersion, S3SignatureVersion};
use core_proto::{RateLimiter, TransferMetrics};
use futures::stream::{FuturesUnordered, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Response, StatusCode, Url, redirect};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveSigVersion {
    V4,
    V2,
    Anonymous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveAddressing {
    Path,
    VirtualHosted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveListApi {
    V2,
    V1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NegotiatedProtocolInfo {
    pub region: String,
    pub sig_version: EffectiveSigVersion,
    pub addressing: EffectiveAddressing,
    pub list_api: EffectiveListApi,
    pub supports_batch_delete: bool,
    pub supports_multipart: bool,
}

#[derive(Debug, Clone)]
struct NegotiatedState {
    region: String,
    sig_version: EffectiveSigVersion,
    sig_confirmed: bool,
    addressing: EffectiveAddressing,
    list_api: EffectiveListApi,
    supports_batch_delete: bool,
    supports_multipart: bool,
    endpoint_override: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ListCursor {
    V2Token(String),
    V1Marker(String),
}

#[derive(Debug, Clone)]
pub struct ObjectHead {
    pub size: u64,
    pub last_modified: Option<DateTime<Utc>>,
    pub etag: Option<String>,
    pub checksum_sha256_b64: Option<String>,
    pub checksum_sha1_b64: Option<String>,
}

enum Payload<'a> {
    Empty,
    Bytes(Bytes),
    File {
        path: &'a Path,
        sha256: String,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    },
}

pub struct S3Client {
    http: reqwest::Client,
    pub cfg: ResolvedS3Config,
    state: RwLock<NegotiatedState>,
}

impl S3Client {
    pub fn new(cfg: ResolvedS3Config) -> CoreResult<Self> {
        let http = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(cfg.connect_timeout_secs))
            .danger_accept_invalid_certs(cfg.allow_invalid_certs)
            .build()
            .map_err(|e| CoreError::Config(format!("failed to build HTTP client: {e}")))?;

        let sig_version = match cfg.signature_version {
            S3SignatureVersion::Auto | S3SignatureVersion::V4 => EffectiveSigVersion::V4,
            S3SignatureVersion::V2 => EffectiveSigVersion::V2,
            S3SignatureVersion::Anonymous => EffectiveSigVersion::Anonymous,
        };

        let addressing = match cfg.addressing_style {
            S3AddressingStyle::Path => EffectiveAddressing::Path,
            S3AddressingStyle::VirtualHosted => EffectiveAddressing::VirtualHosted,
            S3AddressingStyle::Auto => {
                let is_aws = cfg
                    .endpoint_host
                    .to_ascii_lowercase()
                    .ends_with(".amazonaws.com");
                if is_aws {
                    EffectiveAddressing::VirtualHosted
                } else {
                    EffectiveAddressing::Path
                }
            }
        };

        let list_api = match cfg.list_api_version {
            S3ListApiVersion::Auto | S3ListApiVersion::V2 => EffectiveListApi::V2,
            S3ListApiVersion::V1 => EffectiveListApi::V1,
        };

        let state = NegotiatedState {
            region: cfg.region.clone(),
            sig_version,
            sig_confirmed: matches!(
                cfg.signature_version,
                S3SignatureVersion::V4 | S3SignatureVersion::V2 | S3SignatureVersion::Anonymous
            ),
            addressing,
            list_api,
            supports_batch_delete: true,
            supports_multipart: true,
            endpoint_override: None,
        };

        Ok(Self {
            http,
            cfg,
            state: RwLock::new(state),
        })
    }

    pub fn negotiated_info(&self) -> NegotiatedProtocolInfo {
        let st = self.state.read().expect("state lock");
        NegotiatedProtocolInfo {
            region: st.region.clone(),
            sig_version: st.sig_version,
            addressing: st.addressing,
            list_api: st.list_api,
            supports_batch_delete: st.supports_batch_delete,
            supports_multipart: st.supports_multipart,
        }
    }

    pub(crate) fn download_link(
        &self,
        bucket: &str,
        key: &str,
        seconds: u32,
    ) -> CoreResult<String> {
        let st = self.state.read().expect("state lock");
        if st.sig_version != EffectiveSigVersion::V4 || !self.cfg.credentials.is_present() {
            return Err(CoreError::Unsupported(
                "S3 SigV4 credentials required".into(),
            ));
        }
        if !(1..=604800).contains(&seconds) {
            return Err(CoreError::Config("expiry must be 1–604800 seconds".into()));
        }
        let (url, host, uri, _) =
            self.build_request_url_and_host(&st, Some(bucket), Some(key), &[])?;
        let query = crate::signer::presign_get(
            &host,
            &uri,
            &st.region,
            &self.cfg.credentials,
            Utc::now(),
            seconds,
        );
        Ok(format!("{url}?{query}"))
    }

    fn build_request_url_and_host(
        &self,
        st: &NegotiatedState,
        bucket: Option<&str>,
        key: Option<&str>,
        query: &[(String, String)],
    ) -> CoreResult<(Url, String, String, Option<String>)> {
        let base_host = st
            .endpoint_override
            .as_deref()
            .unwrap_or(&self.cfg.endpoint_host);

        let is_ip_host = base_host.parse::<std::net::IpAddr>().is_ok()
            || (base_host.starts_with('[') && base_host.ends_with(']'));
        let use_virtual_host = !is_ip_host
            && st.addressing == EffectiveAddressing::VirtualHosted
            && bucket.is_some_and(|b| is_dns_compatible_bucket(b, self.cfg.use_tls));

        let host_authority = match (use_virtual_host, bucket) {
            (true, Some(b)) => format!("{b}.{base_host}"),
            _ => base_host.to_string(),
        };

        let default_port = if self.cfg.use_tls { 443 } else { 80 };
        let host_header = if self.cfg.port == default_port {
            host_authority
        } else {
            format!("{host_authority}:{}", self.cfg.port)
        };

        let key_clean = key.map(|k| k.trim_start_matches('/')).unwrap_or("");
        let canonical_uri = match (bucket, use_virtual_host) {
            (None, _) => "/".to_string(),
            (Some(_), true) => {
                if key_clean.is_empty() {
                    "/".to_string()
                } else {
                    format!("/{}", uri_encode(key_clean, false))
                }
            }
            (Some(b), false) => {
                if key_clean.is_empty() {
                    format!("/{}", uri_encode(b, true))
                } else {
                    format!("/{}/{}", uri_encode(b, true), uri_encode(key_clean, false))
                }
            }
        };

        let scheme = if self.cfg.use_tls { "https" } else { "http" };
        let query_str = crate::signer::build_canonical_query(query);
        let full_url = if query_str.is_empty() {
            format!("{scheme}://{host_header}{canonical_uri}")
        } else {
            format!("{scheme}://{host_header}{canonical_uri}?{query_str}")
        };

        let url = Url::parse(&full_url).map_err(|e| {
            CoreError::InvalidPath(format!("invalid S3 request URL '{full_url}': {e}"))
        })?;

        let vhost_bucket = (use_virtual_host).then(|| bucket.unwrap().to_string());
        Ok((url, host_header, canonical_uri, vhost_bucket))
    }

    async fn send_raw(
        &self,
        method: Method,
        bucket: Option<&str>,
        key: Option<&str>,
        query: &[(String, String)],
        extra_headers: &[(String, String)],
        body: Payload<'_>,
    ) -> CoreResult<Response> {
        let payload_hash = match &body {
            Payload::Empty => EMPTY_PAYLOAD_SHA256.to_owned(),
            Payload::Bytes(b) => sha256_hex(b),
            Payload::File { sha256, .. } => sha256.clone(),
        };
        let mut last_err: Option<CoreError> = None;

        for _attempt in 0..4 {
            let st = self.state.read().expect("state lock").clone();
            let (url, host_header, canonical_uri, vhost_bucket) =
                self.build_request_url_and_host(&st, bucket, key, query)?;

            let mut hdrs = Vec::with_capacity(extra_headers.len() + 6);
            hdrs.push(("host".to_string(), host_header));
            for (k, v) in extra_headers {
                hdrs.push((k.to_ascii_lowercase(), v.clone()));
            }

            let now = Utc::now();
            match st.sig_version {
                EffectiveSigVersion::V4 => {
                    sign_v4(
                        method.as_str(),
                        &canonical_uri,
                        query,
                        &mut hdrs,
                        &payload_hash,
                        now,
                        &st.region,
                        &self.cfg.credentials,
                    );
                }
                EffectiveSigVersion::V2 => {
                    sign_v2(
                        method.as_str(),
                        vhost_bucket.as_deref(),
                        &canonical_uri,
                        query,
                        &mut hdrs,
                        now,
                        &self.cfg.credentials,
                    );
                }
                EffectiveSigVersion::Anonymous => {}
            }

            let mut header_map = HeaderMap::new();
            for (k, v) in &hdrs {
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(v),
                ) {
                    header_map.insert(name, val);
                }
            }

            let mut req = self.http.request(method.clone(), url).headers(header_map);
            match &body {
                Payload::Empty => {}
                Payload::Bytes(b) => req = req.body(b.clone()),
                Payload::File {
                    path,
                    metrics,
                    limiter,
                    cancel,
                    ..
                } => {
                    // Negotiation retries need a fresh stream starting at byte zero.
                    let file = tokio::fs::File::open(path).await?;
                    metrics.set_bytes_transferred(0);
                    let (metrics, limiter, cancel) =
                        (metrics.clone(), limiter.clone(), cancel.clone());
                    let stream = ReaderStream::with_capacity(file, 64 * 1024).then(move |chunk| {
                        let (metrics, limiter, cancel) =
                            (metrics.clone(), limiter.clone(), cancel.clone());
                        async move {
                            let chunk = chunk?;
                            metrics.wait_ready(&cancel).await?;
                            if let Some(lim) = limiter {
                                lim.acquire(chunk.len(), &cancel).await?;
                            }
                            metrics.add_bytes(chunk.len() as u64);
                            Ok::<Bytes, CoreError>(chunk)
                        }
                    });
                    req = req.body(reqwest::Body::wrap_stream(stream));
                }
            }

            let resp = req.send().await.map_err(map_reqwest_error)?;
            let status = resp.status();

            if status.is_success() {
                if !st.sig_confirmed && st.sig_version != EffectiveSigVersion::Anonymous {
                    let mut w = self.state.write().expect("state lock");
                    w.sig_confirmed = true;
                }
                return Ok(resp);
            }

            let resp_headers = resp.headers().clone();
            let err_bytes = resp.bytes().await.unwrap_or_default();
            let err_xml = parse_error_xml(&err_bytes);

            if self.try_negotiate_retry(status, &resp_headers, err_xml.as_ref(), bucket, &st) {
                continue;
            }

            let mapped = map_s3_http_error(status, err_xml, &err_bytes);
            last_err = Some(mapped);
            break;
        }

        Err(last_err.unwrap_or_else(|| CoreError::Protocol("S3 request failed".into())))
    }

    fn try_negotiate_retry(
        &self,
        status: StatusCode,
        resp_headers: &HeaderMap,
        err_xml: Option<&S3ErrorBody>,
        bucket: Option<&str>,
        st: &NegotiatedState,
    ) -> bool {
        let header_region = resp_headers
            .get("x-amz-bucket-region")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let xml_region = err_xml
            .and_then(|e| e.region.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let code = err_xml.map(|e| e.code.as_str()).unwrap_or("");

        // 1. Region / Endpoint redirects (301/307/308 or 400 region mismatch)
        let is_redirect_status = matches!(
            status,
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        );
        let is_region_error = matches!(
            code,
            "AuthorizationHeaderMalformed"
                | "PermanentRedirect"
                | "IllegalLocationConstraintException"
        ) || (header_region.as_deref().is_some_and(|r| r != st.region)
            && matches!(status, StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN));

        if is_redirect_status || is_region_error {
            let mut changed = false;
            let mut w = self.state.write().expect("state lock");
            if let Some(new_reg) = xml_region.or(header_region) {
                if new_reg != w.region {
                    debug!("S3 region auto-adjusted: {} -> {}", w.region, new_reg);
                    w.region = new_reg;
                    changed = true;
                }
            }

            if let Some(ep) = err_xml.and_then(|e| e.endpoint.as_deref()) {
                let ep_host = ep.split(':').next().unwrap_or(ep).trim();
                if !ep_host.is_empty() {
                    if let Some(b) = bucket {
                        let prefix = format!("{b}.");
                        if let Some(stripped) = ep_host.strip_prefix(&prefix) {
                            if self.cfg.addressing_style == S3AddressingStyle::Auto {
                                w.addressing = EffectiveAddressing::VirtualHosted;
                            }
                            if stripped
                                != w.endpoint_override
                                    .as_deref()
                                    .unwrap_or(&self.cfg.endpoint_host)
                            {
                                w.endpoint_override = Some(stripped.to_string());
                                changed = true;
                            }
                        } else if ep_host
                            != w.endpoint_override
                                .as_deref()
                                .unwrap_or(&self.cfg.endpoint_host)
                        {
                            w.endpoint_override = Some(ep_host.to_string());
                            changed = true;
                        }
                    }
                }
            } else if let Some(loc) = resp_headers.get("location").and_then(|v| v.to_str().ok()) {
                if let Ok(loc_url) = Url::parse(loc) {
                    if let Some(host) = loc_url.host_str() {
                        if let Some(b) = bucket {
                            let prefix = format!("{b}.");
                            if let Some(stripped) = host.strip_prefix(&prefix) {
                                if self.cfg.addressing_style == S3AddressingStyle::Auto {
                                    w.addressing = EffectiveAddressing::VirtualHosted;
                                }
                                if stripped
                                    != w.endpoint_override
                                        .as_deref()
                                        .unwrap_or(&self.cfg.endpoint_host)
                                {
                                    w.endpoint_override = Some(stripped.to_string());
                                    changed = true;
                                }
                            } else if host
                                != w.endpoint_override
                                    .as_deref()
                                    .unwrap_or(&self.cfg.endpoint_host)
                            {
                                w.endpoint_override = Some(host.to_string());
                                changed = true;
                            }
                        }
                    }
                }
            }

            if changed {
                return true;
            }
        }

        // 2. Addressing style rejection (Path-style forbidden on newer buckets)
        if code == "SecondLevelDomainForbidden"
            && self.cfg.addressing_style == S3AddressingStyle::Auto
            && st.addressing == EffectiveAddressing::Path
        {
            let mut w = self.state.write().expect("state lock");
            w.addressing = EffectiveAddressing::VirtualHosted;
            debug!("S3 addressing switched from Path to VirtualHosted");
            return true;
        }

        // 3. Automatic SigV4 -> SigV2 fallback for legacy S3 servers/appliances
        if self.cfg.signature_version == S3SignatureVersion::Auto
            && st.sig_version == EffectiveSigVersion::V4
            && !st.sig_confirmed
            && self.cfg.credentials.is_present()
            && matches!(
                status,
                StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN | StatusCode::NOT_IMPLEMENTED
            )
        {
            let should_fallback = matches!(
                code,
                "InvalidRequest"
                    | "NotImplemented"
                    | "UnsupportedAuthorizationType"
                    | "SignatureDoesNotMatch"
                    | "InvalidArgument"
                    | "AccessDenied"
                    | "XAmzContentSHA256Mismatch"
            ) || (err_xml.is_none()
                && matches!(
                    status,
                    StatusCode::BAD_REQUEST | StatusCode::NOT_IMPLEMENTED
                ));
            if should_fallback {
                let mut w = self.state.write().expect("state lock");
                w.sig_version = EffectiveSigVersion::V2;
                warn!(
                    "SigV4 rejected ({status} {code}), falling back to legacy S3 SigV2 HMAC-SHA1"
                );
                return true;
            }
        }

        false
    }

    pub async fn list_buckets(&self) -> CoreResult<Vec<BucketInfo>> {
        let resp = self
            .send_raw(Method::GET, None, None, &[], &[], Payload::Empty)
            .await?;
        let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
        parse_list_buckets_xml(&bytes)
    }

    pub async fn head_bucket(&self, bucket: &str) -> CoreResult<()> {
        match self
            .send_raw(Method::HEAD, Some(bucket), None, &[], &[], Payload::Empty)
            .await
        {
            Ok(_) => Ok(()),
            Err(CoreError::Unsupported(_)) => {
                // Legacy appliances returning 405/501 for HEAD /{bucket}: probe with 1-key list
                self.list_objects_page(bucket, "", None, 1, None).await?;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    pub async fn create_bucket(&self, bucket: &str) -> CoreResult<()> {
        let region = self.state.read().expect("state lock").region.clone();
        let body = build_create_bucket_xml(&region).map(Bytes::from);
        let headers = if body.is_some() {
            vec![("content-type".to_string(), "application/xml".to_string())]
        } else {
            Vec::new()
        };
        self.send_raw(
            Method::PUT,
            Some(bucket),
            None,
            &[],
            &headers,
            body.map_or(Payload::Empty, Payload::Bytes),
        )
        .await?;
        Ok(())
    }

    pub async fn delete_bucket(&self, bucket: &str) -> CoreResult<()> {
        self.send_raw(Method::DELETE, Some(bucket), None, &[], &[], Payload::Empty)
            .await?;
        Ok(())
    }

    pub async fn list_objects_page(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        max_keys: usize,
        cursor: Option<&ListCursor>,
    ) -> CoreResult<(ListObjectsPage, Option<ListCursor>)> {
        let initial_api = match cursor {
            Some(ListCursor::V2Token(_)) => EffectiveListApi::V2,
            Some(ListCursor::V1Marker(_)) => EffectiveListApi::V1,
            None => self.state.read().expect("state lock").list_api,
        };

        if initial_api == EffectiveListApi::V2 {
            let mut query = vec![
                ("list-type".to_string(), "2".to_string()),
                ("max-keys".to_string(), max_keys.to_string()),
                ("encoding-type".to_string(), "url".to_string()),
            ];
            if !prefix.is_empty() {
                query.push(("prefix".to_string(), prefix.to_string()));
            }
            if let Some(d) = delimiter {
                query.push(("delimiter".to_string(), d.to_string()));
            }
            if let Some(ListCursor::V2Token(tok)) = cursor {
                query.push(("continuation-token".to_string(), tok.clone()));
            }

            match self
                .send_raw(Method::GET, Some(bucket), None, &query, &[], Payload::Empty)
                .await
            {
                Ok(resp) => {
                    let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
                    let page = parse_list_objects_xml(&bytes)?;
                    if !page.is_truncated {
                        return Ok((page, None));
                    }
                    if let Some(tok) = page.next_continuation_token.clone() {
                        return Ok((page, Some(ListCursor::V2Token(tok))));
                    }
                    // Silent V1 quirk: server ignored list-type=2 and responded with V1 XML!
                    if self.cfg.list_api_version == S3ListApiVersion::Auto {
                        let mut w = self.state.write().expect("state lock");
                        w.list_api = EffectiveListApi::V1;
                        debug!(
                            "Server returned ListObjectsV1 payload for list-type=2; latching to V1"
                        );
                    }
                    let next = compute_v1_next_marker(&page).map(ListCursor::V1Marker);
                    return Ok((page, next));
                }
                Err(err)
                    if self.cfg.list_api_version == S3ListApiVersion::Auto
                        && matches!(err, CoreError::Unsupported(_) | CoreError::Protocol(_)) =>
                {
                    {
                        let mut w = self.state.write().expect("state lock");
                        w.list_api = EffectiveListApi::V1;
                    }
                    warn!("ListObjectsV2 unsupported ({err}); falling back to ListObjectsV1");
                }
                Err(err) => return Err(err),
            }
        }

        // ListObjectsV1 path
        let mut query = vec![
            ("max-keys".to_string(), max_keys.to_string()),
            ("encoding-type".to_string(), "url".to_string()),
        ];
        if !prefix.is_empty() {
            query.push(("prefix".to_string(), prefix.to_string()));
        }
        if let Some(d) = delimiter {
            query.push(("delimiter".to_string(), d.to_string()));
        }
        if let Some(ListCursor::V1Marker(m)) = cursor {
            query.push(("marker".to_string(), m.clone()));
        }

        let resp = self
            .send_raw(Method::GET, Some(bucket), None, &query, &[], Payload::Empty)
            .await?;
        let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
        let page = parse_list_objects_xml(&bytes)?;
        let next = if page.is_truncated {
            compute_v1_next_marker(&page).map(ListCursor::V1Marker)
        } else {
            None
        };
        Ok((page, next))
    }

    pub async fn head_object(
        &self,
        bucket: &str,
        key: &str,
        request_checksum: bool,
    ) -> CoreResult<ObjectHead> {
        let headers = if request_checksum {
            vec![("x-amz-checksum-mode".to_string(), "ENABLED".to_string())]
        } else {
            Vec::new()
        };

        let resp = match self
            .send_raw(
                Method::HEAD,
                Some(bucket),
                Some(key),
                &[],
                &headers,
                Payload::Empty,
            )
            .await
        {
            Ok(r) => r,
            Err(CoreError::Protocol(_)) if request_checksum => {
                self.send_raw(
                    Method::HEAD,
                    Some(bucket),
                    Some(key),
                    &[],
                    &[],
                    Payload::Empty,
                )
                .await?
            }
            Err(e) => return Err(e),
        };

        let h = resp.headers();
        let size = h
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let last_modified = h
            .get("last-modified")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_s3_timestamp);
        let etag = h
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty());
        let checksum_sha256_b64 = h
            .get("x-amz-checksum-sha256")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let checksum_sha1_b64 = h
            .get("x-amz-checksum-sha1")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        Ok(ObjectHead {
            size,
            last_modified,
            etag,
            checksum_sha256_b64,
            checksum_sha1_b64,
        })
    }

    pub async fn get_object_response(
        &self,
        bucket: &str,
        key: &str,
        range: Option<(u64, Option<u64>)>,
    ) -> CoreResult<Response> {
        self.get_object_at(bucket, key, range, None).await
    }

    pub(crate) async fn get_object_at(
        &self,
        bucket: &str,
        key: &str,
        range: Option<(u64, Option<u64>)>,
        etag: Option<&str>,
    ) -> CoreResult<Response> {
        let mut headers = Vec::new();
        if let Some(expected) = etag {
            headers.push(("if-match".to_string(), format!("\"{expected}\"")));
        }
        if let Some((start, end_opt)) = range {
            let val = match end_opt {
                Some(end) => format!("bytes={start}-{end}"),
                None => format!("bytes={start}-"),
            };
            headers.push(("range".to_string(), val));
        }
        let response = self
            .send_raw(
                Method::GET,
                Some(bucket),
                Some(key),
                &[],
                &headers,
                Payload::Empty,
            )
            .await?;
        // Some compatible servers ignore conditional requests. Check before
        // any bytes reach the prefix comparison or the output file.
        if let Some(expected) = etag {
            let actual = response
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().trim_matches('"'));
            if actual != Some(expected) {
                return Err(CoreError::Protocol(
                    "S3 object revision changed during download".into(),
                ));
            }
        }
        Ok(response)
    }

    pub async fn create_empty_object(&self, bucket: &str, key: &str) -> CoreResult<()> {
        self.send_raw(
            Method::PUT,
            Some(bucket),
            Some(key),
            &[],
            &[("if-none-match".into(), "*".into())],
            Payload::Bytes(Bytes::new()),
        )
        .await?;
        Ok(())
    }

    pub async fn put_object(
        &self,
        bucket: &str,
        key: &str,
        body: Bytes,
        content_type: Option<&str>,
    ) -> CoreResult<()> {
        let mut headers = vec![("content-md5".to_string(), md5_base64(&body))];
        if let Some(ct) = content_type {
            headers.push(("content-type".to_string(), ct.to_string()));
        }
        self.send_raw(
            Method::PUT,
            Some(bucket),
            Some(key),
            &[],
            &headers,
            Payload::Bytes(body),
        )
        .await?;
        Ok(())
    }

    /// Streams a large file via single `PUT` (fallback for legacy servers that lack Multipart Upload).
    #[allow(clippy::too_many_arguments)]
    pub async fn put_object_from_file_single(
        &self,
        bucket: &str,
        key: &str,
        local: &Path,
        file_size: u64,
        metrics: Arc<TransferMetrics>,
        limiter: Option<Arc<dyn RateLimiter>>,
        cancel: CancellationToken,
    ) -> CoreResult<u64> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        metrics.set_total_bytes(file_size);

        let mut file = tokio::fs::File::open(local).await?;
        // Compute request digests with bounded memory, then stream from disk.
        let mut sha = Sha256::new();
        let mut md5 = md5::Md5::new();
        let mut buf = vec![0; 64 * 1024];
        let mut length = 0u64;
        loop {
            metrics.wait_ready(&cancel).await?;
            let n = tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                n = file.read(&mut buf) => n?,
            };
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
            md5.update(&buf[..n]);
            length += n as u64;
        }
        if length != file_size {
            return Err(CoreError::Protocol(
                "local file changed during upload".into(),
            ));
        }
        let headers = [
            ("content-md5".into(), BASE64.encode(md5.finalize())),
            ("content-length".into(), length.to_string()),
            ("content-type".into(), "application/octet-stream".into()),
        ];
        let payload = Payload::File {
            path: local,
            sha256: hex::encode(sha.finalize()),
            metrics,
            limiter,
            cancel: cancel.clone(),
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            result = self.send_raw(Method::PUT, Some(bucket), Some(key), &[], &headers, payload) => { result?; }
        }
        Ok(file_size)
    }

    pub async fn delete_object(&self, bucket: &str, key: &str) -> CoreResult<()> {
        self.send_raw(
            Method::DELETE,
            Some(bucket),
            Some(key),
            &[],
            &[],
            Payload::Empty,
        )
        .await?;
        Ok(())
    }

    /// Bulk-deletes `keys` using `POST /{bucket}?delete`, falling back to concurrent single `DELETE`s
    /// on legacy servers that return `405`/`501`.
    pub async fn delete_objects_batch(&self, bucket: &str, keys: &[String]) -> CoreResult<u64> {
        if keys.is_empty() {
            return Ok(0);
        }
        let supports_batch = self.state.read().expect("state lock").supports_batch_delete;
        if supports_batch {
            let mut deleted = 0u64;
            for chunk in keys.chunks(1000) {
                let xml = build_delete_objects_xml(chunk)?;
                let body = Bytes::from(xml);
                let headers = vec![
                    ("content-md5".to_string(), md5_base64(&body)),
                    ("content-type".to_string(), "application/xml".to_string()),
                ];
                let query = vec![("delete".to_string(), String::new())];
                match self
                    .send_raw(
                        Method::POST,
                        Some(bucket),
                        None,
                        &query,
                        &headers,
                        Payload::Bytes(body),
                    )
                    .await
                {
                    Ok(resp) => {
                        let resp_bytes = resp.bytes().await.map_err(map_reqwest_error)?;
                        let errs = parse_delete_objects_errors_xml(&resp_bytes);
                        if !errs.is_empty() {
                            let first = &errs[0];
                            return Err(CoreError::Protocol(format!(
                                "S3 batch delete error for {}: {} ({})",
                                first.key, first.code, first.message
                            )));
                        }
                        deleted += chunk.len() as u64;
                    }
                    Err(CoreError::Unsupported(_)) => {
                        self.state
                            .write()
                            .expect("state lock")
                            .supports_batch_delete = false;
                        warn!("S3 POST ?delete unsupported; falling back to single DELETE");
                        let remaining = &keys[deleted as usize..];
                        return Ok(
                            deleted + self.delete_objects_individually(bucket, remaining).await?
                        );
                    }
                    Err(e) => return Err(e),
                }
            }
            return Ok(deleted);
        }

        self.delete_objects_individually(bucket, keys).await
    }

    async fn delete_objects_individually(&self, bucket: &str, keys: &[String]) -> CoreResult<u64> {
        let mut futs = FuturesUnordered::new();
        let mut iter = keys.iter();
        let mut deleted = 0u64;
        let del_fut = |k: String| async move { self.delete_object(bucket, &k).await };

        for _ in 0..8 {
            if let Some(k) = iter.next() {
                futs.push(del_fut(k.clone()));
            }
        }
        while let Some(res) = futs.next().await {
            res?;
            deleted += 1;
            if let Some(k) = iter.next() {
                futs.push(del_fut(k.clone()));
            }
        }
        Ok(deleted)
    }

    pub async fn copy_object(
        &self,
        src_bucket: &str,
        src_key: &str,
        dst_bucket: &str,
        dst_key: &str,
    ) -> CoreResult<()> {
        let copy_source = format!(
            "/{}/{}",
            uri_encode(src_bucket, true),
            uri_encode(src_key.trim_start_matches('/'), false)
        );
        let headers = vec![("x-amz-copy-source".to_string(), copy_source)];
        let resp = self
            .send_raw(
                Method::PUT,
                Some(dst_bucket),
                Some(dst_key),
                &[],
                &headers,
                Payload::Empty,
            )
            .await?;
        let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
        if let Some(err) = check_xml_embedded_error(&bytes) {
            return Err(map_s3_error_code(
                StatusCode::INTERNAL_SERVER_ERROR,
                &err.code,
                &err.message,
            ));
        }
        Ok(())
    }

    pub async fn initiate_multipart(&self, bucket: &str, key: &str) -> CoreResult<String> {
        if !self.state.read().expect("state lock").supports_multipart {
            return Err(CoreError::Unsupported("multipart upload disabled".into()));
        }
        let query = vec![("uploads".to_string(), String::new())];
        match self
            .send_raw(
                Method::POST,
                Some(bucket),
                Some(key),
                &query,
                &[],
                Payload::Empty,
            )
            .await
        {
            Ok(resp) => {
                let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
                parse_initiate_multipart_xml(&bytes)
            }
            Err(CoreError::Unsupported(msg)) => {
                self.state.write().expect("state lock").supports_multipart = false;
                Err(CoreError::Unsupported(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub async fn upload_part(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
        part_number: u32,
        body: Bytes,
    ) -> CoreResult<String> {
        let query = vec![
            ("partNumber".to_string(), part_number.to_string()),
            ("uploadId".to_string(), upload_id.to_string()),
        ];
        let headers = vec![("content-md5".to_string(), md5_base64(&body))];
        let resp = self
            .send_raw(
                Method::PUT,
                Some(bucket),
                Some(key),
                &query,
                &headers,
                Payload::Bytes(body),
            )
            .await?;
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::Protocol(format!("UploadPart {part_number} missing ETag header"))
            })?;
        Ok(etag)
    }

    pub async fn complete_multipart(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
        parts: &[(u32, String)],
    ) -> CoreResult<()> {
        let query = vec![("uploadId".to_string(), upload_id.to_string())];
        let xml = build_complete_multipart_xml(parts)?;
        let body = Bytes::from(xml);
        let headers = vec![("content-type".to_string(), "application/xml".to_string())];
        let resp = self
            .send_raw(
                Method::POST,
                Some(bucket),
                Some(key),
                &query,
                &headers,
                Payload::Bytes(body),
            )
            .await?;
        let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
        if let Some(err) = check_xml_embedded_error(&bytes) {
            return Err(map_s3_error_code(
                StatusCode::INTERNAL_SERVER_ERROR,
                &err.code,
                &err.message,
            ));
        }
        Ok(())
    }

    pub async fn abort_multipart(
        &self,
        bucket: &str,
        key: &str,
        upload_id: &str,
    ) -> CoreResult<()> {
        let query = vec![("uploadId".to_string(), upload_id.to_string())];
        self.send_raw(
            Method::DELETE,
            Some(bucket),
            Some(key),
            &query,
            &[],
            Payload::Empty,
        )
        .await?;
        Ok(())
    }
}

fn compute_v1_next_marker(page: &ListObjectsPage) -> Option<String> {
    if let Some(nm) = &page.next_marker {
        if !nm.is_empty() {
            return Some(nm.clone());
        }
    }
    let last_obj = page.contents.last().map(|o| o.key.as_str());
    let last_cp = page.common_prefixes.last().map(String::as_str);
    match (last_obj, last_cp) {
        (Some(a), Some(b)) => Some(if a >= b { a } else { b }.to_string()),
        (Some(a), None) => Some(a.to_string()),
        (None, Some(b)) => Some(b.to_string()),
        (None, None) => None,
    }
}

pub(crate) fn map_reqwest_error(err: reqwest::Error) -> CoreError {
    if err.is_timeout() {
        CoreError::Timeout(err.to_string())
    } else if err.is_connect() {
        CoreError::Disconnected(err.to_string())
    } else {
        CoreError::Protocol(err.to_string())
    }
}

fn map_s3_http_error(
    status: StatusCode,
    err_xml: Option<S3ErrorBody>,
    raw_body: &[u8],
) -> CoreError {
    if let Some(err) = err_xml {
        return map_s3_error_code(status, &err.code, &err.message);
    }
    let snippet = String::from_utf8_lossy(&raw_body[..raw_body.len().min(256)]).into_owned();
    match status {
        StatusCode::NOT_FOUND => CoreError::NotFound(snippet),
        StatusCode::FORBIDDEN => CoreError::PermissionDenied(snippet),
        StatusCode::UNAUTHORIZED => CoreError::AuthFailed(snippet),
        StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => CoreError::AlreadyExists(snippet),
        StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED => {
            CoreError::Unsupported(format!("HTTP {status}: {snippet}"))
        }
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => CoreError::Timeout(snippet),
        _ => CoreError::Protocol(format!("HTTP {status}: {snippet}")),
    }
}

fn map_s3_error_code(status: StatusCode, code: &str, message: &str) -> CoreError {
    let detail = if message.is_empty() {
        code.to_string()
    } else {
        format!("{code}: {message}")
    };
    match code {
        "NoSuchKey" | "NoSuchBucket" | "NotFound" | "NoSuchUpload" => CoreError::NotFound(detail),
        "InvalidAccessKeyId" | "SignatureDoesNotMatch" | "ExpiredToken" | "InvalidToken" => {
            CoreError::AuthFailed(detail)
        }
        "AccessDenied" | "AccountProblem" | "AllAccessDisabled" => {
            CoreError::PermissionDenied(detail)
        }
        "BucketNotEmpty" => CoreError::NotEmpty(detail),
        "BucketAlreadyOwnedByYou" | "BucketAlreadyExists" => CoreError::AlreadyExists(detail),
        "NotImplemented" | "MethodNotAllowed" => CoreError::Unsupported(detail),
        "RequestTimeout" | "SlowDown" => CoreError::Timeout(detail),
        _ if status == StatusCode::PRECONDITION_FAILED => CoreError::AlreadyExists(detail),
        _ if status == StatusCode::NOT_FOUND => CoreError::NotFound(detail),
        _ if status == StatusCode::FORBIDDEN => CoreError::PermissionDenied(detail),
        _ if status == StatusCode::NOT_IMPLEMENTED || status == StatusCode::METHOD_NOT_ALLOWED => {
            CoreError::Unsupported(detail)
        }
        _ => CoreError::Protocol(detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::S3Credentials;
    use core_model::SftpProfile;

    #[test]
    fn builds_virtual_hosted_and_path_style_urls_correctly() {
        let mut p = SftpProfile::new_s3("s3.ap-northeast-1.amazonaws.com");
        p.s3.as_mut().unwrap().bucket = Some("my-bucket".into());
        let cfg = ResolvedS3Config::from_profile(&p, &S3Credentials::default()).unwrap();
        let cli = S3Client::new(cfg).unwrap();
        let st = cli.state.read().unwrap().clone();
        let (url, host, uri, vh) = cli
            .build_request_url_and_host(&st, Some("my-bucket"), Some("dir/a+b (1).txt"), &[])
            .unwrap();
        assert_eq!(host, "my-bucket.s3.ap-northeast-1.amazonaws.com");
        assert_eq!(uri, "/dir/a%2Bb%20%281%29.txt");
        assert_eq!(
            url.as_str(),
            "https://my-bucket.s3.ap-northeast-1.amazonaws.com/dir/a%2Bb%20%281%29.txt"
        );
        assert_eq!(vh.as_deref(), Some("my-bucket"));

        // Dotted bucket over TLS must fall back to Path style
        let (url_dot, host_dot, uri_dot, vh_dot) = cli
            .build_request_url_and_host(&st, Some("my.dotted.bucket"), Some("k"), &[])
            .unwrap();
        assert_eq!(host_dot, "s3.ap-northeast-1.amazonaws.com");
        assert_eq!(uri_dot, "/my.dotted.bucket/k");
        assert_eq!(
            url_dot.as_str(),
            "https://s3.ap-northeast-1.amazonaws.com/my.dotted.bucket/k"
        );
        assert_eq!(vh_dot, None);
    }
}
