use core_model::{
    CoreError, CoreResult, S3AddressingStyle, S3ListApiVersion, S3Options, S3SignatureVersion,
    SftpProfile,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use url::Url;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct S3Credentials {
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    pub session_token: Option<String>,
}

impl S3Credentials {
    pub fn is_present(&self) -> bool {
        self.access_key_id.as_deref().is_some_and(|s| !s.is_empty())
            && self
                .secret_access_key
                .as_deref()
                .is_some_and(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedS3Config {
    pub endpoint_host: String,
    pub port: u16,
    pub use_tls: bool,
    pub allow_invalid_certs: bool,
    pub region: String,
    pub bucket: Option<String>,
    pub credentials: S3Credentials,
    pub signature_version: S3SignatureVersion,
    pub addressing_style: S3AddressingStyle,
    pub list_api_version: S3ListApiVersion,
    pub connect_timeout_secs: u64,
    pub multipart_threshold: u64,
    pub multipart_chunk_size: usize,
    pub multipart_concurrency: usize,
}

impl ResolvedS3Config {
    pub fn from_profile(profile: &SftpProfile, creds: &S3Credentials) -> CoreResult<Self> {
        let s3 = profile.s3_options();

        let aws_dir = dirs::home_dir().map(|h| h.join(".aws"));
        let explicit_aws_profile = s3.aws_profile.as_deref().filter(|s| !s.is_empty());
        let profile_name = explicit_aws_profile.unwrap_or("default");

        let has_explicit_creds = creds
            .access_key_id
            .as_deref()
            .is_some_and(|v| !v.is_empty())
            || creds
                .secret_access_key
                .as_deref()
                .is_some_and(|v| !v.is_empty())
            || profile.username.as_deref().is_some_and(|u| !u.is_empty());
        let aws_env = |key: &str| {
            s3.inherit_aws_defaults
                .then(|| env_non_empty(key))
                .flatten()
        };
        let env_ak = aws_env("AWS_ACCESS_KEY_ID");
        let env_sk = aws_env("AWS_SECRET_ACCESS_KEY");
        let env_tok = aws_env("AWS_SESSION_TOKEN");
        let env_region = aws_env("AWS_REGION").or_else(|| aws_env("AWS_DEFAULT_REGION"));
        let env_endpoint = aws_env("AWS_ENDPOINT_URL_S3").or_else(|| aws_env("AWS_ENDPOINT_URL"));

        let load_shared = s3.inherit_aws_defaults
            && (explicit_aws_profile.is_some()
                || (!has_explicit_creds && (env_ak.is_none() || env_sk.is_none())));
        let (shared_ak, shared_sk, shared_tok, shared_region) = if load_shared {
            if let Some(dir) = &aws_dir {
                load_aws_shared_files(&dir.join("credentials"), &dir.join("config"), profile_name)
            } else {
                (None, None, None, None)
            }
        } else {
            (None, None, None, None)
        };

        let access_key_id = creds
            .access_key_id
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| profile.username.clone().filter(|s| !s.is_empty()))
            .or(env_ak)
            .or(shared_ak);
        let secret_access_key = creds
            .secret_access_key
            .clone()
            .filter(|s| !s.is_empty())
            .or(env_sk)
            .or(shared_sk);
        let session_token = creds
            .session_token
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| s3.session_token.clone().filter(|s| !s.is_empty()))
            .or(env_tok)
            .or(shared_tok);

        let resolved_creds = S3Credentials {
            access_key_id,
            secret_access_key,
            session_token,
        };

        let (endpoint_host, port, use_tls) = resolve_endpoint(
            &profile.host,
            profile.port,
            s3.use_tls,
            env_endpoint.as_deref(),
        )?;

        let mut region = if !s3.region.is_empty() && s3.region != "us-east-1" {
            s3.region.clone()
        } else if let Some(r) = env_region {
            r
        } else if let Some(r) = shared_region {
            r
        } else {
            s3.region.clone()
        };

        if s3.inherit_aws_defaults && region == "us-east-1" {
            if let Some(inferred) = extract_region_from_host(&endpoint_host) {
                region = inferred;
            }
        }
        if region.is_empty() {
            region = "us-east-1".to_string();
        }

        let signature_version = match s3.signature_version {
            S3SignatureVersion::Auto
                if !resolved_creds.is_present()
                    && (has_explicit_creds || !s3.inherit_aws_defaults) =>
            {
                return Err(CoreError::AuthFailed("incomplete S3 credentials".into()));
            }
            S3SignatureVersion::Auto if !resolved_creds.is_present() => {
                S3SignatureVersion::Anonymous
            }
            S3SignatureVersion::V4 | S3SignatureVersion::V2 if !resolved_creds.is_present() => {
                return Err(CoreError::AuthFailed(
                    "S3 access key and secret key are required for signed requests".into(),
                ));
            }
            other => other,
        };

        Ok(Self {
            endpoint_host,
            port,
            use_tls,
            allow_invalid_certs: s3.allow_invalid_certs,
            region,
            bucket: s3.bucket.filter(|b| !b.is_empty()),
            credentials: resolved_creds,
            signature_version,
            addressing_style: s3.addressing_style,
            list_api_version: s3.list_api_version,
            connect_timeout_secs: profile.connect_timeout_secs.max(1),
            multipart_threshold: s3.multipart_threshold.max(5 * 1024 * 1024),
            multipart_chunk_size: s3.multipart_chunk_size.max(5 * 1024 * 1024),
            multipart_concurrency: s3.multipart_concurrency.max(1),
        })
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

fn resolve_endpoint(
    profile_host: &str,
    profile_port: Option<u16>,
    default_use_tls: bool,
    env_endpoint: Option<&str>,
) -> CoreResult<(String, u16, bool)> {
    let raw = if !profile_host.trim().is_empty() {
        profile_host.trim()
    } else if let Some(ep) = env_endpoint {
        ep.trim()
    } else {
        "s3.amazonaws.com"
    };

    if raw.contains("://") {
        let u = Url::parse(raw)
            .map_err(|e| CoreError::Config(format!("invalid S3 endpoint '{raw}': {e}")))?;
        let host = u
            .host_str()
            .ok_or_else(|| CoreError::Config(format!("S3 endpoint missing host: '{raw}'")))?
            .to_string();
        let use_tls =
            u.scheme().eq_ignore_ascii_case("https") || u.scheme().eq_ignore_ascii_case("s3+https");
        let port = profile_port
            .or_else(|| u.port())
            .unwrap_or(if use_tls { 443 } else { 80 });
        Ok((host, port, use_tls))
    } else {
        let host = raw.trim_end_matches('/').to_string();
        let port = profile_port.unwrap_or(if default_use_tls { 443 } else { 80 });
        Ok((host, port, default_use_tls))
    }
}

/// Parses `s3://`, `s3+http://`, or `s3+https://` URIs into an S3 `SftpProfile` and `S3Credentials`.
pub fn parse_s3_uri(raw: &str) -> CoreResult<(SftpProfile, S3Credentials)> {
    let url =
        Url::parse(raw).map_err(|e| CoreError::Config(format!("invalid S3 URI '{raw}': {e}")))?;
    let scheme = url.scheme().to_ascii_lowercase();
    if !matches!(scheme.as_str(), "s3" | "s3+http" | "s3+https") {
        return Err(CoreError::Config(format!(
            "unsupported S3 URI scheme '{scheme}'"
        )));
    }

    let host = url
        .host_str()
        .ok_or_else(|| CoreError::Config("S3 URI missing host or bucket".into()))?
        .to_string();

    let ak = (!url.username().is_empty()).then(|| crate::xml::percent_decode_utf8(url.username()));
    let sk = url
        .password()
        .filter(|s| !s.is_empty())
        .map(crate::xml::percent_decode_utf8);

    let creds = S3Credentials {
        access_key_id: ak.clone(),
        secret_access_key: sk,
        session_token: None,
    };

    let url_path = crate::xml::percent_decode_utf8(url.path().trim_matches('/'));
    if url_path.split('/').any(|part| matches!(part, "." | "..")) {
        return Err(CoreError::InvalidPath("ambiguous S3 URI path".into()));
    }
    let mut s3_opts = S3Options::default();

    let (endpoint_host, port, use_tls, default_path) = match scheme.as_str() {
        "s3+http" => {
            s3_opts.use_tls = false;
            let def_path = (!url_path.is_empty()).then(|| format!("/{url_path}"));
            (host.clone(), url.port(), false, def_path)
        }
        "s3+https" => {
            s3_opts.use_tls = true;
            let def_path = (!url_path.is_empty()).then(|| format!("/{url_path}"));
            (host.clone(), url.port(), true, def_path)
        }
        _ => {
            let is_ip =
                host.parse::<IpAddr>().is_ok() || (host.starts_with('[') && host.ends_with(']'));
            let is_endpoint = url.port().is_some()
                || is_ip
                || host.eq_ignore_ascii_case("localhost")
                || host.contains('.');
            if is_endpoint {
                let tls = if url.port() == Some(443) {
                    true
                } else if is_ip || host.eq_ignore_ascii_case("localhost") {
                    false
                } else {
                    true
                };
                s3_opts.use_tls = tls;
                let def_path = (!url_path.is_empty()).then(|| format!("/{url_path}"));
                (host.clone(), url.port(), tls, def_path)
            } else {
                // Bare bucket URI like `s3://my-bucket/dir`
                s3_opts.bucket = Some(host.clone());
                s3_opts.use_tls = true;
                let def_path = (!url_path.is_empty()).then(|| format!("/{url_path}"));
                ("s3.amazonaws.com".to_string(), None, true, def_path)
            }
        }
    };

    if let Some(inferred) = extract_region_from_host(&endpoint_host) {
        s3_opts.region = inferred;
    }

    let mut profile = SftpProfile::new_s3(endpoint_host);
    profile.port = port;
    profile.username = ak;
    profile.default_path = default_path;
    s3_opts.use_tls = use_tls;
    profile.s3 = Some(s3_opts);
    if let Some(b) = profile.s3.as_ref().and_then(|s| s.bucket.as_ref()) {
        profile.nickname = b.clone();
    }
    Ok((profile, creds))
}

/// Checks whether `bucket` can safely use Virtual-Hosted-Style addressing.
/// Dotted bucket names cannot use wildcard `*.s3.amazonaws.com` HTTPS certs safely.
pub fn is_dns_compatible_bucket(bucket: &str, use_tls: bool) -> bool {
    if bucket.len() < 3 || bucket.len() > 63 {
        return false;
    }
    if use_tls && bucket.contains('.') {
        return false;
    }
    if bucket.parse::<IpAddr>().is_ok() {
        return false;
    }
    let bytes = bucket.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return false;
    }
    let last = bytes[bytes.len() - 1];
    if !last.is_ascii_lowercase() && !last.is_ascii_digit() {
        return false;
    }
    bucket
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || (!use_tls && c == '.'))
}

/// Infers an S3 region from common cloud endpoint hostnames.
pub fn extract_region_from_host(host: &str) -> Option<String> {
    let lower = host.to_ascii_lowercase();
    let host_only = lower.split(':').next().unwrap_or(&lower);

    // AWS patterns: s3.<region>.amazonaws.com, s3.dualstack.<region>.amazonaws.com, s3-<region>.amazonaws.com
    if let Some(prefix) = host_only.strip_suffix(".amazonaws.com") {
        let rest = prefix.strip_suffix(".cn").unwrap_or(prefix);
        if let Some(r) = rest.strip_prefix("s3.dualstack.") {
            if !r.is_empty() && !r.contains('.') {
                return Some(r.to_string());
            }
        }
        if let Some(r) = rest.strip_prefix("s3.fips.") {
            if !r.is_empty() && !r.contains('.') {
                return Some(r.to_string());
            }
        }
        if let Some(r) = rest.strip_prefix("s3.") {
            if !r.is_empty() && !r.contains('.') && r != "accelerate" {
                return Some(r.to_string());
            }
        }
        if let Some(r) = rest.strip_prefix("s3-") {
            if !r.is_empty() && !r.contains('.') && r != "external-1" {
                return Some(r.to_string());
            }
        }
    }

    // Aliyun OSS: oss-<region>.aliyuncs.com
    if let Some(prefix) = host_only.strip_suffix(".aliyuncs.com") {
        if let Some(r) = prefix.strip_prefix("oss-") {
            let r = r.strip_suffix("-internal").unwrap_or(r);
            if !r.is_empty() && !r.contains('.') {
                return Some(r.to_string());
            }
        }
    }

    // Tencent COS: cos.<region>.myqcloud.com
    if let Some(prefix) = host_only.strip_suffix(".myqcloud.com") {
        if let Some(r) = prefix.strip_prefix("cos.") {
            if !r.is_empty() && !r.contains('.') {
                return Some(r.to_string());
            }
        }
    }

    // Huawei OBS: obs.<region>.myhuaweicloud.com
    if let Some(prefix) = host_only.strip_suffix(".myhuaweicloud.com") {
        if let Some(r) = prefix.strip_prefix("obs.") {
            if !r.is_empty() && !r.contains('.') {
                return Some(r.to_string());
            }
        }
    }

    None
}

fn load_aws_shared_files(
    creds_path: &Path,
    config_path: &Path,
    profile_name: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let creds_ini = std::fs::read_to_string(creds_path)
        .ok()
        .map(|s| parse_ini_sections(&s))
        .unwrap_or_default();
    let cfg_ini = std::fs::read_to_string(config_path)
        .ok()
        .map(|s| parse_ini_sections(&s))
        .unwrap_or_default();

    let cred_sec = creds_ini.get(profile_name);
    let cfg_key = if profile_name == "default" {
        "default".to_string()
    } else {
        format!("profile {profile_name}")
    };
    let cfg_sec = cfg_ini.get(&cfg_key).or_else(|| cfg_ini.get(profile_name));

    let lookup = |k: &str| -> Option<String> {
        cred_sec
            .and_then(|m| m.get(k))
            .or_else(|| cfg_sec.and_then(|m| m.get(k)))
            .cloned()
            .filter(|v| !v.is_empty())
    };

    (
        lookup("aws_access_key_id"),
        lookup("aws_secret_access_key"),
        lookup("aws_session_token"),
        lookup("region"),
    )
}

pub(crate) fn parse_ini_sections(content: &str) -> HashMap<String, HashMap<String, String>> {
    let mut out: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current: Option<String> = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = line[1..line.len() - 1].trim().to_string();
            out.entry(sec.clone()).or_default();
            current = Some(sec);
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if let Some(sec) = &current {
                out.entry(sec.clone())
                    .or_default()
                    .insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_s3_uri_variants() {
        let (p1, c1) = parse_s3_uri("s3://my-bucket/folder/sub").unwrap();
        assert_eq!(p1.host, "s3.amazonaws.com");
        assert_eq!(p1.s3_options().bucket.as_deref(), Some("my-bucket"));
        assert_eq!(p1.default_path.as_deref(), Some("/folder/sub"));
        assert!(p1.s3_options().use_tls);
        assert!(!c1.is_present());

        let (p2, c2) = parse_s3_uri("s3+http://AK%2B1:SK%2F2@127.0.0.1:9000/data").unwrap();
        assert_eq!(p2.host, "127.0.0.1");
        assert_eq!(p2.port, Some(9000));
        assert!(!p2.s3_options().use_tls);
        assert_eq!(p2.default_path.as_deref(), Some("/data"));
        assert_eq!(c2.access_key_id.as_deref(), Some("AK+1"));
        assert_eq!(c2.secret_access_key.as_deref(), Some("SK/2"));

        let (p3, _) = parse_s3_uri("s3://s3.ap-northeast-1.amazonaws.com/my-bucket").unwrap();
        assert_eq!(p3.host, "s3.ap-northeast-1.amazonaws.com");
        assert_eq!(p3.s3_options().region, "ap-northeast-1");
        assert_eq!(p3.s3_options().bucket, None);
        assert_eq!(p3.default_path.as_deref(), Some("/my-bucket"));
    }

    #[test]
    fn extracts_regions() {
        assert_eq!(
            extract_region_from_host("s3.ap-northeast-1.amazonaws.com").as_deref(),
            Some("ap-northeast-1")
        );
        assert_eq!(
            extract_region_from_host("s3.dualstack.eu-west-1.amazonaws.com").as_deref(),
            Some("eu-west-1")
        );
        assert_eq!(
            extract_region_from_host("s3-us-west-2.amazonaws.com").as_deref(),
            Some("us-west-2")
        );
        assert_eq!(
            extract_region_from_host("oss-cn-hangzhou.aliyuncs.com").as_deref(),
            Some("cn-hangzhou")
        );
        assert_eq!(
            extract_region_from_host("cos.ap-shanghai.myqcloud.com").as_deref(),
            Some("ap-shanghai")
        );
        assert_eq!(
            extract_region_from_host("obs.cn-north-4.myhuaweicloud.com").as_deref(),
            Some("cn-north-4")
        );
        assert_eq!(extract_region_from_host("s3.amazonaws.com"), None);
    }

    #[test]
    fn dns_bucket_checks() {
        assert!(is_dns_compatible_bucket("my-bucket-123", true));
        assert!(!is_dns_compatible_bucket("my.dotted.bucket", true));
        assert!(is_dns_compatible_bucket("my.dotted.bucket", false));
        assert!(!is_dns_compatible_bucket("MyUpperBucket", true));
        assert!(!is_dns_compatible_bucket("192.168.1.1", false));
        assert!(!is_dns_compatible_bucket("ab", true));
    }

    #[test]
    fn parses_aws_ini_files() {
        let dir = tempfile::tempdir().unwrap();
        let creds_path = dir.path().join("credentials");
        let config_path = dir.path().join("config");
        std::fs::write(
            &creds_path,
            "[default]\naws_access_key_id = AK1\naws_secret_access_key = SK1\n\n[work]\naws_access_key_id = AK2\naws_secret_access_key = SK2\naws_session_token = TOK2\n",
        )
        .unwrap();
        std::fs::write(
            &config_path,
            "[default]\nregion = us-west-2\n\n[profile work]\nregion = eu-central-1\n",
        )
        .unwrap();

        let (ak, sk, tok, reg) = load_aws_shared_files(&creds_path, &config_path, "work");
        assert_eq!(ak.as_deref(), Some("AK2"));
        assert_eq!(sk.as_deref(), Some("SK2"));
        assert_eq!(tok.as_deref(), Some("TOK2"));
        assert_eq!(reg.as_deref(), Some("eu-central-1"));
    }
}
