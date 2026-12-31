//! Generic credentials scoped to the signed-in Windows user on this machine.
use crate::CredentialStore;
use core_model::{CoreError, CoreResult};
use sha2::{Digest, Sha256};
use std::io;
use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
use windows_sys::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
    CredDeleteW, CredFree, CredReadW, CredWriteW,
};

#[derive(Default)]
pub struct WindowsCredentialStore;

fn target(account: &str) -> Vec<u16> {
    // Windows compares target names without case. Hash the exact account key so
    // e.g. two case-sensitive SFTP usernames never share the same password.
    format!(
        "io.mysftp.credentials:{:x}\0",
        Sha256::digest(account.as_bytes())
    )
    .encode_utf16()
    .collect()
}

fn missing_or_error() -> CoreResult<()> {
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
        Ok(())
    } else {
        Err(CoreError::Store(format!("Credential Manager: {err}")))
    }
}

impl CredentialStore for WindowsCredentialStore {
    fn get_password(&self, account_key: &str) -> CoreResult<Option<String>> {
        let name = target(account_key);
        let mut raw = std::ptr::null_mut();
        // SAFETY: name is NUL-terminated. On success Windows owns one allocation
        // containing the credential and its blob, valid until CredFree.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
            return missing_or_error().map(|()| None);
        }
        let bytes = unsafe {
            let cred = &*raw;
            let bytes = if cred.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(raw.cast());
            bytes
        };
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| CoreError::Store("Invalid credential encoding".into()))
    }

    fn set_password(&self, account_key: &str, secret: &str) -> CoreResult<()> {
        if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(CoreError::Store(format!(
                "Credential exceeds the Windows limit of {CRED_MAX_CREDENTIAL_BLOB_SIZE} bytes"
            )));
        }
        let mut name = target(account_key);
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlobSize: secret.len() as u32,
            CredentialBlob: secret.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: CredWriteW copies the input synchronously and does not mutate it.
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(CoreError::Store(format!(
                "Credential Manager: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    fn delete_password(&self, account_key: &str) -> CoreResult<()> {
        let name = target(account_key);
        // SAFETY: name is NUL-terminated and valid for the duration of this call.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            return missing_or_error();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_accounts_and_reject_oversize_instead_of_truncating() {
        assert_ne!(target("alice"), target("Alice"));
        assert_eq!(target("用户").last(), Some(&0));
        let long = "密".repeat(CRED_MAX_CREDENTIAL_BLOB_SIZE as usize / 3 + 1);
        assert!(WindowsCredentialStore.set_password("test", &long).is_err());
    }

    #[test]
    #[ignore = "requires a signed-in Windows user with access to Credential Manager"]
    fn round_trip_windows_credentials() {
        let key = format!("oreoterm-test:{}", uuid::Uuid::new_v4());
        let store = WindowsCredentialStore;
        assert_eq!(store.get_password(&key).unwrap(), None);
        store.set_password(&key, "测试🔑").unwrap();
        let saved = store.get_password(&key);
        store.delete_password(&key).unwrap();
        assert_eq!(saved.unwrap().as_deref(), Some("测试🔑"));
        assert_eq!(store.get_password(&key).unwrap(), None);
        store.delete_password(&key).unwrap();
    }
}
