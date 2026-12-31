use super::*;

// The transfer queue uses the entry's name as the local basename and its
// independent remote path as the download source. Only change this task's copy.
fn set_save_as_name(entry: &mut FileEntry, path: &std::path::Path) {
    entry.name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
}

impl MySftpApp {
    pub(crate) fn reconnect_transfer(
        &mut self,
        request: &crate::activity::ReconnectTransfer,
        cx: &mut Context<Self>,
    ) {
        self.retry_after_connect = Some(request.record.clone());
        if let Some(profile) = &request.profile {
            self.connect_profile(profile.clone(), cx);
        } else {
            self.toggle_bookmarks(cx);
            self.exchange_notice = Some((
                tf!(
                    "请选择重试使用的书签，也可关闭后输入服务器地址。连接后会再次确认。",
                    "Choose a bookmark, or close and enter a server address. Confirm the transfer after connection."
                ),
                false,
            ));
        }
    }

    // Authentication may take time. Bind the prompt and transfer to exactly
    // this authenticated session, even if the tab changes before the reply.
    pub(super) fn confirm_retry(&self, record: core_model::TransferRecord, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let Some(profile) = bridge.active_profile() else {
            return;
        };
        let window = self.window;
        let detail = crate::activity::retry_detail(&record, Some(&profile));
        let changed = Some(profile.id) != record.bookmark_id;
        let title = if changed {
            tf!(
                "原连接不可用，确认改用此连接并重试？",
                "Original connection unavailable. Retry with this connection?"
            )
        } else {
            tf!(
                "已重新连接，确认重试传输？",
                "Reconnected. Retry this transfer?"
            )
        };
        cx.spawn(async move |this, cx| {
            let Ok(answer) = window.update(cx, |_, w, cx| {
                w.prompt(
                    gpui::PromptLevel::Warning,
                    &title,
                    Some(&detail),
                    &[
                        gpui::PromptButton::cancel(tr("取消")),
                        gpui::PromptButton::new(tf!("重试", "Retry")),
                    ],
                    cx,
                )
            }) else {
                return;
            };
            if answer.await != Ok(1)
                || this.update(cx, |s, _| Arc::ptr_eq(&s.bridge, &bridge)).ok() != Some(true)
            {
                return;
            }
            let connection = bridge.clone();
            let result = bridge
                .rt
                .spawn(async move {
                    // A replacement is explicit. The transfer manager still verifies
                    // the authenticated bookmark and the original task ID.
                    connection.retry_file(record, profile.id).await
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &bridge) {
                    return;
                }
                match result {
                    Ok(Ok(())) => {
                        s.set_status(tf!("重试成功", "Retry completed"), false, cx);
                        s.refresh_current(cx);
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    pub(crate) fn upload_local_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.upload_to(paths, self.browser.current_dir.clone(), cx);
    }

    pub(crate) fn upload_to(
        &mut self,
        paths: Vec<PathBuf>,
        target_dir: RemotePath,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        if self.bridge.current_session().is_none() {
            self.set_status(tr("请先连接服务器后再拖入上传"), true, cx);
            return;
        }
        self.context_menu = None;
        let bridge = Arc::clone(&self.bridge);
        let navigation = self.navigation;
        let mut names = std::collections::HashSet::new();
        if paths.iter().any(|p| {
            p.file_name()
                .is_none_or(|n| !names.insert(n.to_string_lossy().to_lowercase()))
        }) {
            self.set_status(
                tf!(
                    "请分别上传同名项目",
                    "Upload items with duplicate names separately."
                ),
                true,
                cx,
            );
            return;
        }
        // In-flight transfers are represented by the workspace toolbar badge.
        cx.spawn(async move |this, cx| {
            let rt = Arc::clone(&bridge.rt);
            let connection = bridge.clone();
            let destination = target_dir.clone();
            let res = rt
                .spawn(crate::conflicts::batch(true, async move {
                    let jobs = paths
                        .into_iter()
                        .map(|local| connection.upload_local_path(local, &destination))
                        .collect();
                    let (done, error) = connection.manager.run_batch(jobs).await;
                    (done.len(), error)
                }))
                .await;
            let _ = this.update(cx, |app, cx| {
                if !Arc::ptr_eq(&app.bridge, &bridge)
                    || navigation != app.navigation
                    || app.connecting
                {
                    return;
                }
                match res {
                    Ok((uploaded, None)) => {
                        app.set_status(
                            tf!(
                                "上传已处理 {uploaded} 项",
                                "Processed {uploaded} upload items"
                            ),
                            false,
                            cx,
                        );
                        if app.browser.current_dir == target_dir {
                            app.refresh_current(cx);
                        }
                    }
                    Ok((uploaded, Some(e))) => {
                        app.set_status(
                            tf!(
                                "上传已处理 {uploaded} 项，失败: {e}",
                                "Processed {uploaded} upload items. Error: {e}"
                            ),
                            true,
                            cx,
                        );
                    }
                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn choose_download(&mut self, entries: Vec<FileEntry>, cx: &mut Context<Self>) {
        self.context_menu = None;
        let bridge = self.bridge.clone();
        if entries.len() == 1 && !entries[0].is_dir_or_link_to_dir() {
            let suggested = core_transfer::valid_local_name(&entries[0].name)
                .then_some(entries[0].name.as_str());
            let picker = cx.prompt_for_new_path(&BackendBridge::download_folder(), suggested);
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(path))) = picker.await {
                    let _ = this.update(cx, |s, cx| {
                        if Arc::ptr_eq(&bridge, &s.bridge) {
                            s.download_entries(entries, Some(path), cx);
                        }
                    });
                }
            })
            .detach();
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tf!("选择下载目录", "Select download folder").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picker.await
                && let Some(folder) = paths.pop()
            {
                let _ = this.update(cx, |s, cx| {
                    if entries.is_empty() {
                        match BackendBridge::set_download_folder(&folder) {
                            Ok(()) => s.set_status(
                                tf!("下载目录 {}", "Download folder {}", folder.display()),
                                false,
                                cx,
                            ),
                            Err(e) => s.set_status(e.to_string(), true, cx),
                        }
                    } else if Arc::ptr_eq(&bridge, &s.bridge) {
                        s.download_entries(entries, Some(folder), cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn download_entries(
        &mut self,
        mut entries: Vec<FileEntry>,
        destination: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let bridge = self.bridge.clone();
        let count = entries.len();
        let save_as = if let ([entry], Some(path)) = (entries.as_mut_slice(), destination.as_ref())
            && !entry.is_dir_or_link_to_dir()
        {
            set_save_as_name(entry, path);
            true
        } else {
            false
        };
        if entries
            .iter()
            .any(|e| !core_transfer::valid_local_name(&e.name))
        {
            self.set_status(
                tf!(
                    "文件名在本机无效，请使用「另存为」指定有效名称",
                    "Invalid local filename. Use Save As to choose a different name."
                ),
                true,
                cx,
            );
            return;
        }
        let navigation = self.navigation;
        // Recursive matches can have the same basename in different folders.
        let mut names = std::collections::HashSet::new();
        if (cfg!(windows) || self.browser.recursive())
            && entries.iter().any(|e| !names.insert(e.name.to_lowercase()))
        {
            self.set_status(
                tf!(
                    "同名项目请分别下载到不同目录",
                    "Download items with the same name to separate folders"
                ),
                true,
                cx,
            );
            return;
        }
        cx.spawn(async move |this, cx| {
            let connection = bridge.clone();
            let res = bridge
                .rt
                .spawn(crate::conflicts::batch(false, async move {
                    let base = destination.unwrap_or_else(BackendBridge::download_folder);
                    let jobs = entries
                        .iter()
                        .map(|entry| {
                            let dest = if save_as {
                                base.clone()
                            } else {
                                base.join(&entry.name)
                            };
                            connection.download_to(entry, dest)
                        })
                        .collect();
                    connection.manager.run_batch(jobs).await
                }))
                .await;
            let _ = this.update(cx, |app, cx| {
                if !Arc::ptr_eq(&app.bridge, &bridge)
                    || navigation != app.navigation
                    || app.connecting
                {
                    return;
                }
                match res {
                    Ok((done, None)) if count == 1 => app.set_status(
                        tf!(
                            "下载处理完毕: {}",
                            "Download processed: {}",
                            done[0].display()
                        ),
                        false,
                        cx,
                    ),
                    Ok((_, None)) => app.set_status(
                        tf!("已处理 {count} 项", "Processed {count} items"),
                        false,
                        cx,
                    ),
                    Ok((done, Some(e))) => app.set_status(
                        tf!(
                            "下载已处理 {} 项，失败: {e}",
                            "Processed {} download items. Error: {e}",
                            done.len()
                        ),
                        true,
                        cx,
                    ),
                    Err(e) => app.set_status(tf!("任务失败: {e}", "Task failed: {e}"), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn pick_and_upload_local_file(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        let target = self.browser.current_dir.clone();
        let bridge = self.bridge.clone();
        let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some(tr("上传").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = selection.await {
                let _ = this.update(cx, |app, cx| {
                    if Arc::ptr_eq(&app.bridge, &bridge) {
                        app.upload_to(paths, target, cx);
                    }
                });
            }
        })
        .detach();
    }
}

#[test]
fn save_as_keeps_the_original_remote_path() {
    let mut entry = FileEntry {
        path: RemotePath::new("/reports/12:30.txt"),
        name: "12:30.txt".into(),
        kind: FileKind::File,
        metadata: Default::default(),
        resolved_kind: None,
    };
    set_save_as_name(&mut entry, std::path::Path::new("downloads/12-30.txt"));
    assert_eq!(entry.name, "12-30.txt");
    assert_eq!(entry.path.as_str(), "/reports/12:30.txt");
    assert!(core_transfer::valid_local_name(&entry.name));
}
