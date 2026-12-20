use super::*;
use core_transfer::{SyncAction, SyncDirection, SyncOptions, SyncPlan, execute_sync, plan_sync};
use tokio_util::sync::CancellationToken;

pub(super) struct Review {
    local: PathBuf,
    remote: RemotePath,
    options: SyncOptions,
    actions: Vec<SyncAction>,
    selected: Vec<bool>,
}

fn describe(a: &SyncAction) -> String {
    match a {
        SyncAction::Upload { remote, .. } => format!("↑  {remote}"),
        SyncAction::Download { remote, .. } => format!("↓  {remote}"),
        SyncAction::MkdirLocal(p) => format!("↓  + {}/", p.display()),
        SyncAction::MkdirRemote(p) => format!("↑  + {p}/"),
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
        let Some((side, path)) = key(&self.actions[i]) else {
            return;
        };
        for (a, selected) in self.actions.iter().zip(&mut self.selected) {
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

    pub(super) fn render(&self, cx: &mut Context<MySftpApp>) -> gpui::Div {
        let count = self.selected.iter().filter(|x| **x).count();
        let rows = uniform_list(
            "sync-list",
            self.actions.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(ModalState::Sync(review)) = &s.modal else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| {
                        let a = review.actions.get(i)?;
                        let mark = if review.selected[i] { "☑" } else { "☐" };
                        Some(
                            div()
                                .id(("item", i))
                                .cursor_pointer()
                                .h(px(26.))
                                .text_size(px(12.))
                                .truncate()
                                .child(format!("{mark}  {}", describe(a)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, _, cx| {
                                        if let Some(ModalState::Sync(r)) = &mut s.modal {
                                            r.toggle(i);
                                            cx.notify();
                                        }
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
                "按大小和修改时间比较，双向同步优先使用较新的文件。",
                "Compare size and modification time. Two-way sync prefers newer files."
            )),
            &[
                tr("取消"),
                tr("上传"),
                tr("↓ 下载"),
                &tf!("双向同步", "Two-way"),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let direction = match answer.await {
                Ok(1) => SyncDirection::Upload,
                Ok(2) => SyncDirection::Download,
                Ok(3) => SyncDirection::Mirror,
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
                ..Default::default()
            };
            let _ = this.update(cx, |s, cx| {
                s.set_status(tf!("正在比较目录…", "Comparing folders…"), false, cx)
            });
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
                        selected: vec![true; plan.actions.len()],
                        actions: plan.actions,
                    })
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&s.bridge, &bridge) || s.modal.is_some() {
                    return;
                }
                match result {
                    Ok(Ok(r)) if r.actions.is_empty() => {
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
        let plan = SyncPlan {
            actions: r
                .actions
                .into_iter()
                .zip(r.selected)
                .filter_map(|(a, yes)| yes.then_some(a))
                .collect(),
        };
        if plan.actions.is_empty() {
            return;
        }
        let bridge = self.bridge.clone();
        let Some(session) = bridge.current_session() else {
            return;
        };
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
                if !Arc::ptr_eq(&s.bridge, &bridge) {
                    return;
                }
                match result {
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
        actions: vec![
            SyncAction::MkdirRemote("/a".into()),
            SyncAction::Upload {
                local: "/tmp/a/file".into(),
                remote: "/a/file".into(),
            },
            SyncAction::MkdirRemote("/ab".into()),
        ],
        selected: vec![true; 3],
    };
    r.toggle(0);
    assert_eq!(r.selected, [false, false, true]);
    r.toggle(1);
    assert_eq!(r.selected, [true, true, true]);
}
