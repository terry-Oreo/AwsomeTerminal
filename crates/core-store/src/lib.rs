pub mod db;
pub mod duck_bookmark;
pub mod keychain;

pub use db::{AppStore, HistoryEntry, default_db_path};
pub use duck_bookmark::{export_duck_plist, import_duck_plist};
pub use keychain::{CredentialStore, MemoryCredentialStore, s3_account_key, sftp_account_key};

#[cfg(target_os = "macos")]
pub use keychain::MacOsKeychainStore;

#[cfg(windows)]
mod windows_credentials;

#[cfg(target_os = "macos")]
pub use keychain::MacOsKeychainStore as NativeCredentialStore;
#[cfg(not(any(windows, target_os = "macos")))]
pub use keychain::MemoryCredentialStore as NativeCredentialStore;
#[cfg(windows)]
pub use windows_credentials::WindowsCredentialStore as NativeCredentialStore;
