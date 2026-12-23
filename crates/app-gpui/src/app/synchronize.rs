use super::*;
use core_transfer::{
    SyncAction, SyncCompareMode, SyncDirection, SyncOptions, SyncPlan, execute_sync, plan_sync,
};
use tokio_util::sync::CancellationToken;

pub(super) struct Review {
    local: PathBuf,
    remote: RemotePath,
    options: SyncOptions,
    plan: SyncPlan,
    choices: std::collections::HashMap<usize, SyncDirection>,
    selected: Vec<bool>,
}

fn describe(a: &SyncAction) -> String {
    match a {
        SyncAction::Upload { remote, .. } => format!("↑  {remote}"),
        SyncAction::Download { remote, .. } => format!("↓  {remote}"),
        SyncAction::MkdirLocal(p) => format!("↓  + {}/", p.display()),
        SyncAction::MkdirRemote(p) => format!("↑  + {p}/"),
        SyncAction::Conflict {
            remote,
            type_mismatch: true,
            ..
        } => tf!(
            "类型冲突，已跳过  {remote}",
            "Incompatible types, skipped  {remote}"
        ),
        SyncAction::Conflict { remote, .. } => tf!(
            "内容冲突，点击选择方向  {remote}",
            "Conflict, click to choose direction  {remote}"
        ),
        _ => String::new(),
    }
}

impl Review {
    fn toggle(&mut self, i: usize) {
        let on = !self.selected[i];
        let key = |a: &SyncAction| match a {
            SyncAction::Upload { remote, .. } | SyncAction::MkdirRemote(remote) => {
                Some((true, PathBuf::from(remote.as_str())))
            }
            SyncAction::Download { local, .. } | SyncAction::MkdirLocal(local) => {
                Some((false, local.clone()))
            }
            _ => None,
        };
        let Some((side, path)) = key(&self.plan.actions[i]) else {
            return;
        };
        for (a, selected) in self.plan.actions.iter().zip(&mut self.selected) {
            if let Some((other, p)) = key(a)
                && side == other
                && (if on {
                    path.starts_with(p)
                } else {
                    p.starts_with(&path)
                })
            {
                *selected = on;
            }
        }
    }

    fn file_details(
        &self,
        action: &SyncAction,
        local: &std::path::Path,
        remote: &RemotePath,
    ) -> Option<String> {
        let (left, right) = self.plan.metadata(action)?;
        let detail = |item: &core_transfer::sync::TreeItem| {
            let time = item
                .mtime
                .map(|date| {
                    date.with_timezone(&chrono::Local)
                        .format("%F %T")
                        .to_string()
                })
                .unwrap_or_else(|| "—".into());
            format!("{} B   {time}", item.size)
        };
        let (left, right) = (detail(left), detail(right));
        let local = local.display();
        Some(tf!(
            "本地  {local}\n{left}\n远端  {remote}\n{right}",
            "Local  {local}\n{left}\nRemote  {remote}\n{right}"
        ))
    }

    fn choose_conflict(
        index: usize,
        app: &mut MySftpApp,
        window: &mut Window,
        cx: &mut Context<MySftpApp>,
    ) {
        let Some(ModalState::Sync(review)) = &mut app.modal else {
            return;
        };
        let action = &review.plan.actions[index];
        let SyncAction::Conflict {
            local,
            remote,
            type_mismatch,
        } = action
        else {
            review.toggle(index);
            cx.notify();
            return;
        };
        if *type_mismatch {
            return;
        }
        let Some(detail) = review.file_details(action, local, remote) else {
            return;
        };
        let message = tf!(
            "{detail}\n选择方向后，将在同步时覆盖另一端。",
            "{detail}\nSync will replace the file on the other side."
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tf!("选择同步方向", "Choose sync direction"),
            Some(&message),
            &[&tf!("跳过", "Skip"), tr("上传"), tr("↓ 下载")],
            cx,
        );
        let expected = action.clone();
        cx.spawn(async move |this, cx| {
            let choice = answer.await.unwrap_or(0);
            let _ = this.update(cx, |s, cx| {
                if let Some(ModalState::Sync(r)) = &mut s.modal
                    && r.plan.actions.get(index) == Some(&expected)
                {
                    r.selected[index] = matches!(choice, 1 | 2);
                    if r.selected[index] {
                        r.choices.insert(
                            index,
                            if choice == 1 {
                                SyncDirection::Upload
                            } else {
                                SyncDirection::Download
                            },
                        );
                    } else {
                        r.choices.remove(&index);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render(&self, cx: &mut Context<MySftpApp>) -> gpui::Div {
        let count = self.selected.iter().filter(|x| **x).count();
        let rows = uniform_list(
            "sync-list",
            self.plan.actions.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(ModalState::Sync(review)) = &s.modal else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| {
                        let a = review.plan.actions.get(i)?;
                        let details = match a {
                            SyncAction::Upload { local, remote }
                            | SyncAction::Download { local, remote }
                            | SyncAction::Conflict {
                                local,
                                remote,
                                type_mismatch: false,
                            } => review.file_details(a, local, remote),
                            _ => None,
                        };
                        let mark = match review.choices.get(&i) {
                            Some(SyncDirection::Upload) => "☑ ↑",
                            Some(SyncDirection::Download) => "☑ ↓",
                            _ if review.selected[i] => "☑",
                            _ => "☐",
                        };
                        Some(
                            div()
                                .id(("item", i))
                                .cursor_pointer()
                                .h(px(26.))
                                .text_size(px(12.))
                                .truncate()
                                .child(format!("{mark}  {}", describe(a)))
                                .when_some(details, |d, text| {
                                    d.tooltip(crate::terminal::hint(text))
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, w, cx| {
                                        Self::choose_conflict(i, s, w, cx)
                                    }),
                                ),
                        )
                    })
                    .collect()
            }),
        );
        modal_card(tf!("同步预览 · 已选 {count} 项","Sync preview · {count} selected"),
            div().flex().flex_col().gap(px(8.)).text_size(px(12.))
            .child(format!("{}  ⇄  {}",self.local.display(), self.remote))
            .child(tf!("↑ 上传  ↓ 下载  + 新建目录。将覆盖选中的同名文件，不删除额外文件。","↑ Upload  ↓ Download  + New folder. Selected files replace existing ones. No deletions."))
            .child(rows.h(px(270.)).w_full()),
            tr("取消"),tr("同步"),cx.listener(|s,_,_,cx| {s.modal=None;cx.notify();}),
            cx.listener(|s,_,_,cx| s.execute_review(cx))).w(px(620.))
    }
}

impl MySftpApp {
    pub(super) fn sync_folder(
        &mut self,
        remote: RemotePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let bridge = self.bridge.clone();
        let Some(session) = bridge.current_session() else {
            return;
        };
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            &tf!(
                "与本地目录同步 {remote}",
                "Sync {remote} with a local folder"
            ),
            Some(&tf!(
                "双向同步优先使用较新的文件。时间接近且内容不同时，需手动选择方向。",
                "Two-way sync prefers newer files. Choose a direction for conflicting files with similar timestamps."
            )),
            &[
                tr("取消"),
                tr("上传"),
                tr("↓ 下载"),
                &tf!("双向同步", "Two-way"),
            ],
            cx,
        );
        let handle = self.window;
        let navigation = self.navigation;
        cx.spawn(async move |this, cx| {
            let direction = match answer.await {
                Ok(1) => SyncDirection::Upload,
                Ok(2) => SyncDirection::Download,
                Ok(3) => SyncDirection::Mirror,
                _ => return,
            };
            let Ok(prompt) = handle.update(cx, |_, w, cx| {
                w.prompt(
                    gpui::PromptLevel::Info,
                    &tf!("比较方式", "Compare files"),
                    Some(&tf!(
                        "标准模式对同名文件核对 SHA-256。完整校验还会在预览和执行时核对新增文件。两种方式都可能读取远端文件。",
                        "Standard checks SHA-256 for files present on both sides. Full checks also verify new files at preview and execution. Both may read remote files."
                    )),
                    &[tr("取消"), &tf!("标准", "Standard"), &tf!("完整 SHA-256", "Full SHA-256")],
                    cx,
                )
            }) else {
                return;
            };
            let compare = match prompt.await {
                Ok(1) => SyncCompareMode::SizeAndMtime,
                Ok(2) => SyncCompareMode::Checksum,
                _ => return,
            };
            let Ok(picker) = this.update(cx, |_, cx| {
                cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(tf!("预览差异", "Review changes").into()),
                })
            }) else {
                return;
            };
            let Ok(Ok(Some(mut paths))) = picker.await else {
                return;
            };
            let Some(local) = paths.pop() else { return };
            let options = SyncOptions {
                direction,
                compare,
                ..Default::default()
            };
            let Ok(true) = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &bridge) || s.navigation != navigation || s.connecting {
                    return false;
                }
                s.set_status(tf!("正在比较目录…", "Comparing folders…"), false, cx);
                true
            }) else {
                return;
            };
            let connection = bridge.clone();
            let result = bridge
                .rt
                .spawn(async move {
                    connection.check_mounted_paths(&local, &remote)?;
                    let mut plan = plan_sync(session.as_ref(), &local, &remote, &options).await?;
                    plan.actions.retain(|a| {
                        !matches!(
                            a,
                            SyncAction::Skip(_)
                                | SyncAction::DeleteLocal(_)
                                | SyncAction::DeleteRemote(_)
                        )
                    });
                    Ok::<_, core_model::CoreError>(Review {
                        local,
                        remote,
                        options,
                        selected: plan.actions.iter()
                            .map(|a| !matches!(a, SyncAction::Conflict { .. }))
                            .collect(),
                        plan,
                        choices: Default::default(),
                    })
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &bridge) || s.navigation != navigation || s.connecting || s.modal.is_some() {
                    return;
                }
                match result {
                    Ok(Ok(r)) if r.plan.actions.is_empty() => {
                        s.set_status(tf!("无需同步", "Already in sync"), false, cx)
                    }
                    Ok(Ok(r)) => {
                        s.modal = Some(ModalState::Sync(r));
                        s.set_status(tf!("请确认差异", "Review changes"), false, cx);
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    fn execute_review(&mut self, cx: &mut Context<Self>) {
        let Some(ModalState::Sync(r)) = self.modal.take() else {
            return;
        };
        cx.notify();
        let mut plan = r.plan;
        for (i, direction) in r.choices {
            plan.resolve(i, direction);
        }
        let mut selected = r.selected.into_iter();
        plan.actions.retain(|_| selected.next().unwrap_or(false));
        if plan.actions.is_empty() {
            return;
        }
        let bridge = self.bridge.clone();
        let Some(session) = bridge.current_session() else {
            return;
        };
        let navigation = self.navigation;
        self.set_status(tf!("正在同步…", "Synchronizing…"), false, cx);
        cx.spawn(async move |this, cx| {
            let manager = bridge.manager.clone();
            let connection = bridge.clone();
            let result = bridge
                .rt
                .spawn(async move {
                    connection.check_mounted_paths(&r.local, &r.remote)?;
                    execute_sync(
                        session.as_ref(),
                        &manager,
                        &plan,
                        &r.options,
                        None,
                        CancellationToken::new(),
                    )
                    .await
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &bridge) || s.navigation != navigation || s.connecting {
                    return;
                }
                match result {
                    Ok(Ok(report)) if !report.conflicts.is_empty() => {
                        let n = report.conflicts.len();
                        let first = report.conflicts[0].display();
                        s.set_status(
                            tf!(
                                "预览后有 {n} 项变化，已跳过。请重新比较目录 · {first}",
                                "Skipped {n} changes since preview. Compare again · {first}"
                            ),
                            true,
                            cx,
                        );
                    }
                    Ok(Ok(_)) => s.refresh_current(cx),
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }
}

#[test]
fn excluding_a_folder_excludes_descendants_but_not_similarly_named_siblings() {
    let mut r = Review {
        local: "/tmp".into(),
        remote: RemotePath::root(),
        options: Default::default(),
        choices: Default::default(),
        plan: {
            let mut p = SyncPlan::default();
            p.actions = vec![
                SyncAction::MkdirRemote("/a".into()),
                SyncAction::Upload {
                    local: "/tmp/a/file".into(),
                    remote: "/a/file".into(),
                },
                SyncAction::MkdirRemote("/ab".into()),
            ];
            p
        },
        selected: vec![true; 3],
    };
    r.toggle(0);
    assert_eq!(r.selected, [false, false, true]);
    r.toggle(1);
    assert_eq!(r.selected, [true, true, true]);
}
