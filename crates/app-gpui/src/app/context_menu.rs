use super::*;

fn shortcut(command: FileCommand, file: bool) -> Option<String> {
    use FileCommand::*;
    match command {
        CopyAcross => Some(if cfg!(windows) { "Ctrl+C" } else { "⌘C" }.into()),
        PasteAcross => Some(if cfg!(windows) { "Ctrl+V" } else { "⌘V" }.into()),
        QuickLook if !cfg!(windows) => Some(tf!("空格", "Space")),
        Preview if cfg!(windows) && file => Some(tf!("空格", "Space")),
        _ => None,
    }
}

impl MySftpApp {
    pub(super) fn render_context_menu(
        &self,
        menu: &ContextMenuState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vp = window.viewport_size();
        use FileCommand::*;
        let file = matches!(&menu.target, ContextTarget::Entry(entry) if entry.is_file());
        let item = |id: &'static str, label: String, cmd: FileCommand| {
            // Space uses the built-in preview on Windows. Show it just once.
            (self.can_command(cmd) && !(cfg!(windows) && cmd == QuickLook)).then(|| {
                menu_item(
                    id,
                    label,
                    (cmd == Delete).then(theme::accent_red),
                    cx.listener(move |s, _, w, cx| s.command(cmd, w, cx)),
                )
                .when_some(shortcut(cmd, file), |d, key| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme::text_secondary())
                            .child(key),
                    )
                })
            })
        };

        let mut panel = div()
            .id("file-actions")
            .role(gpui::Role::Menu)
            .aria_label(tf!("文件操作", "File Actions"))
            .occlude()
            .max_h(vp.height - px(96.))
            .overflow_y_scroll()
            .w(px(268.))
            .p(px(5.))
            .rounded(px(8.))
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_md()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let ContextTarget::Entry(entry) = &menu.target {
            let save_as = self.browser.selected.len() == 1 && !entry.is_dir_or_link_to_dir();
            panel = panel
                .children(item(
                    "open-parent",
                    tf!("打开所在目录", "Open Containing Folder"),
                    OpenParent,
                ))
                .children(item(
                    "save-as",
                    if save_as {
                        tf!("另存为…", "Save As…")
                    } else {
                        tf!("下载到…", "Download to…")
                    },
                    DownloadTo,
                ));
        }
        panel = panel
            .children(item(
                "limits",
                tf!("传输设置…", "Transfer Settings…"),
                Limits,
            ))
            .children(item(
                "download-default",
                tf!("设置默认下载目录…", "Set Download Folder…"),
                DownloadFolder,
            ))
            .child(menu_divider());

        if matches!(menu.target, ContextTarget::Entry(_)) {
            panel = panel
                .children(item(
                    "object-s3",
                    tf!("对象属性与版本…", "Object Properties and Versions…"),
                    Object,
                ))
                .children(item(
                    "share-s3",
                    tf!("复制限时下载链接…", "Copy Temporary Download Link…"),
                    Share,
                ))
                .children(item("quick-look", tf!("快速查看", "Quick Look"), QuickLook))
                .children(item(
                    "copy-across",
                    tf!("复制到其他标签", "Copy to Other Tab"),
                    CopyAcross,
                ));
        }
        if cx.try_global::<relay::Clipboard>().is_some() {
            panel = panel.children(item(
                "paste-across",
                tf!("粘贴到当前目录", "Paste in Current Folder"),
                PasteAcross,
            ));
        }
        // Right-clicking the background always targets the current folder,
        // even while another file or directory remains selected.
        let sync = tf!("同步目录…", "Synchronize Folder…");
        if matches!(menu.target, ContextTarget::CurrentDir) {
            panel = panel.child(menu_item(
                "sync-folder",
                sync,
                None,
                cx.listener(|s, _, w, cx| s.sync_folder(s.browser.current_dir.clone(), w, cx)),
            ));
        } else {
            panel = panel.children(item("sync-folder", sync, Synchronize));
        }

        match &menu.target {
            ContextTarget::Entry(_) if self.browser.selected.len() > 1 => {
                let count = self.browser.selected.len();
                panel = panel
                    .child(menu_section_title(tf!(
                        "已选 {count} 项",
                        "{count} selected"
                    )))
                    .children(item("batch-download", tf!("下载", "Download"), Download))
                    .children(item("batch-move", tf!("移动到…", "Move to…"), Rename))
                    .children(item("batch-chmod", tr("修改权限 (chmod)").into(), Chmod))
                    .children(item("batch-delete", tr("删除").into(), Delete));
            }
            ContextTarget::Entry(entry) => {
                let folder = entry.is_dir_or_link_to_dir();
                let title = if folder {
                    tr("在本地编辑器打开文件夹 (按需下载)")
                } else {
                    tr("在本地编辑器编辑 (保存自动回传)")
                };
                let id = if folder {
                    "ctx-open-dir"
                } else {
                    "ctx-open-file"
                };
                for (i, ed) in self
                    .bridge
                    .editors
                    .iter()
                    .filter(|e| !folder || e.supports_folders)
                    .take(5)
                    .enumerate()
                {
                    if i == 0 {
                        panel = panel.child(menu_divider()).child(menu_section_title(title));
                    }
                    let path = entry.path.clone();
                    let label = if folder {
                        tf!("用 {} 打开文件夹", "Open Folder in {}", tr(&ed.name))
                    } else {
                        tf!("用 {} 编辑", "Edit in {}", tr(&ed.name))
                    };
                    let accent = if folder {
                        theme::accent_green()
                    } else {
                        theme::accent_blue()
                    };
                    let ed = ed.clone();
                    panel = panel.child(menu_item(
                        (id, i),
                        label,
                        Some(accent),
                        cx.listener(move |s, _, _, cx| {
                            if folder {
                                s.open_folder_in_editor(path.clone(), ed.clone(), cx)
                            } else {
                                s.open_file_in_editor(path.clone(), ed.clone(), cx)
                            }
                        }),
                    ));
                }
                panel = panel.child(menu_divider());
                if folder {
                    panel = panel
                        .children(item("ctx-enter-dir", tr("进入文件夹").into(), Open))
                        .children(item(
                            "ctx-dl-dir",
                            tf!("下载整个文件夹", "Download Folder"),
                            Download,
                        ));
                } else {
                    panel = panel
                        .children(item(
                            "ctx-preview",
                            tr("快速预览 (前 64 KiB)").into(),
                            Preview,
                        ))
                        .children(item("ctx-dl-file", tf!("下载", "Download"), Download))
                        .children(item("ctx-sha", tr("计算 SHA-256 校验和").into(), Checksum));
                }
                let id = |dir: &'static str, file: &'static str| if folder { dir } else { file };
                panel = panel
                    .children(item(
                        id("ctx-zip-dir", "ctx-zip-file"),
                        tr("远端压缩为 .tar.gz").into(),
                        Compress,
                    ))
                    .children(item("ctx-unzip", tr("远端解压到当前目录").into(), Extract))
                    .child(menu_divider())
                    .children(item(
                        id("ctx-chmod-dir", "ctx-chmod-file"),
                        tr("修改权限 (chmod)").into(),
                        Chmod,
                    ))
                    .children(item(
                        id("ctx-rename-dir", "ctx-rename-file"),
                        tr("重命名 / 移动").into(),
                        Rename,
                    ))
                    .children(item(
                        id("ctx-srvcp-dir", "ctx-srvcp-file"),
                        tr("服务端复制").into(),
                        ServerCopy,
                    ))
                    .children(item(
                        id("ctx-copy-path-dir", "ctx-copy-path-file"),
                        tr("复制远程路径").into(),
                        CopyPath,
                    ))
                    .child(menu_divider())
                    .children(item(
                        id("ctx-del-dir", "ctx-del-file"),
                        tr(id("删除文件夹", "删除文件")).into(),
                        Delete,
                    ));
            }
            ContextTarget::CurrentDir => {
                let cur_dir = self.browser.current_dir.clone();
                panel = panel
                    .child(menu_divider())
                    .child(menu_section_title(tr("当前文件夹操作")));
                for (i, ed) in self
                    .bridge
                    .editors
                    .iter()
                    .filter(|e| e.supports_folders)
                    .take(4)
                    .enumerate()
                {
                    let dp = cur_dir.clone();
                    let ed = ed.clone();
                    panel = panel.child(menu_item(
                        ("ctx-cur-dir", i),
                        tf!(
                            "在 {} 中打开当前文件夹 (按需下载)",
                            "Open Folder in {} (On Demand)",
                            tr(&ed.name)
                        ),
                        Some(theme::accent_green()),
                        cx.listener(move |s, _, _, cx| {
                            s.open_folder_in_editor(dp.clone(), ed.clone(), cx)
                        }),
                    ));
                }
                panel = panel
                    .children(item("ctx-new-dir", tr("新建文件夹").into(), NewFolder))
                    .children(item("ctx-new-file", tr("新建空文件").into(), NewFile))
                    .children(item(
                        "ctx-upload-here",
                        tr("上传本地文件...").into(),
                        Upload,
                    ))
                    .children(item("ctx-refresh-here", tr("刷新目录").into(), Refresh));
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

#[test]
fn file_menu_uses_the_platform_copy_and_preview_shortcuts() {
    use FileCommand::*;
    assert_eq!(
        shortcut(CopyAcross, true).as_deref(),
        Some(if cfg!(windows) { "Ctrl+C" } else { "⌘C" })
    );
    assert_eq!(
        shortcut(PasteAcross, false).as_deref(),
        Some(if cfg!(windows) { "Ctrl+V" } else { "⌘V" })
    );
    assert_eq!(shortcut(Preview, true).is_some(), cfg!(windows));
    assert_eq!(shortcut(QuickLook, true).is_some(), !cfg!(windows));
    assert!(shortcut(Preview, false).is_none());
}
