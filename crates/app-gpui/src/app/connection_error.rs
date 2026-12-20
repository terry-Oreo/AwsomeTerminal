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
                            .when(stored, |d| {
                                d.child(action_btn(
                                    "edit-failed-s3",
                                    tr("编辑书签"),
                                    theme::accent_cyan(),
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
                                    w.focus(&app.focus_handle, cx);
                                    app.toggle_bookmarks(cx);
                                }),
                            ))
                            .child(small_btn(
                                "back-address",
                                tr("修改地址"),
                                cx.listener(|app, _, w, cx| {
                                    app.s3_failure = None;
                                    w.focus(&app.quick_connect_input.focus_handle(cx), cx);
                                    cx.notify();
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
