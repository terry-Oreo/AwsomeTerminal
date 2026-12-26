use async_trait::async_trait;
use core_model::{ConflictPolicy, CoreError, CoreResult, RemotePath};
use std::path::PathBuf;

/// Host key verification status reported to the UI/user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyStatus {
    Unknown,
    Changed { line: usize },
}

/// Information presented to the user when a host key needs approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyPrompt {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint_sha256: String,
    pub public_key_openssh: String,
    pub status: HostKeyStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyDecision {
    AcceptOnce,
    AcceptAndSave,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardInteractivePrompt {
    pub prompt: String,
    pub echo: bool,
}

#[derive(Debug, Clone)]
pub struct ConflictContext {
    pub local_path: PathBuf,
    pub remote_path: RemotePath,
    pub local_size: Option<u64>,
    pub remote_size: Option<u64>,
    pub local_mtime: Option<i64>,
    pub remote_mtime: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    Overwrite,
    Resume,
    Skip,
    Rename,
    Cancel,
}

impl From<ConflictPolicy> for ConflictResolution {
    fn from(value: ConflictPolicy) -> Self {
        match value {
            ConflictPolicy::Overwrite => Self::Overwrite,
            ConflictPolicy::Resume => Self::Resume,
            ConflictPolicy::Skip => Self::Skip,
            ConflictPolicy::Rename => Self::Rename,
            ConflictPolicy::CompareNewer | ConflictPolicy::CompareSize | ConflictPolicy::Ask => {
                Self::Overwrite
            }
        }
    }
}

/// Interactive callbacks implemented by CLI or GPU UI layers.
#[async_trait]
pub trait InteractionHandler: Send + Sync {
    async fn verify_host_key(&self, prompt: HostKeyPrompt) -> CoreResult<HostKeyDecision>;

    async fn prompt_password(&self, username: &str, host: &str) -> CoreResult<String>;

    async fn prompt_passphrase(&self, key_path: &str) -> CoreResult<String>;

    async fn prompt_keyboard_interactive(
        &self,
        name: &str,
        instructions: &str,
        prompts: Vec<KeyboardInteractivePrompt>,
    ) -> CoreResult<Vec<String>>;

    async fn resolve_conflict(&self, ctx: ConflictContext) -> CoreResult<ConflictResolution>;

    /// An interactive Resume decision never authorizes an unverified overwrite.
    async fn confirm_restart(
        &self,
        _local: &std::path::Path,
        _remote: &RemotePath,
    ) -> CoreResult<bool> {
        Ok(false)
    }
}

/// Configurable non-interactive handler useful for CLI flags, automation, and tests.
#[derive(Debug, Clone, Default)]
pub struct NonInteractiveHandler {
    pub accept_unknown_host_keys: bool,
    pub save_unknown_host_keys: bool,
    pub accept_changed_host_keys: bool,
    pub password: Option<String>,
    pub passphrase: Option<String>,
    pub keyboard_interactive_answers: Vec<String>,
    pub default_conflict_resolution: Option<ConflictResolution>,
}

impl NonInteractiveHandler {
    pub fn tofu() -> Self {
        Self {
            accept_unknown_host_keys: true,
            save_unknown_host_keys: true,
            ..Default::default()
        }
    }

    pub fn strict() -> Self {
        Self::default()
    }
}

#[async_trait]
impl InteractionHandler for NonInteractiveHandler {
    async fn verify_host_key(&self, prompt: HostKeyPrompt) -> CoreResult<HostKeyDecision> {
        match prompt.status {
            HostKeyStatus::Unknown => {
                if !self.accept_unknown_host_keys {
                    Ok(HostKeyDecision::Reject)
                } else if self.save_unknown_host_keys {
                    Ok(HostKeyDecision::AcceptAndSave)
                } else {
                    Ok(HostKeyDecision::AcceptOnce)
                }
            }
            HostKeyStatus::Changed { .. } => {
                if self.accept_changed_host_keys {
                    Ok(HostKeyDecision::AcceptOnce)
                } else {
                    Ok(HostKeyDecision::Reject)
                }
            }
        }
    }

    async fn prompt_password(&self, _username: &str, _host: &str) -> CoreResult<String> {
        self.password
            .clone()
            .ok_or_else(|| CoreError::AuthFailed("no password available".into()))
    }

    async fn prompt_passphrase(&self, _key_path: &str) -> CoreResult<String> {
        self.passphrase
            .clone()
            .ok_or_else(|| CoreError::AuthFailed("no key passphrase available".into()))
    }

    async fn prompt_keyboard_interactive(
        &self,
        _name: &str,
        _instructions: &str,
        prompts: Vec<KeyboardInteractivePrompt>,
    ) -> CoreResult<Vec<String>> {
        if prompts.is_empty() {
            return Ok(Vec::new());
        }
        if self.keyboard_interactive_answers.len() >= prompts.len() {
            return Ok(self.keyboard_interactive_answers[..prompts.len()].to_vec());
        }
        if let Some(pw) = &self.password {
            if prompts.len() == 1 {
                return Ok(vec![pw.clone()]);
            }
        }
        Err(CoreError::AuthFailed(
            "keyboard-interactive answers not provided".into(),
        ))
    }

    async fn resolve_conflict(&self, _ctx: ConflictContext) -> CoreResult<ConflictResolution> {
        Ok(self
            .default_conflict_resolution
            .unwrap_or(ConflictResolution::Overwrite))
    }
}
