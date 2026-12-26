use super::*;

impl MySftpApp {
    pub(super) fn render_context_menu(
        &self,
        menu: &ContextMenuState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vp = window.viewport_size();
        let editors = self.bridge.editors.clone();
        let caps = self.bridge.current_capabilities();

        let mut panel = div()
            .id("file-actions")
            .role(gpui::Role::Menu)
            .aria_label(tf!("文件操作", "File Actions"))
            .occlude()
            .max_h(vp.height - px(96.))
            .overflow_y_scroll()
            .w(px(268.))
            .p(px(5.))
            .rounded(px(10.))
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let ContextTarget::Entry(entry) = &menu.target {
            if self.browser.recursive()
                && self.browser.selected.len() == 1
                && let Some(parent) = entry.path.parent()
            {
                panel = panel.child(menu_item(
                    "open-parent",
                    tf!("打开所在目录", "Open Containing Folder"),
                    None,
                    cx.listener(move |s, _, w, cx| {
                        w.focus(&s.focus_handle, cx);
                        s.navigate_to(parent.clone(), cx);
                    }),
                ));
            }
            let save_as = self.browser.selected.len() == 1 && !entry.is_dir_or_link_to_dir();
            panel = panel.child(menu_item(
                "save-as",
                if save_as {
                    tf!("另存为…", "Save As…")
                } else {
                    tf!("下载到…", "Download to…")
                },
                None,
                cx.listener(|s, _, _, cx| {
                    s.choose_download(s.browser.selected_entries(), cx);
                }),
            ));
        }
        panel = panel.child(menu_item(
            "limits",
            tf!("传输设置…", "Transfer Settings…"),
            None,
            cx.listener(|s, _, _, cx| limits::Limits::open(s, cx)),
        ));
        panel = panel
            .child(menu_item(
                "download-default",
                tf!("设置默认下载目录…", "Set Download Folder…"),
                None,
                cx.listener(|s, _, _, cx| s.choose_download(Vec::new(), cx)),
            ))
            .child(menu_divider());

        if let ContextTarget::Entry(entry) = &menu.target {
            if entry.is_file() && self.browser.selected.len() == 1 {
                if self.bridge.active_profile().is_some_and(|p| p.is_s3()) {
                    let path = entry.path.clone();
                    panel = panel.child(menu_item(
                        "object-s3",
                        tf!("对象属性与版本…", "Object Properties and Versions…"),
                        None,
                        cx.listener(move |s, _, _, cx| object::Object::open(s, path.clone(), cx)),
                    ));
                    let path = entry.path.clone();
                    panel = panel.child(menu_item(
                        "share-s3",
                        tf!("复制限时下载链接…", "Copy Temporary Download Link…"),
                        None,
                        cx.listener(move |s, _, w, cx| s.share_link(path.clone(), w, cx)),
                    ));
                }
                panel = panel.child(menu_item(
                    "quick-look",
                    tf!("快速查看    空格", "Quick Look    Space"),
                    None,
                    cx.listener(|s, _, _, cx| s.quick_look(cx)),
                ));
            }
            panel = panel.child(menu_item(
                "copy-across",
                tf!("复制到其他标签    ⌘C", "Copy to Other Tab    ⌘C"),
                None,
                cx.listener(|s, _, _, cx| s.copy_selection(cx)),
            ));
        }
        if cx.try_global::<relay::Clipboard>().is_some() {
            panel = panel.child(menu_item(
                "paste-across",
                tf!("粘贴到当前目录    ⌘V", "Paste in Current Folder    ⌘V"),
                None,
                cx.listener(|s, _, w, cx| s.paste_selection(w, cx)),
            ));
        }
        let sync_dir = match &menu.target {
            ContextTarget::CurrentDir => Some(self.browser.current_dir.clone()),
            ContextTarget::Entry(e)
                if self.browser.selected.len() == 1 && e.kind == FileKind::Directory =>
            {
                Some(e.path.clone())
            }
            _ => None,
        };
        if let Some(dir) = sync_dir {
            panel = panel.child(menu_item(
                "sync-folder",
                tf!("同步目录…", "Synchronize Folder…"),
                None,
                cx.listener(move |s, _, w, cx| s.sync_folder(dir.clone(), w, cx)),
            ));
        }
        match &menu.target {
            ContextTarget::Entry(_) if self.browser.selected.len() > 1 => {
                let count = self.browser.selected.len();
                panel = panel
                    .child(menu_section_title(tf!(
                        "已选 {count} 项",
                        "{count} selected"
                    )))
                    .child(menu_item(
                        "batch-download",
                        tf!("下载", "Download"),
                        None,
                        cx.listener(|s, _, _, cx| {
                            s.download_entries(s.browser.selected_entries(), None, cx);
                        }),
                    ))
                    .child(menu_item(
                        "batch-move",
                        tf!("移动到…", "Move to…"),
                        None,
                        cx.listener(|s, _, _, cx| {
                            s.context_menu = None;
                            let input = cx.new(|cx| TextInput::new("/path", cx));
                            s.modal = Some(ModalState::MoveSelection {
                                entries: s.browser.selected_entries(),
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .when(caps.contains(Capabilities::POSIX_PERMS), |d| {
                        d.child(menu_item(
                            "batch-chmod",
                            tr("修改权限 (chmod)"),
                            None,
                            cx.listener(|s, _, _, cx| {
                                s.context_menu = None;
                                s.modal = Some(ModalState::Chmod {
                                    paths: s
                                        .browser
                                        .selected_entries()
                                        .into_iter()
                                        .map(|e| e.path)
                                        .collect(),
                                    input: cx.new(|cx| TextInput::new("755", cx)),
                                    recursive: false,
                                    dirs_only: false,
                                    files_only: false,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "batch-delete",
                        tr("删除"),
                        Some(theme::accent_red()),
                        cx.listener(|s, _, w, cx| {
                            s.confirm_delete(s.browser.selected_entries(), w, cx);
                        }),
                    ));
            }

            ContextTarget::Entry(entry) if entry.is_dir_or_link_to_dir() => {
                let dir_path = entry.path.clone();
                let entry_dl = entry.clone();
                let entry_zip = entry.clone();
                let entry_del = entry.clone();
                let path_chmod = entry.path.clone();
                let path_rename = entry.path.clone();
                let path_copy = entry.path.clone();
                let path_cp = entry.path.clone();
                let path_clip = entry.path.as_str().to_string();

                panel = panel.child(menu_section_title(tr("在本地编辑器打开文件夹 (按需下载)")));
                for (i, ed) in editors
                    .iter()
                    .filter(|e| e.supports_folders)
                    .take(5)
                    .enumerate()
                {
                    let dp = dir_path.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-open-dir", i),
                        tf!("用 {} 打开文件夹", "Open Folder in {}", tr(&ed.name)),
                        Some(theme::accent_green()),
                        cx.listener(move |this, _, _, cx| {
                            this.open_folder_in_editor(dp.clone(), ed_c.clone(), cx);
                        }),
                    ));
                }
                panel = panel
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-enter-dir",
                        tr("进入文件夹"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.navigate_to(dir_path.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-dl-dir",
                        tf!("下载整个文件夹", "Download Folder"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.download_entry(entry_dl.clone(), cx);
                        }),
                    ))
                    .when(caps.contains(Capabilities::ARCHIVE), |el| {
                        el.child(menu_item(
                            "ctx-zip-dir",
                            tr("远端压缩为 .tar.gz"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.compress_entry(entry_zip.clone(), cx);
                            }),
                        ))
                    })
                    .child(menu_divider())
                    .when(caps.contains(Capabilities::POSIX_PERMS), |el| {
                        el.child(menu_item(
                            "ctx-chmod-dir",
                            tr("修改权限 (chmod)"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input =
                                    cx.new(|cx| TextInput::new("755", cx).with_value("755"));
                                this.modal = Some(ModalState::Chmod {
                                    paths: vec![path_chmod.clone()],
                                    input,
                                    recursive: false,
                                    dirs_only: false,
                                    files_only: false,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "ctx-rename-dir",
                        tr("重命名 / 移动"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| {
                                TextInput::new("新路径", cx).with_value(path_rename.as_str())
                            });
                            this.modal = Some(ModalState::Rename {
                                from: path_rename.clone(),
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .when(caps.contains(Capabilities::SERVER_COPY), |d| {
                        d.child(menu_item(
                            "ctx-srvcp-dir",
                            tr("服务端复制"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input = cx.new(|cx| {
                                    TextInput::new("目标路径", cx)
                                        .with_value(format!("{}_copy", path_cp.as_str()))
                                });
                                this.modal = Some(ModalState::ServerCopy {
                                    src: path_cp.clone(),
                                    recursive: true,
                                    input,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "ctx-copy-path-dir",
                        tr("复制远程路径"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            let _ = &path_copy;
                            cx.write_to_clipboard(ClipboardItem::new_string(path_clip.clone()));
                            this.context_menu = None;
                            this.set_status(tr("已复制路径到剪贴板"), false, cx);
                        }),
                    ))
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-del-dir",
                        tr("删除文件夹"),
                        Some(theme::accent_red()),
                        cx.listener(move |this, _, window, cx| {
                            this.confirm_delete(vec![entry_del.clone()], window, cx);
                        }),
                    ));
            }
            ContextTarget::Entry(entry) => {
                let fpath = entry.path.clone();
                let entry_prev = entry.clone();
                let entry_dl = entry.clone();
                let entry_sha = entry.clone();
                let entry_zip = entry.clone();
                let entry_unzip = entry.clone();
                let entry_del = entry.clone();
                let path_chmod = entry.path.clone();
                let path_rename = entry.path.clone();
                let path_cp = entry.path.clone();
                let path_clip = entry.path.as_str().to_string();
                let lower_name = entry.name.to_lowercase();
                let is_archive = lower_name.ends_with(".tar.gz")
                    || lower_name.ends_with(".tgz")
                    || lower_name.ends_with(".zip")
                    || lower_name.ends_with(".tar");

                panel = panel.child(menu_section_title(tr("在本地编辑器编辑 (保存自动回传)")));
                for (i, ed) in editors.iter().take(5).enumerate() {
                    let fp = fpath.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-open-file", i),
                        tf!("用 {} 编辑", "Edit in {}", tr(&ed.name)),
                        Some(theme::accent_blue()),
                        cx.listener(move |this, _, _, cx| {
                            this.open_file_in_editor(fp.clone(), ed_c.clone(), cx);
                        }),
                    ));
                }
                panel = panel
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-preview",
                        tr("快速预览 (前 64 KiB)"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.preview_file(entry_prev.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-dl-file",
                        tf!("下载", "Download"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.download_entry(entry_dl.clone(), cx);
                        }),
                    ))
                    .child(menu_item(
                        "ctx-sha",
                        tr("计算 SHA-256 校验和"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.compute_checksum(entry_sha.clone(), cx);
                        }),
                    ))
                    .when(caps.contains(Capabilities::ARCHIVE), |el| {
                        el.child(menu_item(
                            "ctx-zip-file",
                            tr("远端压缩为 .tar.gz"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.compress_entry(entry_zip.clone(), cx);
                            }),
                        ))
                        .when(is_archive, |el| {
                            el.child(menu_item(
                                "ctx-unzip",
                                tr("远端解压到当前目录"),
                                None,
                                cx.listener(move |this, _, _, cx| {
                                    this.uncompress_entry(entry_unzip.clone(), cx);
                                }),
                            ))
                        })
                    })
                    .child(menu_divider())
                    .when(caps.contains(Capabilities::POSIX_PERMS), |el| {
                        el.child(menu_item(
                            "ctx-chmod-file",
                            tr("修改权限 (chmod)"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input =
                                    cx.new(|cx| TextInput::new("644", cx).with_value("644"));
                                this.modal = Some(ModalState::Chmod {
                                    paths: vec![path_chmod.clone()],
                                    input,
                                    recursive: false,
                                    dirs_only: false,
                                    files_only: false,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "ctx-rename-file",
                        tr("重命名 / 移动"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let input = cx.new(|cx| {
                                TextInput::new("新路径", cx).with_value(path_rename.as_str())
                            });
                            this.modal = Some(ModalState::Rename {
                                from: path_rename.clone(),
                                input,
                            });
                            cx.notify();
                        }),
                    ))
                    .when(caps.contains(Capabilities::SERVER_COPY), |d| {
                        d.child(menu_item(
                            "ctx-srvcp-file",
                            tr("服务端复制"),
                            None,
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                let input = cx.new(|cx| {
                                    TextInput::new("目标路径", cx)
                                        .with_value(format!("{}.copy", path_cp.as_str()))
                                });
                                this.modal = Some(ModalState::ServerCopy {
                                    src: path_cp.clone(),
                                    recursive: false,
                                    input,
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(menu_item(
                        "ctx-copy-path-file",
                        tr("复制远程路径"),
                        None,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path_clip.clone()));
                            this.context_menu = None;
                            this.set_status(tr("已复制路径到剪贴板"), false, cx);
                        }),
                    ))
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-del-file",
                        tr("删除文件"),
                        Some(theme::accent_red()),
                        cx.listener(move |this, _, window, cx| {
                            this.confirm_delete(vec![entry_del.clone()], window, cx);
                        }),
                    ));
            }
            ContextTarget::CurrentDir => {
                let cur_dir = self.browser.current_dir.clone();
                panel = panel.child(menu_section_title(tr("当前文件夹操作")));
                for (i, ed) in editors
                    .iter()
                    .filter(|e| e.supports_folders)
                    .take(4)
                    .enumerate()
                {
                    let dp = cur_dir.clone();
                    let ed_c = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-cur-dir", i),
                        tf!(
                            "在 {} 中打开当前文件夹 (按需下载)",
                            "Open Folder in {} (On Demand)",
                            tr(&ed.name)
                        ),
                        Some(theme::accent_green()),
                        cx.listener(move |this, _, _, cx| {
                            this.open_folder_in_editor(dp.clone(), ed_c.clone(), cx);
                        }),
                    ));
                }
                panel = panel
                    .child(menu_divider())
                    .child(menu_item(
                        "ctx-new-dir",
                        tr("新建文件夹"),
                        None,
                        cx.listener(|this, _, w, cx| this.command(FileCommand::NewFolder, w, cx)),
                    ))
                    .child(menu_item(
                        "ctx-new-file",
                        tr("新建空文件"),
                        None,
                        cx.listener(|this, _, w, cx| {
                            this.context_menu = None;
                            let input =
                                cx.new(|cx| TextInput::new("新文件名称", cx).native_input());
                            w.focus(&input.focus_handle(cx), cx);
                            this.modal = Some(ModalState::NewFile { input });
                            cx.notify();
                        }),
                    ))
                    .child(menu_item(
                        "ctx-upload-here",
                        tr("上传本地文件..."),
                        None,
                        cx.listener(|this, _, _, cx| this.pick_and_upload_local_file(cx)),
                    ))
                    .child(menu_item(
                        "ctx-refresh-here",
                        tr("刷新目录"),
                        None,
                        cx.listener(|this, _, _, cx| this.refresh_current(cx)),
                    ));
            }
        }

        div()
            .id("context-overlay")
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(
                gpui::anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
    }
}
