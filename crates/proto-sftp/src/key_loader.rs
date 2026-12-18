use core_model::{CoreError, CoreResult};
use core_proto::InteractionHandler;
use russh::keys::{Certificate, PrivateKey, decode_secret_key, load_openssh_certificate};
use std::path::{Path, PathBuf};

/// Loaded private key plus optional matching OpenSSH user certificate (`<key>-cert.pub`).
pub struct LoadedIdentity {
    pub key: PrivateKey,
    pub certificate: Option<Certificate>,
    pub path: PathBuf,
}

/// Loads OpenSSH, PEM, PKCS#8, or PuTTY `.ppk` private keys, prompting for passphrase if encrypted.
pub async fn load_identity(
    path: &Path,
    preset_passphrase: Option<&str>,
    interaction: &dyn InteractionHandler,
) -> CoreResult<LoadedIdentity> {
    let content = std::fs::read_to_string(path).map_err(|e| {
        CoreError::Config(format!("failed to read key {}: {e}", path.display()))
    })?;

    let key = match decode_secret_key(&content, None) {
        Ok(k) => k,
        Err(err) if is_encrypted_err(&err) || looks_encrypted(&content) => {
            if let Some(pass) = preset_passphrase {
                match decode_secret_key(&content, Some(pass)) {
                    Ok(k) => k,
                    Err(_) => {
                        let prompt_pass = interaction
                            .prompt_passphrase(&path.to_string_lossy())
                            .await?;
                        decode_secret_key(&content, Some(&prompt_pass)).map_err(|e| {
                            CoreError::AuthFailed(format!(
                                "decrypt key {}: {e}",
                                path.display()
                            ))
                        })?
                    }
                }
            } else {
                let prompt_pass = interaction
                    .prompt_passphrase(&path.to_string_lossy())
                    .await?;
                decode_secret_key(&content, Some(&prompt_pass)).map_err(|e| {
                    CoreError::AuthFailed(format!("decrypt key {}: {e}", path.display()))
                })?
            }
        }
        Err(err) => {
            return Err(CoreError::AuthFailed(format!(
                "invalid key {}: {err}",
                path.display()
            )));
        }
    };

    let cert_path = PathBuf::from(format!("{}-cert.pub", path.display()));
    let certificate = if cert_path.exists() {
        load_openssh_certificate(&cert_path).ok()
    } else {
        None
    };

    Ok(LoadedIdentity {
        key,
        certificate,
        path: path.to_path_buf(),
    })
}

fn is_encrypted_err(err: &russh::keys::Error) -> bool {
    matches!(
        err,
        russh::keys::Error::KeyIsEncrypted
            | russh::keys::Error::SshKey(russh::keys::ssh_key::Error::Encrypted)
    ) || err.to_string().to_lowercase().contains("encrypted")
}

fn looks_encrypted(content: &str) -> bool {
    content.contains("BEGIN ENCRYPTED PRIVATE KEY")
        || content.contains("Proc-Type: 4,ENCRYPTED")
        || content.contains("DEK-Info:")
        || (content.contains("PuTTY-User-Key-File-")
            && content
                .lines()
                .any(|l| l.starts_with("Encryption:") && !l.trim().ends_with("none")))
}
