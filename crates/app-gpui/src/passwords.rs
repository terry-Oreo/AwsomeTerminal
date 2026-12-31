//! Opt-in SSH bookmark passwords. A new password gets a fresh Keychain item,
//! so a failed database write never overwrites a working credential.
use crate::i18n::tr;
use core_model::{CoreError, CoreResult, ProtocolKind, SftpProfile, bookmark::SavedLogin};
use core_store::{AppStore, CredentialStore};
use proto_sftp::ResolvedSftpConfig;
use uuid::Uuid;

pub fn keychain() -> impl CredentialStore {
    core_store::NativeCredentialStore::default()
}

fn account(p: &SftpProfile) -> Option<String> {
    let login = p.ssh_login.as_ref()?;
    Some(format!("ssh-bookmark:{}:{}", p.id, login.id))
}

fn matches_target(p: &SftpProfile) -> CoreResult<bool> {
    let Some(login) = &p.ssh_login else {
        return Ok(false);
    };
    if p.protocol != ProtocolKind::Sftp || p.ssh_key_only() {
        return Ok(false);
    }
    let target = ResolvedSftpConfig::from_profile(p)?;
    Ok(login.host == target.hostname && login.port == target.port && login.user == target.username)
}

pub fn read(p: &SftpProfile, store: &dyn CredentialStore) -> CoreResult<Option<String>> {
    if matches_target(p)? {
        store.get_password(&account(p).unwrap())
    } else {
        Ok(None)
    }
}

pub fn stage(
    p: &mut SftpProfile,
    store: &dyn CredentialStore,
    password: &str,
) -> CoreResult<String> {
    if p.ssh_key_only() {
        return Err(CoreError::Config(tr("仅密钥 / 证书模式请留空密码").into()));
    }
    if p.protocol != ProtocolKind::Sftp
        || password.is_empty()
        || password.contains(['\n', '\r', '\0'])
    {
        return Err(CoreError::Config(tr("密码不能包含换行或空字符").into()));
    }
    let cfg = ResolvedSftpConfig::from_profile(p)?;
    p.ssh_login = Some(SavedLogin {
        id: Uuid::new_v4(),
        host: cfg.hostname,
        port: cfg.port,
        user: cfg.username,
    });
    let key = account(p).unwrap();
    store.set_password(&key, password)?;
    Ok(key)
}

pub fn save(
    db: &AppStore,
    store: &dyn CredentialStore,
    p: &mut SftpProfile,
    group: Option<i64>,
    password: &str,
    forget: bool,
) -> CoreResult<()> {
    let old = db.get_bookmark(p.id)?;
    let previous = old.as_ref().and_then(account);
    if forget || p.ssh_key_only() || p.protocol != ProtocolKind::Sftp {
        p.ssh_login = None;
    } else if !password.is_empty() {
        stage(p, store, password)?;
    } else if p.ssh_login.is_some()
        && (!matches_target(p)?
            || previous != account(p)
            || old.as_ref().is_none_or(|old| {
                old.host != p.host || old.username != p.username || old.port != p.port
            }))
    {
        return Err(CoreError::Config(
            tr("主机、端口或用户已改变，请重新输入密码或选择忘记。").into(),
        ));
    }
    let current = account(p);
    if let Err(err) = db.save_grouped_bookmark(p, group) {
        if let Some(key) = current.filter(|_| !password.is_empty()) {
            store.delete_password(&key)?;
        }
        return Err(err);
    }
    if previous != current
        && let Some(key) = previous
    {
        store.delete_password(&key)?;
    }
    Ok(())
}

pub fn delete(db: &AppStore, store: &dyn CredentialStore, id: Uuid) -> CoreResult<bool> {
    if let Some(key) = db.get_bookmark(id)?.as_ref().and_then(account) {
        store.delete_password(&key)?;
    }
    db.delete_bookmark(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_store::MemoryCredentialStore;

    #[test]
    fn switching_to_keys_forgets_password_only_after_successful_save() {
        let db = AppStore::open_in_memory().unwrap();
        let keys = MemoryCredentialStore::default();
        let mut p = SftpProfile::new("lab");
        p.use_ssh_config = false;
        save(&db, &keys, &mut p, None, "synthetic", false).unwrap();
        let key = account(&p).unwrap();
        p.set_ssh_key_only(true);
        assert_eq!(read(&p, &keys).unwrap(), None);
        assert!(stage(&mut p, &keys, "unused").is_err());
        assert!(save(&db, &keys, &mut p, Some(-1), "", false).is_err());
        assert_eq!(
            keys.get_password(&key).unwrap().as_deref(),
            Some("synthetic")
        );
        save(&db, &keys, &mut p, None, "", false).unwrap();
        let saved = db.get_bookmark(p.id).unwrap().unwrap();
        assert!(saved.ssh_key_only());
        assert!(saved.ssh_login.is_none());
        assert_eq!(keys.get_password(&key).unwrap(), None);
        p.set_ssh_key_only(false);
        save(&db, &keys, &mut p, None, "", false).unwrap();
        assert!(!db.get_bookmark(p.id).unwrap().unwrap().ssh_key_only());
    }

    #[test]
    fn bookmark_password_lifecycle_isolated_by_id_and_destination() {
        let db = AppStore::open_in_memory().unwrap();
        let keys = MemoryCredentialStore::default();
        let mut p = SftpProfile::new("host.test");
        p.use_ssh_config = false;
        p.username = Some("demo".into());
        save(&db, &keys, &mut p, None, " demo-secret ", false).unwrap();
        let saved = db.get_bookmark(p.id).unwrap().unwrap();
        assert!(
            !serde_json::to_string(&saved)
                .unwrap()
                .contains("demo-secret")
        );
        assert_eq!(
            read(&saved, &keys).unwrap().as_deref(),
            Some(" demo-secret ")
        );
        let mut other = saved.clone();
        other.id = Uuid::new_v4();
        assert_eq!(read(&other, &keys).unwrap(), None);
        p.nickname = "new".into();
        save(&db, &keys, &mut p, None, "", false).unwrap();
        p.port = Some(2222);
        assert_eq!(read(&p, &keys).unwrap(), None);
        assert!(save(&db, &keys, &mut p, None, "", false).is_err());
        assert!(save(&db, &keys, &mut p, Some(-1), "temp", false).is_err());
        assert_eq!(read(&p, &keys).unwrap(), None);
        assert_eq!(
            read(&saved, &keys).unwrap().as_deref(),
            Some(" demo-secret ")
        );
        save(&db, &keys, &mut p, None, "new password", false).unwrap();
        assert_eq!(read(&saved, &keys).unwrap(), None);
        let key = account(&p).unwrap();
        save(&db, &keys, &mut p, None, "", true).unwrap();
        assert_eq!(keys.get_password(&key).unwrap(), None);
        save(&db, &keys, &mut p, None, "again", false).unwrap();
        delete(&db, &keys, p.id).unwrap();
        assert_eq!(read(&p, &keys).unwrap(), None);
    }
}
