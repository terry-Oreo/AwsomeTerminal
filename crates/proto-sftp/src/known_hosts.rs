use base64::Engine;
use core_model::{CoreError, CoreResult};
use core_proto::{HostKeyDecision, HostKeyPrompt, HostKeyStatus, InteractionHandler};
use russh::keys::known_hosts::{check_known_hosts_path, learn_known_hosts_path};
use russh::keys::{PublicKeyBase64, PublicKeyOrCertificate};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;

/// Verifies remote SSH host keys against a `known_hosts` file and delegates unknown/changed keys.
#[derive(Clone)]
pub struct KnownHostsVerifier {
    pub host: String,
    pub port: u16,
    pub known_hosts_path: PathBuf,
    pub interaction: Arc<dyn InteractionHandler>,
}

impl KnownHostsVerifier {
    pub async fn verify(&self, server_key: &PublicKeyOrCertificate) -> CoreResult<bool> {
        let pubkey = server_key.public_key();
        match check_known_hosts_path(&self.host, self.port, &pubkey, &self.known_hosts_path) {
            Ok(true) => Ok(true),
            Ok(false) => {
                let prompt = build_prompt(&self.host, self.port, &pubkey, HostKeyStatus::Unknown);
                match self.interaction.verify_host_key(prompt).await? {
                    HostKeyDecision::AcceptOnce => Ok(true),
                    HostKeyDecision::AcceptAndSave => {
                        learn_known_hosts_path(
                            &self.host,
                            self.port,
                            &pubkey,
                            &self.known_hosts_path,
                        )
                        .map_err(|e| CoreError::Store(format!("learn_known_hosts: {e}")))?;
                        Ok(true)
                    }
                    HostKeyDecision::Reject => Ok(false),
                }
            }
            Err(russh::keys::Error::KeyChanged { line }) => {
                let prompt = build_prompt(
                    &self.host,
                    self.port,
                    &pubkey,
                    HostKeyStatus::Changed { line },
                );
                match self.interaction.verify_host_key(prompt).await? {
                    HostKeyDecision::AcceptOnce => Ok(true),
                    HostKeyDecision::AcceptAndSave => {
                        learn_known_hosts_path(
                            &self.host,
                            self.port,
                            &pubkey,
                            &self.known_hosts_path,
                        )
                        .map_err(|e| CoreError::Store(format!("learn_known_hosts: {e}")))?;
                        Ok(true)
                    }
                    HostKeyDecision::Reject => Err(CoreError::HostKeyChanged {
                        host: self.host.clone(),
                        port: self.port,
                        expected_line: line,
                    }),
                }
            }
            Err(err) => Err(CoreError::HostKeyRejected(format!(
                "known_hosts check failed: {err}"
            ))),
        }
    }
}

fn build_prompt(
    host: &str,
    port: u16,
    pubkey: &russh::keys::PublicKey,
    status: HostKeyStatus,
) -> HostKeyPrompt {
    let raw = pubkey.public_key_bytes();
    let digest = Sha256::digest(&raw);
    let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest);
    let openssh = format!("{} {}", pubkey.algorithm(), pubkey.public_key_base64());

    HostKeyPrompt {
        host: host.to_string(),
        port,
        algorithm: pubkey.algorithm().to_string(),
        fingerprint_sha256: format!("SHA256:{b64}"),
        public_key_openssh: openssh,
        status,
    }
}
