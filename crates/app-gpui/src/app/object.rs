use super::*;
use proto_s3::client::properties::Properties;
use std::collections::BTreeMap;

pub(super) struct Object {
    path: RemotePath,
    info: Properties,
    storage: Entity<TextInput>,
    metadata: Entity<TextInput>,
    error: Option<String>,
}

impl Object {
    pub(super) fn open(s: &mut MySftpApp, path: RemotePath, cx: &mut Context<MySftpApp>) {
        s.context_menu = None;
        let bridge = s.bridge.clone();
        let Some(client) = bridge.s3.get().cloned() else {
            return;
        };
        let key = path.clone();
        s.set_status(
            tf!("读取对象属性…", "Reading object properties…"),
            false,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = bridge
                .rt
                .spawn(async move { client.properties(&key).await })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&bridge, &s.bridge) || s.modal.is_some() {
                    return;
                }
                match result {
                    Ok(Ok(info)) => {
                        let storage =
                            cx.new(|cx| TextInput::new("STANDARD", cx).with_value(&info.storage));
                        let metadata = cx.new(|cx| {
                            TextInput::new("{}", cx)
                                .with_value(serde_json::to_string(&info.metadata).unwrap())
                        });
                        s.modal = Some(ModalState::Object(Box::new(Self {
                            info,
                            metadata,
                            path,
                            storage,
                            error: None,
                        })));
                        s.set_status("", false, cx);
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn render(&self, cx: &mut Context<MySftpApp>) -> gpui::Div {
        let mut list = div()
            .id("versions")
            .flex()
            .flex_col()
            .h(px(155.))
            .overflow_y_scroll();
        for (i, v) in self.info.versions.iter().enumerate() {
            let version = v.version_id.clone();
            let desc = format!(
                "{}   {}   {}",
                v.last_modified,
                theme::format_bytes(v.size),
                version
            );
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .items_center()
                    .h(px(30.))
                    .child(div().flex_1().truncate().child(desc))
                    .when(!v.is_latest, |d| {
                        d.child(tiny_btn(
                            ("restore", i),
                            tf!("恢复…", "Restore…"),
                            cx.listener(move |s, _, w, cx| {
                                Self::apply(s, Some(version.clone()), w, cx)
                            }),
                        ))
                    }),
            );
        }
        modal_card(
            format!("S3  {}", self.path),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(px(12.))
                .child(tf!("存储类型", "Storage class"))
                .child("STANDARD · STANDARD_IA · ONEZONE_IA · INTELLIGENT_TIERING · GLACIER_IR")
                .child(self.storage.clone())
                .child(tf!(
                    "自定义元数据（JSON 字符串键值对）",
                    "User metadata (JSON string pairs)"
                ))
                .child(self.metadata.clone())
                .child(tf!("对象版本", "Object versions"))
                .when(self.info.version_error.is_some(), |d| {
                    d.child(tf!(
                        "版本列表不可用，请检查权限或服务支持",
                        "Version list unavailable. Check permissions and provider support."
                    ))
                })
                .child(list)
                .when_some(self.error.clone(), |d, msg| {
                    d.child(div().text_color(theme::accent_red()).child(msg))
                }),
            tr("关闭"),
            tr("应用"),
            cx.listener(|s, _, _, cx| {
                s.modal = None;
                cx.notify();
            }),
            cx.listener(|s, _, w, cx| Self::apply(s, None, w, cx)),
        )
        .w(px(610.))
    }

    fn apply(
        s: &mut MySftpApp,
        version: Option<String>,
        window: &mut Window,
        cx: &mut Context<MySftpApp>,
    ) {
        let Some(ModalState::Object(o)) = &mut s.modal else {
            return;
        };
        let Some(client) = s.bridge.s3.get().cloned() else {
            return;
        };
        let (storage, metadata, title) = if let Some(id) = &version {
            (
                o.info.storage.clone(),
                o.info.metadata.clone(),
                tf!(
                    "恢复版本 {id} 为当前对象？",
                    "Restore version {id} as current?"
                ),
            )
        } else {
            let storage = o.storage.read(cx).value().trim().to_uppercase();
            let metadata =
                match serde_json::from_str::<BTreeMap<String, String>>(o.metadata.read(cx).value())
                {
                    Ok(data) => data,
                    Err(e) => {
                        o.error = Some(e.to_string());
                        cx.notify();
                        return;
                    }
                };
            if storage == o.info.storage && metadata == o.info.metadata {
                return;
            }
            (
                storage,
                metadata,
                tf!("替换当前对象的属性？", "Replace object properties?"),
            )
        };
        let path = o.path.clone();
        let old = o.info.clone();
        let detail = tf!(
            "{path}\n服务端复制会写入当前对象，可能改变 ACL、加密设置并产生存储费用。",
            "{path}\nA server-side copy writes the current object and may change ACLs, encryption and storage costs."
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some(&detail),
            &[tr("取消"), tr("确认")],
            cx,
        );
        let bridge = s.bridge.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let result = bridge
                .rt
                .spawn(async move {
                    client
                        .update_object(&path, &old, &storage, &metadata, version.as_deref())
                        .await
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&bridge, &s.bridge) {
                    return;
                }
                let Some(ModalState::Object(o)) = &mut s.modal else {
                    return;
                };
                match result {
                    Ok(Ok(())) => {
                        s.modal = None;
                        s.refresh_current(cx);
                    }
                    Ok(Err(e)) => o.error = Some(e.to_string()),
                    Err(e) => o.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
