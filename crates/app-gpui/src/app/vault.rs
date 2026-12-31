//! The Cryptomator desktop app owns vault creation, passwords and locking.
//! OreoTerm only receives a directory explicitly selected in the system picker.
use super::*;

fn unlocked_folder(path: PathBuf) -> std::io::Result<PathBuf> {
    let path = path.canonicalize()?;
    if !path.is_dir() {
        return Err(std::io::ErrorKind::NotADirectory.into());
    }
    for dir in path.ancestors() {
        for marker in ["vault.cryptomator", "masterkey.cryptomator"] {
            if dir.join(marker).try_exists()? {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    tf!(
                        "这是加密存储目录，请在 Cryptomator 中解锁并选择挂载后的目录。",
                        "This is encrypted storage. Unlock in Cryptomator and choose the mounted folder."
                    ),
                ));
            }
        }
    }
    Ok(path)
}

impl MySftpApp {
    pub(super) fn cryptomator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connecting {
            return;
        }
        let choice = window.prompt(
            gpui::PromptLevel::Info,
            "Cryptomator",
            Some(&tf!(
                "请在 Cryptomator 中创建或解锁保险库，然后返回这里选择挂载目录。传出文件是明文。完成传输后，请断开连接并在 Cryptomator 中锁定保险库。",
                "Create or unlock a vault in Cryptomator, then return here to select its mounted folder. Exported files are plaintext. After transfers finish, disconnect and lock the vault in Cryptomator."
            )),
            &[tr("取消"), &tf!("打开 Cryptomator", "Open Cryptomator"), &tf!("选择已解锁目录…", "Choose Unlocked Folder…")],
            cx,
        );
        let rt = self.bridge.rt.clone();
        cx.spawn(async move |this, cx| {
            match choice.await {
                Ok(1) => {
                    let result = rt.spawn_blocking(|| {
                        #[cfg(windows)]
                        {
                            let Some(root) = std::env::var_os("ProgramFiles") else { return false };
                            std::process::Command::new(PathBuf::from(root).join(r"Cryptomator\Cryptomator.exe"))
                                .spawn().is_ok()
                        }
                        #[cfg(not(windows))]
                        std::process::Command::new("/usr/bin/open")
                            .args(["-a", "Cryptomator"])
                            .output()
                            .is_ok_and(|out| out.status.success())
                    }).await;
                    let _ = this.update(cx, |s, cx| {
                        if matches!(result, Ok(true)) {
                            s.set_status(tf!("解锁后点击「Cryptomator… → 选择已解锁目录…」", "After unlocking, choose Cryptomator… → Choose Unlocked Folder…"), false, cx);
                        } else {
                            s.set_status(tf!("无法启动 Cryptomator，请确认已安装桌面应用。", "Could not launch Cryptomator. Check that the desktop app is installed."), true, cx);
                        }
                    });
                }
                Ok(2) => {
                    let _ = this.update(cx, |s, cx| s.pick_volume(true, cx));
                }
                _ => {}
            }
        }).detach();
    }

    pub(super) fn pick_volume(&mut self, vault: bool, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(if vault {
                tf!("选择已解锁目录", "Choose Unlocked Folder").into()
            } else {
                tf!("打开已挂载的目录", "Open Mounted Folder").into()
            }),
        });
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = picker.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let result = if vault {
                bridge
                    .rt
                    .spawn_blocking(move || unlocked_folder(path))
                    .await
                    .map_err(std::io::Error::other)
                    .and_then(|v| v)
            } else {
                Ok(path)
            };
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &bridge) || s.connecting {
                    return;
                }
                match result {
                    Ok(path) => s.open_external(String::new(), Some(path), RemotePath::root(), cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }
}

#[test]
fn vault_picker_rejects_encrypted_roots_descendants_and_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let cipher = tmp.path().join("vault");
    let child = cipher.join("d");
    let mount = tmp.path().join("mount");
    #[cfg(unix)]
    let alias = tmp.path().join("link");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::create_dir(&mount).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&child, &alias).unwrap();
    for marker in ["vault.cryptomator", "masterkey.cryptomator"] {
        let file = cipher.join(marker);
        std::fs::write(&file, b"fixture").unwrap();
        assert!(unlocked_folder(cipher.clone()).is_err());
        assert!(unlocked_folder(child.clone()).is_err());
        #[cfg(unix)]
        assert!(unlocked_folder(alias.clone()).is_err());
        assert!(unlocked_folder(file.clone()).is_err());
        assert_eq!(
            unlocked_folder(mount.clone()).unwrap(),
            mount.canonicalize().unwrap()
        );
        std::fs::remove_file(file).unwrap();
    }
}
