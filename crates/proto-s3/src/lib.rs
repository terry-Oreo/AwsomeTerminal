mod checkpoint;
mod preset;
pub use preset::S3Preset;
pub mod client;
pub mod config;
pub mod session;
pub mod signer;
pub mod xml;

pub use client::{
    EffectiveAddressing, EffectiveListApi, EffectiveSigVersion, NegotiatedProtocolInfo, S3Client,
};
pub use config::{
    ResolvedS3Config, S3Credentials, extract_region_from_host, is_dns_compatible_bucket,
    parse_s3_uri,
};
pub use session::S3SessionHandle;

use core_model::{CoreResult, SftpProfile};
use std::sync::Arc;

/// Resolves S3 config, establishes an HTTP/TLS S3 client, validates connectivity/credentials,
/// and performs initial protocol negotiation (SigV4/SigV2, Region, ListObjectsV2/V1).
pub async fn connect_s3(
    profile: &SftpProfile,
    creds: &S3Credentials,
) -> CoreResult<S3SessionHandle> {
    let cfg = ResolvedS3Config::from_profile(profile, creds)?;
    let client = Arc::new(S3Client::new(cfg)?);
    let session = S3SessionHandle::from_client(client);
    session.probe(profile.default_path.as_deref()).await?;
    Ok(session)
}
