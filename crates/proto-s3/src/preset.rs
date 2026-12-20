//! Optional starting values for new S3-compatible connections. No network or
//! credential lookup happens here. Bookmarks store the resulting editable fields.
use core_model::{S3AddressingStyle, S3Options, S3SignatureVersion};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum S3Preset {
    Aws,
    Aliyun,
    OosClassicI,
    Huawei,
}

impl S3Preset {
    pub const ALL: [Self; 4] = [Self::Aws, Self::Aliyun, Self::OosClassicI, Self::Huawei];

    pub fn endpoint(self) -> &'static str {
        match self {
            Self::Aws => "s3.us-east-1.amazonaws.com",
            Self::Aliyun => "s3.oss-cn-hangzhou.aliyuncs.com",
            Self::OosClassicI => "oos-cn.ctyunapi.cn",
            Self::Huawei => "obs.cn-north-4.myhuaweicloud.com",
        }
    }

    pub fn options(self) -> S3Options {
        let (region, signature_version) = match self {
            Self::Aws => ("us-east-1", S3SignatureVersion::V4),
            Self::Aliyun => ("cn-hangzhou", S3SignatureVersion::V4),
            Self::OosClassicI => ("cn", S3SignatureVersion::V4),
            // S3 compatibility only. This is not Huawei's native OBS signer.
            Self::Huawei => ("cn-north-4", S3SignatureVersion::Auto),
        };
        S3Options {
            region: region.into(),
            signature_version,
            addressing_style: S3AddressingStyle::VirtualHosted,
            inherit_aws_defaults: false,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ResolvedS3Config, S3Client, S3Credentials};
    use core_model::SftpProfile;
    use url::Url;

    #[test]
    fn each_preset_builds_a_scoped_https_url_without_ambient_credentials() {
        let creds = S3Credentials {
            access_key_id: Some("EXAMPLE".into()),
            secret_access_key: Some("fixture".into()),
            session_token: None,
        };
        for (service, expected, region) in [
            (
                S3Preset::Aws,
                "bucket.s3.us-east-1.amazonaws.com",
                "us-east-1",
            ),
            (
                S3Preset::Aliyun,
                "bucket.s3.oss-cn-hangzhou.aliyuncs.com",
                "cn-hangzhou",
            ),
            (S3Preset::OosClassicI, "bucket.oos-cn.ctyunapi.cn", "cn"),
            (
                S3Preset::Huawei,
                "bucket.obs.cn-north-4.myhuaweicloud.com",
                "cn-north-4",
            ),
        ] {
            let mut p = SftpProfile::new_s3(service.endpoint());
            p.s3 = Some(service.options());
            assert!(ResolvedS3Config::from_profile(&p, &S3Credentials::default()).is_err());
            let cfg = ResolvedS3Config::from_profile(&p, &creds).unwrap();
            assert!(cfg.use_tls && !cfg.allow_invalid_certs);
            assert_eq!(cfg.credentials, creds);
            let client = S3Client::new(cfg).unwrap();
            let link = client.download_link("bucket", "dir/test file", 60).unwrap();
            let url = Url::parse(&link).unwrap();
            assert_eq!(url.scheme(), "https");
            assert_eq!(url.host_str(), Some(expected));
            assert_eq!(url.path(), "/dir/test%20file");
            assert!(url.query_pairs().any(|(k, v)| k == "X-Amz-Credential"
                && v.ends_with(&format!("/{region}/s3/aws4_request"))));
        }
    }
}
