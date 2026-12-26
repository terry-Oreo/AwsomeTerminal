use super::*;
use core_model::CoreError;

// Keep just the public destination, never the connection's credentials or token.
pub(super) struct S3Failure {
    id: Uuid,
    target: String,
    all_buckets: bool,
    hint: &'static str,
}

impl S3Failure {
    pub fn new(profile: &SftpProfile) -> Option<Self> {
        if !profile.is_s3() {
            return None;
        }
        let opts = profile.s3_options();
        let host = profile
            .host
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .rsplit('@')
            .next()
            .unwrap_or_default();
        Some(Self {
            id: profile.id,
            target: format!("{host}:{}  ·  {}", profile.effective_port(), opts.region),
            all_buckets: opts.bucket.is_none(),
            hint: "",
        })
    }

    pub fn diagnose(mut self, err: &CoreError) -> Self {
        self.hint = match err {
            CoreError::Protocol(s)
                if matches!(
                    s.split(':').next(),
                    Some(
                        "AuthorizationHeaderMalformed"
                            | "PermanentRedirect"
                            | "IncorrectEndpoint"
                            | "IllegalLocationConstraintException"
                    )
                ) =>
            {
                "请按桶所在区域同时核对 Region 和 Endpoint。"
            }
            CoreError::AuthFailed(s) if s.starts_with("SignatureDoesNotMatch") => {
                "签名不匹配。请核对密钥、签名版本和 Region。"
            }
            CoreError::AuthFailed(_) => {
                "请核对 Access Key ID、Secret Access Key 和临时令牌的有效期。"
            }
            CoreError::PermissionDenied(_) if self.all_buckets => {
                "无法列出所有桶。若仅有单桶权限，请填写 Bucket 后重试。"
            }
            CoreError::PermissionDenied(_) => "请检查当前密钥是否有权列出该桶和目录。",
            CoreError::NotFound(_) => "请核对 Bucket、目录和桶所在区域。",
            CoreError::Timeout(_) | CoreError::Disconnected(_) | CoreError::Config(_) => {
                "请检查 Endpoint、端口、HTTPS 设置和网络连接。"
            }
            _ => "请核对 Region、Endpoint 和服务支持的寻址模式。",
        };
        self
    }

    pub fn hint(&self) -> &'static str {
        tr(self.hint)
    }

    pub fn panel(&self, bookmarks: &[Arc<SftpProfile>], cx: &mut Context<MySftpApp>) -> gpui::Div {
        let id = self.id;
        let stored = bookmarks.iter().any(|p| p.id == id);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(456.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(20.))
                    .rounded(px(14.))
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_strong())
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .items_center()
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(40.))
                                    .rounded(px(10.))
                                    .bg(theme::tint(theme::accent_red(), 0.1))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(Icon::Cloud.view(22.).text_color(theme::accent_red())),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_color(theme::text_primary())
                                            .text_size(px(15.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(tr("S3 连接失败")),
                                    )
                                    .child(
                                        div()
                                            .id("failed-s3-target")
                                            .tooltip(crate::terminal::hint(self.target.clone()))
                                            .truncate()
                                            .font_family(theme::mono_font())
                                            .text_size(px(12.))
                                            .text_color(theme::text_secondary())
                                            .child(self.target.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(theme::text_primary())
                            .child(self.hint()),
                    )
                    .child(
                        div()
                            .border_t_1()
                            .border_color(theme::border())
                            .pt(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_wrap()
                            .child(action_btn(
                                "retry-s3",
                                tf!("重试", "Retry"),
                                theme::accent_cyan(),
                                cx.listener(|app, _, w, cx| app.retry_failed(w, cx)),
                            ))
                            .when(stored, |d| {
                                d.child(action_btn(
                                    "edit-failed-s3",
                                    tr("编辑书签"),
                                    theme::bg_active(),
                                    cx.listener(move |app, _, w, cx| {
                                        app.bookmark_category = BookmarkCategory::S3;
                                        app.toggle_bookmarks(cx);
                                        if let Some(p) =
                                            app.bookmarks.s3.iter().find(|p| p.id == id).cloned()
                                        {
                                            app.open_bookmark_modal(
                                                w,
                                                ProtocolKind::S3,
                                                Some(&p),
                                                None,
                                                cx,
                                            );
                                        }
                                    }),
                                ))
                            })
                            .child(small_btn(
                                "empty-open-bookmarks",
                                tr("打开书签"),
                                cx.listener(|app, _, w, cx| {
                                    app.command(FileCommand::Bookmarks, w, cx);
                                }),
                            ))
                            .child(small_btn(
                                "back-address",
                                tr("修改地址"),
                                cx.listener(|app, _, w, cx| {
                                    app.set_status("", false, cx);
                                    app.quick_connect_input.update(cx, |input, cx| {
                                        input.focus_and_select(None, w, cx)
                                    });
                                }),
                            )),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s3_diagnostics_follow_the_attempt_and_exclude_secrets() {
        assert!(S3Failure::new(&SftpProfile::new("host")).is_none());
        let mut p = SftpProfile::new_s3("https://demo:private@example.test?token=private");
        p.username = Some("private".into());
        let denied = CoreError::PermissionDenied("AccessDenied".into());
        let all = S3Failure::new(&p).unwrap().diagnose(&denied);
        assert!(!all.target.contains("private"));
        assert!(all.hint.contains("Bucket"));
        p.s3.as_mut().unwrap().bucket = Some("demo".into());
        let advice = |err: &CoreError| S3Failure::new(&p).unwrap().diagnose(err).hint;
        assert_ne!(advice(&denied), all.hint);
        assert!(
            advice(&CoreError::Protocol(
                "PermanentRedirect: wrong region".into()
            ))
            .contains("Region")
        );
        assert!(advice(&CoreError::Disconnected("offline".into())).contains("HTTPS"));
        assert!(advice(&CoreError::AuthFailed("SignatureDoesNotMatch".into())).contains("签名"));
    }
}

// Reconnect only. A failed upload is deliberately never replayed here.
pub(super) enum Retry {
    Profile(Box<SftpProfile>, String, OpenLocation),
    Typed(Option<String>),
    External(String, Option<PathBuf>, RemotePath),
    Directory(RemotePath),
}

impl MySftpApp {
    pub(super) fn invalid_address(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.set_status(message, true, cx);
        self.retry = Some(Retry::Typed(None));
    }

    pub(super) fn retry_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connecting || self.has_overlay() {
            return;
        }
        window.focus(&self.focus_handle, cx);
        match self.retry.take() {
            Some(Retry::Profile(profile, _, location)) => {
                self.connect_from_terminal(*profile, location, cx)
            }
            Some(Retry::External(name, mount, root)) => self.open_external(name, mount, root, cx),
            Some(Retry::Directory(dir)) => self.navigate_to(dir, cx),
            Some(Retry::Typed(_)) => {
                let uri = self.quick_connect_input.read(cx).value().to_owned();
                self.connect_from_uri(&uri, window, cx);
            }
            None => {}
        }
    }

    pub(super) fn edit_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let retry = self.retry.take();
        self.set_status("", false, cx);
        let value = match retry {
            Some(Retry::Directory(dir)) => {
                self.path_input.update(cx, |input, cx| {
                    input.focus_and_select(Some(dir.as_str()), window, cx);
                });
                return;
            }
            Some(Retry::Profile(profile, address, _)) => {
                if let Some(saved) = self
                    .bridge
                    .list_bookmarks()
                    .into_iter()
                    .find(|p| p.id == profile.id)
                {
                    self.bookmark_category = if saved.is_s3() {
                        BookmarkCategory::S3
                    } else if saved.protocol.is_ftp() {
                        BookmarkCategory::Ftp
                    } else {
                        BookmarkCategory::Sftp
                    };
                    self.toggle_bookmarks(cx);
                    self.open_bookmark_modal(window, saved.protocol, Some(&saved), None, cx);
                    return;
                }
                Some(address)
            }
            Some(Retry::External(_, Some(_), _)) => {
                self.pick_volume(false, cx);
                return;
            }
            Some(Retry::External(name, None, root)) => Some(format!("rclone://{name}{root}")),
            Some(Retry::Typed(_)) | None => None,
        };
        self.quick_connect_input.update(cx, |input, cx| {
            input.focus_and_select(value.as_deref(), window, cx);
        });
    }

    pub(super) fn operation_notice(&self, cx: &Context<Self>) -> gpui::Div {
        let failed = self.status_is_error;
        let message = tr(&self.status_message).to_owned();
        let color = if failed {
            theme::accent_red()
        } else {
            theme::text_secondary()
        };
        let target = match self.retry.as_ref() {
            Some(Retry::Profile(_, _, OpenLocation::Reveal(path))) => Some(path.clone()),
            Some(Retry::Profile(_, address, _)) => Some(address.clone()),
            Some(Retry::Typed(address)) => address.clone(),
            Some(Retry::Directory(dir)) => Some(dir.to_string()),
            Some(Retry::External(_, Some(mount), _)) => Some(mount.display().to_string()),
            Some(Retry::External(name, None, _)) => Some(format!("rclone://{name}")),
            _ => None,
        };
        div()
            .flex_none()
            .w_full()
            .px(px(14.))
            .py(px(6.))
            .gap(px(8.))
            .flex()
            .items_center()
            .text_size(px(12.))
            .bg(theme::tint(color, 0.055))
            .when(failed, |d| {
                d.child(Icon::Warning.view(16.).text_color(color))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when_some(target, |d, target| {
                        d.child(
                            div()
                                .id("failed-target")
                                .text_color(theme::text_primary())
                                .tooltip(crate::terminal::hint(target.clone()))
                                .truncate()
                                .text_ellipsis_middle()
                                .child(target),
                        )
                    })
                    .child(
                        div()
                            .id("transfer-status-message")
                            .tooltip(crate::terminal::hint(message.clone()))
                            .text_color(color)
                            .truncate()
                            .child(message),
                    ),
            )
            .when(self.retry.is_some(), |d| {
                let label = if matches!(self.retry, Some(Retry::Directory(_))) {
                    tf!("编辑路径", "Edit Path")
                } else {
                    tf!("编辑连接", "Edit Connection")
                };
                d.child(tiny_btn(
                    "retry-operation",
                    tf!("重试", "Retry"),
                    cx.listener(|s, _, w, cx| s.retry_failed(w, cx)),
                ))
                .child(tiny_btn(
                    "edit-operation",
                    label,
                    cx.listener(|s, _, w, cx| s.edit_failed(w, cx)),
                ))
            })
            .when(!self.connecting && self.search.is_none(), |d| {
                d.child(
                    crate::icons::popup_close("dismiss-operation").on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| s.set_status("", false, cx)),
                    ),
                )
            })
    }
}
