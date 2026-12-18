use core_model::{CoreError, CoreResult};
use std::collections::HashMap;
use std::sync::Mutex;

/// Credential storage abstraction for passwords and SSH key passphrases.
pub trait CredentialStore: Send + Sync {
    fn get_password(&self, account_key: &str) -> CoreResult<Option<String>>;
    fn set_password(&self, account_key: &str, secret: &str) -> CoreResult<()>;
    fn delete_password(&self, account_key: &str) -> CoreResult<()>;

    fn get_key_passphrase(&self, key_path: &str) -> CoreResult<Option<String>> {
        self.get_password(&format!("key:{key_path}"))
    }

    fn set_key_passphrase(&self, key_path: &str, passphrase: &str) -> CoreResult<()> {
        self.set_password(&format!("key:{key_path}"), passphrase)
    }

    fn delete_key_passphrase(&self, key_path: &str) -> CoreResult<()> {
        self.delete_password(&format!("key:{key_path}"))
    }
}

/// Builds a canonical Keychain account key for an SFTP host/user/port tuple.
pub fn sftp_account_key(host: &str, port: u16, username: &str) -> String {
    format!("sftp://{username}@{host}:{port}")
}

/// Builds a canonical Keychain account key for an S3 endpoint/access-key/port tuple.
pub fn s3_account_key(host: &str, port: u16, access_key: &str) -> String {
    format!("s3://{access_key}@{host}:{port}")
}

/// Ephemeral in-memory credential store (used in tests and headless non-Keychain environments).
#[derive(Debug, Default)]
pub struct MemoryCredentialStore {
    secrets: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryCredentialStore {
    fn get_password(&self, account_key: &str) -> CoreResult<Option<String>> {
        let guard = self
            .secrets
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        Ok(guard.get(account_key).cloned())
    }

    fn set_password(&self, account_key: &str, secret: &str) -> CoreResult<()> {
        let mut guard = self
            .secrets
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        guard.insert(account_key.to_string(), secret.to_string());
        Ok(())
    }

    fn delete_password(&self, account_key: &str) -> CoreResult<()> {
        let mut guard = self
            .secrets
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        guard.remove(account_key);
        Ok(())
    }
}

/// Native macOS Keychain storage backed by Security.framework.
#[cfg(target_os = "macos")]
pub struct MacOsKeychainStore {
    service: String,
}

#[cfg(target_os = "macos")]
impl MacOsKeychainStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }
}

#[cfg(target_os = "macos")]
impl Default for MacOsKeychainStore {
    fn default() -> Self {
        Self::new("io.mysftp.credentials")
    }
}

#[cfg(target_os = "macos")]
impl CredentialStore for MacOsKeychainStore {
    fn get_password(&self, account_key: &str) -> CoreResult<Option<String>> {
        use security_framework::passwords::get_generic_password;
        match get_generic_password(&self.service, account_key) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| CoreError::Store(format!("keychain utf8: {e}"))),
            Err(err) if err.code() == -25300 => Ok(None), // errSecItemNotFound
            Err(err) => Err(CoreError::Store(format!("keychain get: {err}"))),
        }
    }

    fn set_password(&self, account_key: &str, secret: &str) -> CoreResult<()> {
        use security_framework::passwords::set_generic_password;
        set_generic_password(&self.service, account_key, secret.as_bytes())
            .map_err(|e| CoreError::Store(format!("keychain set: {e}")))
    }

    fn delete_password(&self, account_key: &str) -> CoreResult<()> {
        use security_framework::passwords::delete_generic_password;
        match delete_generic_password(&self.service, account_key) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == -25300 => Ok(()),
            Err(err) => Err(CoreError::Store(format!("keychain delete: {err}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_credential_store_crud() {
        let store = MemoryCredentialStore::default();
        let key = sftp_account_key("example.com", 22, "alice");
        assert_eq!(store.get_password(&key).unwrap(), None);
        store.set_password(&key, "s3cr3t").unwrap();
        assert_eq!(store.get_password(&key).unwrap().as_deref(), Some("s3cr3t"));
        store.delete_password(&key).unwrap();
        assert_eq!(store.get_password(&key).unwrap(), None);
    }
}
