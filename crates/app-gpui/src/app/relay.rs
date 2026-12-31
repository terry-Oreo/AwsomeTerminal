use super::*;
use core_model::{ConflictPolicy, CoreError, CoreResult, TransferOptions};
use core_proto::ProtocolSession;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(super) struct Clipboard {
    source: std::sync::Weak<BackendBridge>,
    entries: Vec<FileEntry>,
}
impl gpui::Global for Clipboard {}

fn valid_name(name: &str) -> CoreResult<()> {
    if core_transfer::valid_local_name(name) {
        Ok(())
    } else {
        Err(CoreError::InvalidPath(name.into()))
    }
}

// Staged files must not appear as resumable bookmarks after cleanup.
async fn stage(
    bridge: &BackendBridge,
    session: &dyn ProtocolSession,
    entry: &FileEntry,
) -> CoreResult<(tempfile::TempDir, PathBuf)> {
    valid_name(&entry.name)?;
    let temp = tempfile::Builder::new().prefix("OreoTerm-").tempdir()?;
    let path = temp.path().join(&entry.name);
    let manager = bridge
        .manager
        .for_connection(tr("下载临时副本"), bridge.interaction.clone());
    let opts = TransferOptions {
        preserve_permissions: false,
        ..Default::default()
    };
    manager
        .download_file(
            session,
            &entry.path,
            &path,
            &opts,
            None,
            CancellationToken::new(),
        )
        .await?;
    Ok((temp, path))
}

async fn relay(
    source: Arc<BackendBridge>,
    target: Arc<BackendBridge>,
    folder: RemotePath,
    entries: Vec<FileEntry>,
) -> CoreResult<()> {
    let src = source
        .current_session()
        .ok_or_else(|| CoreError::Disconnected("source".into()))?;
    let dst = target
        .current_session()
        .ok_or_else(|| CoreError::Disconnected("target".into()))?;
    let manager = target
        .manager
        .for_connection(tr("跨连接复制"), target.interaction.clone());
    let opts = TransferOptions {
        conflict_policy: ConflictPolicy::Ask,
        preserve_permissions: false,
        ..Default::default()
    };
    let mut pending: Vec<_> = entries.into_iter().map(|e| (e, folder.clone())).collect();
    // Build the complete plan first so copying into a descendant on the same
    // physical host cannot recursively discover the new destination.
    let mut plan = Vec::new();
    while let Some((entry, parent)) = pending.pop() {
        valid_name(&entry.name)?;
        let dest = parent.join(&entry.name);
        if entry.kind == FileKind::Directory {
            for child in src.list(&entry.path).await? {
                if child.path != entry.path.join(&child.name) {
                    return Err(CoreError::InvalidPath(child.path.to_string()));
                }
                pending.push((child, dest.clone()));
            }
        } else if !entry.is_file() {
            return Err(CoreError::Unsupported(entry.path.to_string()));
        }
        plan.push((entry, dest));
    }
    for (entry, dest) in plan {
        if entry.kind == FileKind::Directory {
            dst.mkdir_all(&dest, None).await?;
        } else {
            let (_temp, path) = stage(&source, src.as_ref(), &entry).await?;
            manager
                .upload_file(
                    dst.as_ref(),
                    &path,
                    &dest,
                    &opts,
                    None,
                    CancellationToken::new(),
                )
                .await?;
        }
    }
    Ok(())
}

impl MySftpApp {
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let entries = self.browser.selected_entries();
        if entries.is_empty() {
            return;
        }
        cx.set_global(Clipboard {
            source: Arc::downgrade(&self.bridge),
            entries,
        });
        self.set_status(
            tf!(
                "切换到目标标签后选择「粘贴到当前目录」",
                "Choose Paste in Current Folder in the target tab"
            ),
            false,
            cx,
        );
    }

    pub(super) fn paste_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(clip) = cx.try_global::<Clipboard>().cloned() else {
            return;
        };
        let Some(source) = clip.source.upgrade() else {
            self.set_status(tf!("原连接已关闭", "Source connection closed"), true, cx);
            return;
        };
        let target = self.bridge.clone();
        if Arc::ptr_eq(&source, &target) {
            self.set_status(
                tf!("请切换到另一连接标签", "Switch to another connection tab"),
                true,
                cx,
            );
            return;
        }
        let dir = self.browser.current_dir.clone();
        let host = |bridge: &BackendBridge| {
            bridge
                .active_profile()
                .map(|p| format!("{}:{}", p.host, p.effective_port()))
                .or_else(|| bridge.external_label())
                .unwrap_or_default()
        };
        let detail = format!("{} → {}  {dir}", host(&source), host(&target));
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            &tf!(
                "经本机逐文件中转 {} 项？",
                "Relay {} items via this Mac?",
                clip.entries.len()
            ),
            Some(&detail),
            &[tr("取消"), tr("复制")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let result = target
                .rt
                .spawn(crate::conflicts::batch(
                    true,
                    relay(source, target.clone(), dir, clip.entries),
                ))
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &target) {
                    return;
                }
                match result {
                    Ok(Ok(())) => s.refresh_current(cx),
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn quick_look(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let entries = self.browser.selected_entries();
        let [entry] = entries.as_slice() else { return };
        if !entry.is_file() {
            return;
        }
        if cfg!(windows) {
            return self.preview_file(entry.clone(), cx);
        }
        let entry = entry.clone();
        let bridge = self.bridge.clone();
        let Some(session) = bridge.current_session() else {
            return;
        };
        self.set_status(tf!("正在准备快速查看…", "Preparing Quick Look…"), false, cx);
        cx.spawn(async move |this, cx| {
            let rt = bridge.rt.clone();
            let result = rt
                .spawn(async move {
                    let (_temp, path) = stage(&bridge, session.as_ref(), &entry).await?;
                    let status = tokio::process::Command::new("/usr/bin/qlmanage")
                        .arg("-p")
                        .arg(path)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .await?;
                    if !status.success() {
                        return Err(CoreError::Other(status.to_string()));
                    }
                    Ok::<_, CoreError>(())
                })
                .await;
            let _ = this.update(cx, |s, cx| match result {
                Ok(Ok(())) => s.set_status("", false, cx),
                Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                Err(e) => s.set_status(e.to_string(), true, cx),
            });
        })
        .detach();
    }
}

#[test]
fn staging_never_accepts_a_path_as_a_filename() {
    for invalid in ["", "..", "../x", "/x", "a/b"] {
        assert!(valid_name(invalid).is_err());
    }
    assert!(valid_name("文件.pdf").is_ok());
}
