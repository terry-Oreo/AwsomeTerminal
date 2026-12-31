use crate::error_map::map_russh_error;
use crate::key_loader::load_identity;
use crate::ssh_config::ResolvedSftpConfig;
use crate::transport::SshClientHandler;
use core_model::{CoreError, CoreResult};
use core_proto::{InteractionHandler, KeyboardInteractivePrompt};
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::AgentClient;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyBase64, parse_public_key_base64};
use russh::{MethodKind, MethodSet, Signer};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{debug, warn};

/// Optional pre-resolved credentials (from Keychain or CLI flags) before prompting interactively.
#[derive(Debug, Clone, Default)]
pub struct AuthCredentials {
    pub password: Option<String>,
    pub passphrase: Option<String>,
}

enum AuthStep {
    Success,
    Partial(MethodSet),
    Failed(Option<MethodSet>),
}

/// Runs the Cyberduck-compatible SSH authentication state machine on an active unauthenticated `Handle`.
pub async fn authenticate_handle(
    handle: &mut Handle<SshClientHandler>,
    cfg: &ResolvedSftpConfig,
    creds: &AuthCredentials,
    interaction: &Arc<dyn InteractionHandler>,
) -> CoreResult<()> {
    let mut allowed: Option<MethodSet> = None;
    let mut tried: Vec<MethodKind> = Vec::new();
    let mut cached_rsa_hash: Option<Option<HashAlg>> = None;

    let mut order: Vec<MethodKind> = cfg
        .preferred_auths
        .iter()
        .filter_map(|m| parse_method_kind(m))
        .collect();
    if order.is_empty() {
        order = vec![
            MethodKind::PublicKey,
            MethodKind::KeyboardInteractive,
            MethodKind::Password,
        ];
    }

    loop {
        let next_method = order.iter().copied().find(|m| {
            !tried.contains(m)
                && allowed
                    .as_ref()
                    .is_none_or(|set| set.is_empty() || set.contains(m))
        });

        let Some(method) = next_method else {
            if order == [MethodKind::PublicKey] {
                return Err(CoreError::AuthFailed(
                    "SSH key or certificate not accepted. Check IdentityFile, CertificateFile and the account's required authentication methods.".into(),
                ));
            }
            // If partial success introduced a method not in original preferred_auths, try it.
            let extra = allowed
                .as_ref()
                .and_then(|set| set.iter().copied().find(|m| !tried.contains(m)));
            let Some(m) = extra else {
                return Err(CoreError::AuthFailed(format!(
                    "all authentication methods exhausted for {}@{}:{}",
                    cfg.username, cfg.hostname, cfg.port
                )));
            };
            match run_method(m, handle, cfg, creds, interaction, &mut cached_rsa_hash).await? {
                AuthStep::Success => return Ok(()),
                AuthStep::Partial(rem) => {
                    if !tried.contains(&m) {
                        tried.push(m);
                    }
                    allowed = Some(rem);
                }
                AuthStep::Failed(rem) => {
                    if !tried.contains(&m) {
                        tried.push(m);
                    }
                    if let Some(r) = rem {
                        allowed = Some(r);
                    }
                }
            }
            continue;
        };

        match run_method(
            method,
            handle,
            cfg,
            creds,
            interaction,
            &mut cached_rsa_hash,
        )
        .await?
        {
            AuthStep::Success => return Ok(()),
            AuthStep::Partial(rem) => {
                debug!("partial authentication success via {method:?}, remaining: {rem:?}");
                if !tried.contains(&method) {
                    tried.push(method);
                }
                allowed = Some(rem);
            }
            AuthStep::Failed(rem) => {
                if !tried.contains(&method) {
                    tried.push(method);
                }
                if let Some(r) = rem {
                    allowed = Some(r);
                }
            }
        }
    }
}

async fn run_method(
    method: MethodKind,
    handle: &mut Handle<SshClientHandler>,
    cfg: &ResolvedSftpConfig,
    creds: &AuthCredentials,
    interaction: &Arc<dyn InteractionHandler>,
    cached_rsa_hash: &mut Option<Option<HashAlg>>,
) -> CoreResult<AuthStep> {
    match method {
        MethodKind::None => {
            let res = handle
                .authenticate_none(&cfg.username)
                .await
                .map_err(map_russh_error)?;
            Ok(from_auth_result(res))
        }
        MethodKind::PublicKey => {
            try_publickey(handle, cfg, creds, interaction, cached_rsa_hash).await
        }
        MethodKind::KeyboardInteractive => try_keyboard_interactive(handle, cfg, interaction).await,
        MethodKind::Password => try_password(handle, cfg, creds, interaction).await,
        other => {
            debug!("skipping unsupported auth method: {other:?}");
            Ok(AuthStep::Failed(None))
        }
    }
}

// When CertificateFile is separate, the agent knows the public key only.
// Keep russh's certificate authentication payload intact and address the
// agent by the matching identity it actually advertised.
struct CertificateSigner<'a, S> {
    agent: &'a mut S,
    identity: &'a AgentIdentity,
}

impl<S: Signer + Send> Signer for CertificateSigner<'_, S> {
    type Error = S::Error;

    async fn auth_sign(
        &mut self,
        _certificate: &AgentIdentity,
        hash_alg: Option<HashAlg>,
        data: Vec<u8>,
    ) -> Result<Vec<u8>, Self::Error> {
        self.agent.auth_sign(self.identity, hash_alg, data).await
    }
}

async fn try_publickey(
    handle: &mut Handle<SshClientHandler>,
    cfg: &ResolvedSftpConfig,
    creds: &AuthCredentials,
    interaction: &Arc<dyn InteractionHandler>,
    cached_rsa_hash: &mut Option<Option<HashAlg>>,
) -> CoreResult<AuthStep> {
    let mut last_remaining: Option<MethodSet> = None;

    // CertificateFile can live anywhere, independently of the key basename.
    // Read public certificates at connection time, never while editing a bookmark.
    let certificates: Vec<_> = cfg
        .certificate_files
        .iter()
        .filter_map(|path| russh::keys::load_openssh_certificate(path).ok())
        .collect();

    // 1. Try SSH Agent (IdentityAgent / SSH_AUTH_SOCK)
    if cfg.use_ssh_agent {
        if let Some(sock) = &cfg.identity_agent {
            #[cfg(unix)]
            let connected = AgentClient::connect_uds(sock).await.ok();
            // russh retries busy named pipes indefinitely. Bound the wait so
            // authentication can still fall back to a key file or password.
            #[cfg(windows)]
            let connected =
                tokio::time::timeout(cfg.connect_timeout, AgentClient::connect_named_pipe(sock))
                    .await
                    .ok()
                    .and_then(Result::ok);
            if let Some(mut agent) = connected {
                if let Some(binding) = handle.agent_session_binding() {
                    let _ = agent.bind_session(binding, false).await;
                }
                match agent.request_identities().await {
                    Ok(identities) => {
                        let allowed_pub_blobs = load_allowed_pubkey_blobs(cfg);
                        for id in identities {
                            let pubkey = match &id {
                                AgentIdentity::PublicKey { key, .. } => key.clone(),
                                AgentIdentity::Certificate { certificate, .. } => {
                                    russh::keys::PublicKey::new(
                                        certificate.public_key().clone(),
                                        "",
                                    )
                                }
                            };
                            if let Some(allowed) = &allowed_pub_blobs {
                                if !allowed.contains(&pubkey.public_key_base64()) {
                                    continue;
                                }
                            }
                            let hash_alg = resolve_rsa_hash(
                                handle,
                                cached_rsa_hash,
                                pubkey.algorithm().is_rsa(),
                            )
                            .await;
                            if matches!(&id, AgentIdentity::PublicKey { .. }) {
                                for cert in certificates
                                    .iter()
                                    .filter(|c| c.public_key() == pubkey.key_data())
                                {
                                    let mut signer = CertificateSigner {
                                        agent: &mut agent,
                                        identity: &id,
                                    };
                                    match handle
                                        .authenticate_certificate_with(
                                            &cfg.username,
                                            cert.clone(),
                                            hash_alg,
                                            &mut signer,
                                        )
                                        .await
                                    {
                                        Ok(AuthResult::Success) => return Ok(AuthStep::Success),
                                        Ok(AuthResult::Failure {
                                            remaining_methods,
                                            partial_success: true,
                                        }) => return Ok(AuthStep::Partial(remaining_methods)),
                                        Ok(AuthResult::Failure { .. }) => {}
                                        Err(e) => {
                                            warn!("ssh agent certificate attempt failed: {e}")
                                        }
                                    }
                                }
                            }
                            let res = match id {
                                AgentIdentity::PublicKey { key, .. } => {
                                    handle
                                        .authenticate_publickey_with(
                                            &cfg.username,
                                            key,
                                            hash_alg,
                                            &mut agent,
                                        )
                                        .await
                                }
                                AgentIdentity::Certificate { certificate, .. } => {
                                    handle
                                        .authenticate_certificate_with(
                                            &cfg.username,
                                            certificate,
                                            hash_alg,
                                            &mut agent,
                                        )
                                        .await
                                }
                            };
                            match res {
                                Ok(AuthResult::Success) => return Ok(AuthStep::Success),
                                Ok(AuthResult::Failure {
                                    remaining_methods,
                                    partial_success: true,
                                }) => return Ok(AuthStep::Partial(remaining_methods)),
                                Ok(AuthResult::Failure {
                                    remaining_methods, ..
                                }) => last_remaining = Some(remaining_methods),
                                Err(e) => warn!("ssh agent sign attempt failed: {e}"),
                            }
                        }
                    }
                    Err(e) => debug!("ssh agent request_identities failed: {e}"),
                }
            }
        }
    }

    // 2. Try configured / default private key files (+ OpenSSH certificates)
    for key_path in &cfg.identity_files {
        if !key_path.exists() {
            continue;
        }
        let loaded = match load_identity(
            key_path,
            creds.passphrase.as_deref(),
            interaction.as_ref(),
        )
        .await
        {
            Ok(l) => l,
            Err(e) => {
                warn!("skipping identity {}: {e}", key_path.display());
                continue;
            }
        };

        let key = Arc::new(loaded.key);
        let candidates = if cfg.certificate_files.is_empty() {
            loaded.certificate.as_slice()
        } else {
            certificates.as_slice()
        };
        for cert in candidates
            .iter()
            .filter(|c| c.public_key() == key.public_key().key_data())
        {
            let result = handle
                .authenticate_openssh_cert(&cfg.username, Arc::clone(&key), cert.clone())
                .await
                .map_err(map_russh_error)?;
            match from_auth_result(result) {
                AuthStep::Failed(_) => continue,
                step => return Ok(step),
            }
        }

        let hash_alg = resolve_rsa_hash(handle, cached_rsa_hash, key.algorithm().is_rsa()).await;
        let res = handle
            .authenticate_publickey(&cfg.username, PrivateKeyWithHashAlg::new(key, hash_alg))
            .await
            .map_err(map_russh_error)?;

        match res {
            AuthResult::Success => return Ok(AuthStep::Success),
            AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            } => return Ok(AuthStep::Partial(remaining_methods)),
            AuthResult::Failure {
                remaining_methods, ..
            } => last_remaining = Some(remaining_methods),
        }
    }

    Ok(AuthStep::Failed(last_remaining))
}

async fn try_keyboard_interactive(
    handle: &mut Handle<SshClientHandler>,
    cfg: &ResolvedSftpConfig,
    interaction: &Arc<dyn InteractionHandler>,
) -> CoreResult<AuthStep> {
    let mut resp = handle
        .authenticate_keyboard_interactive_start(&cfg.username, None)
        .await
        .map_err(map_russh_error)?;

    loop {
        match resp {
            KeyboardInteractiveAuthResponse::Success => return Ok(AuthStep::Success),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods,
                partial_success: true,
            } => return Ok(AuthStep::Partial(remaining_methods)),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods, ..
            } => return Ok(AuthStep::Failed(Some(remaining_methods))),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                let ui_prompts: Vec<KeyboardInteractivePrompt> = prompts
                    .into_iter()
                    .map(|p| KeyboardInteractivePrompt {
                        prompt: p.prompt,
                        echo: p.echo,
                    })
                    .collect();
                let answers = if ui_prompts.is_empty() {
                    Vec::new()
                } else {
                    interaction
                        .prompt_keyboard_interactive(&name, &instructions, ui_prompts)
                        .await?
                };
                resp = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(map_russh_error)?;
            }
        }
    }
}

async fn try_password(
    handle: &mut Handle<SshClientHandler>,
    cfg: &ResolvedSftpConfig,
    creds: &AuthCredentials,
    interaction: &Arc<dyn InteractionHandler>,
) -> CoreResult<AuthStep> {
    if let Some(pw) = &creds.password {
        let res = handle
            .authenticate_password(&cfg.username, pw)
            .await
            .map_err(map_russh_error)?;
        return Ok(from_auth_result(res));
    }

    match interaction
        .prompt_password(&cfg.username, &cfg.hostname)
        .await
    {
        Ok(pw) => {
            let res = handle
                .authenticate_password(&cfg.username, pw)
                .await
                .map_err(map_russh_error)?;
            Ok(from_auth_result(res))
        }
        Err(CoreError::AuthFailed(_)) => Ok(AuthStep::Failed(None)),
        Err(e) => Err(e),
    }
}

async fn resolve_rsa_hash(
    handle: &Handle<SshClientHandler>,
    cached: &mut Option<Option<HashAlg>>,
    is_rsa: bool,
) -> Option<HashAlg> {
    if !is_rsa {
        return None;
    }
    if let Some(v) = *cached {
        return v;
    }
    let negotiated = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten()
        .or(Some(HashAlg::Sha256));
    *cached = Some(negotiated);
    negotiated
}

fn load_allowed_pubkey_blobs(cfg: &ResolvedSftpConfig) -> Option<HashSet<String>> {
    if !cfg.identities_only {
        return None;
    }
    let mut set = HashSet::new();
    for path in &cfg.identity_files {
        let pub_path = PathBuf::from(format!("{}.pub", path.display()));
        let content = std::fs::read_to_string(&pub_path).ok().or_else(|| {
            // If user already passed `.pub` directly
            if path.extension().and_then(|e| e.to_str()) == Some("pub") {
                std::fs::read_to_string(path).ok()
            } else {
                None
            }
        });
        if let Some(text) = content {
            for line in text.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 2 {
                    if let Ok(pk) = parse_public_key_base64(parts[1]) {
                        set.insert(pk.public_key_base64());
                    }
                }
            }
        }
    }
    Some(set)
}

fn parse_method_kind(name: &str) -> Option<MethodKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "none" => Some(MethodKind::None),
        "publickey" => Some(MethodKind::PublicKey),
        "keyboard-interactive" => Some(MethodKind::KeyboardInteractive),
        "password" => Some(MethodKind::Password),
        "hostbased" => Some(MethodKind::HostBased),
        "gssapi-with-mic" => Some(MethodKind::GssapiWithMic),
        _ => None,
    }
}

fn from_auth_result(res: AuthResult) -> AuthStep {
    match res {
        AuthResult::Success => AuthStep::Success,
        AuthResult::Failure {
            remaining_methods,
            partial_success: true,
        } => AuthStep::Partial(remaining_methods),
        AuthResult::Failure {
            remaining_methods,
            partial_success: false,
        } => AuthStep::Failed(Some(remaining_methods)),
    }
}
