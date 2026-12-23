use super::*;

impl MySftpApp {
    fn reject_host_key(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ModalState::HostKey {
            reply: Some(tx), ..
        }) = self.modal.take()
        {
            let _ = tx.send(HostKeyDecision::Reject);
        }
        cx.notify();
    }

    pub(super) fn render_modal(
        &self,
        modal: &ModalState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let card = match modal {
            ModalState::Limits(l) => l.render(cx),
            ModalState::Search(entries) => Self::search_results(entries.len(), cx),
            ModalState::Object(o) => o.render(cx),
            ModalState::Sync(r) => r.render(cx),
            ModalState::HostKey { prompt, .. } => {
                let is_changed = matches!(prompt.status, HostKeyStatus::Changed { .. });
                let title = if is_changed {
                    tr("警告：远端主机指纹已变更！")
                } else {
                    tr("未知 SSH 主机指纹确认")
                };
                div()
                    .w(px(530.))
                    .p(px(20.))
                    .rounded(px(14.))
                    .shadow_lg()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(if is_changed {
                        theme::accent_red()
                    } else {
                        theme::border_strong()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        modal_header(title, "hk-close", cx.listener(Self::reject_host_key))
                            .when(is_changed, |d| d.text_color(theme::accent_red())),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(22.))
                            .text_color(theme::text_secondary())
                            .child(tf!(
                                "主机: {}:{}\n算法: {}\n指纹: {}",
                                "Host: {}:{}\nAlgorithm: {}\nFingerprint: {}",
                                prompt.host,
                                prompt.port,
                                prompt.algorithm,
                                prompt.fingerprint_sha256
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(small_btn(
                                "hk-reject",
                                tr("拒绝"),
                                cx.listener(Self::reject_host_key),
                            ))
                            .child(small_btn(
                                "hk-once",
                                tr("仅本次信任"),
                                cx.listener(|this, _, _, cx| {
                                    if let Some(ModalState::HostKey {
                                        reply: Some(tx), ..
                                    }) = this.modal.take()
                                    {
                                        let _ = tx.send(HostKeyDecision::AcceptOnce);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(action_btn(
                                "hk-save",
                                tr("信任并保存到 known_hosts"),
                                theme::bg_active(),
                                cx.listener(|this, _, _, cx| {
                                    if let Some(ModalState::HostKey {
                                        reply: Some(tx), ..
                                    }) = this.modal.take()
                                    {
                                        let _ = tx.send(HostKeyDecision::AcceptAndSave);
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
            }
            ModalState::Password {
                protocol,
                username,
                host,
                input,
                ..
            } => modal_card(
                tf!(
                    "输入密码 ({username}@{host})",
                    "Password for {username}@{host}"
                ),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(protocol.is_ftp(), |d| d.child(ftp_notice(*protocol)))
                    .child(field(Icon::Lock, tr("密码"), input)),
                tr("取消"),
                tr("确认"),
                cx.listener(|this, _, w, cx| this.finish_password(false, w, cx)),
                cx.listener(|this, _, w, cx| this.finish_password(true, w, cx)),
            ),
            ModalState::Passphrase {
                key_path, input, ..
            } => modal_card(
                tf!(
                    "解锁私钥口令 ({key_path})",
                    "Unlock Private Key ({key_path})"
                ),
                field(Icon::Key, tr("私钥口令"), input),
                tr("取消"),
                tr("解锁"),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::Passphrase {
                        reply: Some(tx), ..
                    }) = this.modal.take()
                    {
                        let _ = tx.send(None);
                    }
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::Passphrase { input, reply, .. }) = this.modal.take() {
                        let val = input.read(cx).value().to_string();
                        if let Some(tx) = reply {
                            let _ = tx.send(Some(val));
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::KeyboardInteractive {
                name,
                instructions,
                prompts,
                inputs,
                ..
            } => modal_card(
                if name.is_empty() {
                    tr("多因素认证 (Keyboard-Interactive)").to_string()
                } else {
                    name.clone()
                },
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(!instructions.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::text_secondary())
                                .child(instructions.clone()),
                        )
                    })
                    .children(prompts.iter().zip(inputs.iter()).map(|(p, inp)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme::text_secondary())
                                    .child(p.prompt.clone()),
                            )
                            .child(inp.clone())
                    })),
                tr("取消"),
                tr("提交"),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::KeyboardInteractive {
                        reply: Some(tx), ..
                    }) = this.modal.take()
                    {
                        let _ = tx.send(None);
                    }
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::KeyboardInteractive { inputs, reply, .. }) =
                        this.modal.take()
                    {
                        let ans: Vec<String> = inputs
                            .iter()
                            .map(|i| i.read(cx).value().to_string())
                            .collect();
                        if let Some(tx) = reply {
                            let _ = tx.send(Some(ans));
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::NewFolder { input } => modal_card(
                tr("新建远端文件夹"),
                field(Icon::Folder, tr("新文件夹名称"), input),
                tr("取消"),
                tr("创建"),
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::NewFolder { input }) = this.modal.take() {
                        let name = input.read(cx).value().trim().to_string();
                        if !name.is_empty() {
                            let target = this.browser.current_dir.join(name);
                            let bridge = Arc::clone(&this.bridge);
                            cx.spawn(async move |this, cx| {
                                let rt = Arc::clone(&bridge.rt);
                                let res =
                                    rt.spawn(async move { bridge.mkdir(&target).await }).await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => app.set_status(
                                        tf!("创建失败: {e}", "Could not create: {e}"),
                                        true,
                                        cx,
                                    ),
                                    Err(e) => app.set_status(
                                        tf!("任务失败: {e}", "Task failed: {e}"),
                                        true,
                                        cx,
                                    ),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::NewFile { input } => modal_card(
                tr("新建远端空文件"),
                field(Icon::File, tr("新文件名称"), input),
                tr("取消"),
                tr("创建"),
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::NewFile { input }) = this.modal.take() {
                        let name = input.read(cx).value().trim().to_string();
                        if !name.is_empty() {
                            let target = this.browser.current_dir.join(name);
                            let bridge = Arc::clone(&this.bridge);
                            cx.spawn(async move |this, cx| {
                                let rt = Arc::clone(&bridge.rt);
                                let res =
                                    rt.spawn(async move { bridge.touch(&target).await }).await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => app.set_status(
                                        tf!("创建失败: {e}", "Could not create: {e}"),
                                        true,
                                        cx,
                                    ),
                                    Err(e) => app.set_status(
                                        tf!("任务失败: {e}", "Task failed: {e}"),
                                        true,
                                        cx,
                                    ),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::Rename { .. } => {
                let input = match modal {
                    ModalState::Rename { input, .. } => input.clone(),
                    _ => unreachable!(),
                };
                modal_card(
                    tr("重命名 / 移动"),
                    field(Icon::Folder, tr("新路径"), &input),
                    tr("取消"),
                    tr("确定"),
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::Rename { from, input }) = this.modal.take() {
                            let to_s = input.read(cx).value().trim().to_string();
                            if !to_s.is_empty() {
                                let to = RemotePath::new(to_s);
                                let bridge = Arc::clone(&this.bridge);
                                cx.spawn(async move |this, cx| {
                                    let rt = Arc::clone(&bridge.rt);
                                    let res = rt
                                        .spawn(async move { bridge.rename(&from, &to).await })
                                        .await;
                                    let _ = this.update(cx, |app, cx| match res {
                                        Ok(Ok(())) => app.refresh_current(cx),
                                        Ok(Err(e)) => app.set_status(
                                            tf!("重命名失败: {e}", "Rename failed: {e}"),
                                            true,
                                            cx,
                                        ),
                                        Err(e) => app.set_status(
                                            tf!("任务失败: {e}", "Task failed: {e}"),
                                            true,
                                            cx,
                                        ),
                                    });
                                })
                                .detach();
                            }
                        }
                        cx.notify();
                    }),
                )
            }
            ModalState::ServerCopy { input, .. } => modal_card(
                tr("服务端直接复制"),
                field(Icon::Folder, tr("目标路径"), input),
                tr("取消"),
                tr("复制"),
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    if let Some(ModalState::ServerCopy {
                        src,
                        recursive,
                        input,
                    }) = this.modal.take()
                    {
                        let dst_s = input.read(cx).value().trim().to_string();
                        if !dst_s.is_empty() {
                            let dst = RemotePath::new(dst_s);
                            let bridge = Arc::clone(&this.bridge);
                            cx.spawn(async move |this, cx| {
                                let rt = Arc::clone(&bridge.rt);
                                let res = rt
                                    .spawn(async move {
                                        bridge.server_copy(&src, &dst, recursive).await
                                    })
                                    .await;
                                let _ = this.update(cx, |app, cx| match res {
                                    Ok(Ok(())) => app.refresh_current(cx),
                                    Ok(Err(e)) => app.set_status(
                                        tf!("复制失败: {e}", "Copy failed: {e}"),
                                        true,
                                        cx,
                                    ),
                                    Err(e) => app.set_status(
                                        tf!("任务失败: {e}", "Task failed: {e}"),
                                        true,
                                        cx,
                                    ),
                                });
                            })
                            .detach();
                        }
                    }
                    cx.notify();
                }),
            ),
            ModalState::MoveSelection { entries, input } => modal_card(
                tf!(
                    "移动 {} 项到远端目录",
                    "Move {} items to remote folder",
                    entries.len()
                ),
                field(Icon::Folder, tr("目标路径"), input),
                tr("取消"),
                tr("确定"),
                cx.listener(|s, _, _, cx| {
                    s.modal = None;
                    cx.notify();
                }),
                cx.listener(|s, _, _, cx| {
                    let Some(ModalState::MoveSelection { entries, input }) = s.modal.take() else {
                        return;
                    };
                    let target = RemotePath::new(input.read(cx).value().trim());
                    if !target.is_absolute() {
                        s.set_status(
                            tf!("请输入绝对目录路径", "Enter an absolute folder path"),
                            true,
                            cx,
                        );
                        return;
                    }
                    let bridge = s.bridge.clone();
                    cx.spawn(async move |this, cx| {
                        let rt = bridge.rt.clone();
                        let result = rt
                            .spawn(async move { bridge.move_entries(&entries, &target).await })
                            .await;
                        let _ = this.update(cx, |app, cx| match result {
                            Ok(Ok(())) => app.refresh_current(cx),
                            Ok(Err(e)) => app.set_status(e.to_string(), true, cx),
                            Err(e) => app.set_status(e.to_string(), true, cx),
                        });
                    })
                    .detach();
                    cx.notify();
                }),
            ),
            ModalState::Chmod {
                paths,
                input,
                recursive,
                dirs_only,
                files_only,
            } => {
                let rec = *recursive;
                let do_only = *dirs_only;
                let fo_only = *files_only;
                modal_card(
                    tf!("修改权限（{} 项）", "Permissions ({} items)", paths.len()),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(field(Icon::Lock, tr("权限"), input))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(toggle_pill(
                                    "chk-rec",
                                    tr("递归子目录"),
                                    rec,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::Chmod { recursive, .. }) =
                                            &mut this.modal
                                        {
                                            *recursive = !*recursive;
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(toggle_pill(
                                    "chk-dirs",
                                    tr("仅目录"),
                                    do_only,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::Chmod {
                                            dirs_only,
                                            files_only,
                                            ..
                                        }) = &mut this.modal
                                        {
                                            *dirs_only = !*dirs_only;
                                            if *dirs_only {
                                                *files_only = false;
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(toggle_pill(
                                    "chk-files",
                                    tr("仅文件"),
                                    fo_only,
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(ModalState::Chmod {
                                            dirs_only,
                                            files_only,
                                            ..
                                        }) = &mut this.modal
                                        {
                                            *files_only = !*files_only;
                                            if *files_only {
                                                *dirs_only = false;
                                            }
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                    tr("取消"),
                    tr("应用"),
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        if let Some(ModalState::Chmod {
                            paths,
                            input,
                            recursive,
                            dirs_only,
                            files_only,
                        }) = this.modal.take()
                        {
                            let raw_mode = input.read(cx).value().trim().to_string();
                            match u32::from_str_radix(&raw_mode, 8) {
                                Ok(mode @ 0..=0o7777) => {
                                    let bridge = Arc::clone(&this.bridge);
                                    let opts = ChmodOptions {
                                        mode,
                                        recursive,
                                        dirs_only,
                                        files_only,
                                    };
                                    cx.spawn(async move |this, cx| {
                                        let rt = Arc::clone(&bridge.rt);
                                        let res = rt
                                            .spawn(async move {
                                                for path in paths {
                                                    bridge.chmod(&path, opts).await?;
                                                }
                                                Ok::<_, core_model::CoreError>(())
                                            })
                                            .await;
                                        let _ = this.update(cx, |app, cx| match res {
                                            Ok(Ok(())) => app.refresh_current(cx),
                                            Ok(Err(e)) => app.set_status(
                                                tf!("chmod 失败: {e}", "chmod failed: {e}"),
                                                true,
                                                cx,
                                            ),
                                            Err(e) => app.set_status(
                                                tf!("任务失败: {e}", "Task failed: {e}"),
                                                true,
                                                cx,
                                            ),
                                        });
                                    })
                                    .detach();
                                }
                                _ => this.set_status(tr("无效八进制权限（如 755）"), true, cx),
                            }
                        }
                        cx.notify();
                    }),
                )
            }
            ModalState::SaveBookmark(form) => form.render(window, cx),
            ModalState::Preview { title, content } => div()
                .w(px(640.))
                .max_h(px(480.))
                .p(px(16.))
                .rounded(px(10.))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_strong())
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(modal_header(
                    title.clone(),
                    "prev-close",
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .id("preview-scroll")
                        .flex_1()
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .p(px(10.))
                        .rounded(px(6.))
                        .bg(theme::bg_base())
                        .text_size(px(12.))
                        .text_color(theme::text_secondary())
                        .child(content.clone()),
                ),
        };

        div()
            .id("modal-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(theme::modal_backdrop())
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(card)
    }
}
