use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Version {
    pub key: String,
    pub version_id: String,
    pub last_modified: String,
    pub size: u64,
    pub is_latest: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Versions {
    #[serde(default)]
    version: Vec<Version>,
    is_truncated: bool,
    next_key_marker: Option<String>,
    next_version_id_marker: Option<String>,
}

#[derive(Clone)]
pub struct Properties {
    pub storage: String,
    pub metadata: BTreeMap<String, String>,
    pub versions: Vec<Version>,
    pub version_error: Option<String>,
    etag: String,
    preserve: Vec<(String, String)>,
}

impl Properties {
    fn from_headers(headers: &HeaderMap) -> CoreResult<Self> {
        let mut metadata = BTreeMap::new();
        let mut preserve = Vec::new();
        let mut storage = "STANDARD".to_string();
        let mut etag = String::new();
        for (k, v) in headers {
            let k = k.as_str();
            let value = || {
                v.to_str()
                    .map(str::to_string)
                    .map_err(|_| CoreError::Protocol(format!("invalid header {k}")))
            };
            match k {
                "etag" => etag = value()?,
                "x-amz-storage-class" => storage = value()?,
                "content-type"
                | "content-encoding"
                | "content-language"
                | "content-disposition"
                | "cache-control"
                | "expires"
                | "x-amz-website-redirect-location"
                | "x-amz-server-side-encryption"
                | "x-amz-server-side-encryption-aws-kms-key-id" => {
                    preserve.push((k.into(), value()?))
                }
                "x-amz-missing-meta" => {
                    return Err(CoreError::Unsupported("incomplete S3 metadata".into()));
                }
                _ => {
                    if let Some(key) = k.strip_prefix("x-amz-meta-") {
                        metadata.insert(key.into(), value()?);
                    }
                }
            }
        }
        Ok(Self {
            etag,
            storage,
            metadata,
            preserve,
            versions: vec![],
            version_error: None,
        })
    }

    fn replacement(
        &self,
        storage: &str,
        metadata: &BTreeMap<String, String>,
    ) -> CoreResult<Vec<(String, String)>> {
        if self.etag.is_empty()
            || !matches!(
                storage,
                "STANDARD" | "STANDARD_IA" | "ONEZONE_IA" | "INTELLIGENT_TIERING" | "GLACIER_IR"
            )
        {
            return Err(CoreError::Unsupported(
                "missing ETag or unsupported storage class".into(),
            ));
        }
        let mut headers = self.preserve.clone();
        headers.push(("x-amz-copy-source-if-match".into(), self.etag.clone()));
        headers.push(("x-amz-metadata-directive".into(), "REPLACE".into()));
        headers.push(("x-amz-storage-class".into(), storage.to_owned()));
        for (k, v) in metadata {
            if k.is_empty()
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
                || HeaderValue::from_str(v).is_err()
            {
                return Err(CoreError::Config(format!("invalid metadata: {k}")));
            }
            headers.push((format!("x-amz-meta-{k}"), v.clone()));
        }
        Ok(headers)
    }
}

impl S3Client {
    async fn list_versions(&self, bucket: &str, key: &str) -> CoreResult<Vec<Version>> {
        let mut out = Vec::new();
        let mut marker = None;
        loop {
            let mut query = vec![
                ("versions".into(), String::new()),
                ("prefix".into(), key.to_string()),
            ];
            if let Some((k, v)) = &marker {
                query.push(("key-marker".into(), String::clone(k)));
                query.push(("version-id-marker".into(), String::clone(v)));
            }
            let data = self
                .send_raw(Method::GET, Some(bucket), None, &query, &[], Payload::Empty)
                .await?
                .bytes()
                .await
                .map_err(map_reqwest_error)?;
            let page: Versions = quick_xml::de::from_reader(data.as_ref())
                .map_err(|e| CoreError::Protocol(e.to_string()))?;
            out.extend(page.version.into_iter().filter(|v| v.key == key));
            if !page.is_truncated || page.next_key_marker.as_deref() != Some(key) {
                break;
            }
            let next = page.next_key_marker.zip(page.next_version_id_marker);
            if next.is_none() || marker == next {
                return Err(CoreError::Protocol("invalid version cursor".into()));
            }
            marker = next;
        }
        Ok(out)
    }

    pub(crate) async fn properties(&self, bucket: &str, key: &str) -> CoreResult<Properties> {
        let head = self
            .send_raw(
                Method::HEAD,
                Some(bucket),
                Some(key),
                &[],
                &[],
                Payload::Empty,
            )
            .await?;
        let mut p = Properties::from_headers(head.headers())?;
        match self.list_versions(bucket, key).await {
            Ok(versions) => p.versions = versions,
            Err(e) => p.version_error = Some(e.to_string()),
        }
        Ok(p)
    }

    pub(crate) async fn update_object(
        &self,
        bucket: &str,
        key: &str,
        old: &Properties,
        storage: &str,
        metadata: &BTreeMap<String, String>,
        version: Option<&str>,
    ) -> CoreResult<()> {
        let mut src = format!("/{}/{}", uri_encode(bucket, true), uri_encode(key, false));
        let mut headers = if let Some(id) = version {
            if !old
                .versions
                .iter()
                .any(|v| v.key == key && v.version_id == id && !v.is_latest)
            {
                return Err(CoreError::InvalidPath(key.into()));
            }
            src.push_str(&format!("?versionId={}", uri_encode(id, true)));
            Vec::new()
        } else {
            old.replacement(storage, metadata)?
        };
        headers.push(("x-amz-copy-source".into(), src));
        let data = self
            .send_raw(
                Method::PUT,
                Some(bucket),
                Some(key),
                &[],
                &headers,
                Payload::Empty,
            )
            .await?
            .bytes()
            .await
            .map_err(map_reqwest_error)?;
        if let Some(e) = check_xml_embedded_error(&data) {
            return Err(CoreError::Protocol(e.message));
        }
        Ok(())
    }
}

#[test]
fn replacement_preserves_headers_and_limits_mutable_fields() {
    let mut h = HeaderMap::new();
    h.insert("etag", HeaderValue::from_static("\"v1\""));
    h.insert("x-amz-meta-job", HeaderValue::from_static("raw"));
    h.insert("content-type", HeaderValue::from_static("image/png"));
    let mut p = Properties::from_headers(&h).unwrap();
    assert_eq!(p.metadata["job"], "raw");
    let out = p.replacement("STANDARD_IA", &p.metadata).unwrap();
    assert!(out.contains(&("content-type".into(), "image/png".into())));
    assert!(out.contains(&("x-amz-copy-source-if-match".into(), "\"v1\"".into())));
    p.metadata.insert("job".into(), "bad\r\n".into());
    assert!(p.replacement("STANDARD", &p.metadata).is_err());
    let page:Versions=quick_xml::de::from_str("<ListVersionsResult><IsTruncated>false</IsTruncated><Version><Key>a&amp;b</Key><VersionId>42</VersionId><LastModified>2026</LastModified><Size>123</Size><IsLatest>false</IsLatest></Version></ListVersionsResult>").unwrap();
    assert_eq!(page.version[0].key, "a&b");
}
