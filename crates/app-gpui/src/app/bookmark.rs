use super::*;

pub(super) struct Form {
    original: Option<SftpProfile>,
    group: Option<i64>,
    groups: Vec<(i64, String)>,
    protocol: ProtocolKind,
    nickname: Entity<TextInput>,
    host: Entity<TextInput>,
    port: Entity<TextInput>,
    user: Entity<TextInput>,
    jump: Entity<TextInput>,
    path: Entity<TextInput>,
    region: Entity<TextInput>,
    bucket: Entity<TextInput>,
    secret: Entity<TextInput>,
    options: S3Options,
    error: Option<String>,
}

impl MySftpApp {
    pub(super) fn open_bookmark_modal(
        &mut self,
        window: &mut Window,
        protocol: ProtocolKind,
        editing: Option<&SftpProfile>,
        ssh: Option<&SshConfigHost>,
        cx: &mut Context<Self>,
    ) {
        let source = if let Some(bm) = editing {
            bm.clone()
        } else if let Some(ssh) = ssh {
            SftpProfile {
                port: ssh.port,
                username: ssh.user.clone(),
                ..SftpProfile::new(&ssh.alias)
            }
        } else if let Some(mut p) = self
            .bridge
            .active_profile()
            .filter(|p| p.protocol == protocol)
        {
            p.default_path = Some(self.browser.current_dir.as_str().to_owned());
            p
        } else {
            SftpProfile::default()
        };
        let mut options = source.s3_options();
        if editing.is_none() {
            // A quick connection may contain ephemeral credentials.
            options.session_token = None;
        }
        let nickname =
            cx.new(|cx| TextInput::new("留空使用主机名", cx).with_value(source.nickname));
        cx.focus_view(&nickname, window);
        let form = Form {
            original: editing.cloned(),
            group: match editing {
                Some(p) => self.groups.catalog.members.get(&p.id).copied(),
                None => self.groups.filter.id(),
            },
            groups: self.groups.catalog.names.clone(),
            protocol,
            nickname,
            host: cx.new(|cx| TextInput::new("host.example.com", cx).with_value(source.host)),
            port: cx.new(|cx| {
                TextInput::new("默认", cx)
                    .with_value(source.port.map(|p| p.to_string()).unwrap_or_default())
            }),
            user: cx.new(|cx| {
                TextInput::new("可选", cx).with_value(source.username.unwrap_or_default())
            }),
            jump: cx.new(|cx| {
                TextInput::new("user@jump:2222,second", cx)
                    .with_value(source.proxy_jump.unwrap_or_default())
            }),
            path: cx.new(|cx| {
                TextInput::new("/", cx).with_value(source.default_path.unwrap_or_default())
            }),
            region: cx.new(|cx| TextInput::new("us-east-1", cx).with_value(options.region.clone())),
            bucket: cx.new(|cx| {
                TextInput::new("留空列出所有桶", cx)
                    .with_value(options.bucket.clone().unwrap_or_default())
            }),
            secret: cx.new(|cx| {
                TextInput::new(
                    if editing.is_some() && protocol == ProtocolKind::S3 {
                        "留空保留原密钥"
                    } else {
                        "保存到系统钥匙串"
                    },
                    cx,
                )
                .masked(true)
            }),
            options,
            error: None,
        };
        self.modal = Some(ModalState::SaveBookmark(form));
        cx.notify();
    }

    pub(super) fn dismiss_bookmark(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        w.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn save_bookmark_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ModalState::SaveBookmark(form)) = &mut self.modal else {
            return;
        };
        let group = form.group;
        let result = form.profile(cx).and_then(|p| {
            if p.is_s3() {
                let secret = form.secret.read(cx).value().trim();
                if !secret.is_empty() {
                    self.bridge
                        .save_s3_secret(&p, secret)
                        .map_err(|e| tf!("保存密钥失败: {e}", "Could not save key: {e}"))?;
                }
            }
            self.bridge
                .save_bookmark(&p, group)
                .map_err(|e| tf!("保存书签失败: {e}", "Could not save bookmark: {e}"))?;
            Ok(p)
        });
        match result {
            Err(msg) => {
                form.error = Some(msg);
                cx.notify();
            }
            Ok(p) => {
                self.dismiss_bookmark(w, cx);
                if self.groups.filter != groups::Filter::All {
                    self.groups.filter = group.map_or(groups::Filter::Ungrouped, groups::Filter::Group);
                }
                self.reload_bookmarks();
                cx.emit(BookmarksChanged);
                if self.bookmark_category != BookmarkCategory::All {
                    self.bookmark_category = if p.is_s3() {
                        BookmarkCategory::S3
                    } else {
                        BookmarkCategory::Sftp
                    };
                }
                self.set_status(
                    tf!("已保存书签 {}", "Saved bookmark {}", p.nickname),
                    false,
                    cx,
                );
            }
        }
    }
}

fn endpoint(
    protocol: ProtocolKind,
    host: &str,
    port: &str,
) -> Result<(String, Option<u16>), String> {
    let host = match (protocol, host.trim()) {
        (ProtocolKind::Sftp, "") => return Err(tr("请输入主机名或 IP 地址").into()),
        (ProtocolKind::S3, "") => "s3.amazonaws.com",
        (_, host) => host,
    };
    let port = match port.trim() {
        "" => None,
        s => Some(
            s.parse::<u16>()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| tr("端口应为 1 到 65535 的整数").to_owned())?,
        ),
    };
    Ok((host.to_owned(), port))
}

impl Form {
    fn profile(&self, cx: &App) -> Result<SftpProfile, String> {
        let (host, port) = endpoint(
            self.protocol,
            self.host.read(cx).value(),
            self.port.read(cx).value(),
        )?;
        let mut p = match self.protocol {
            ProtocolKind::Sftp => SftpProfile::new(&host),
            ProtocolKind::S3 => SftpProfile::new_s3(&host),
        };
        if let Some(original) = &self.original {
            if original.protocol == self.protocol {
                p.clone_from(original);
            }
            p.id = original.id;
        }
        let value = |field: &Entity<TextInput>| {
            let s = field.read(cx).value().trim();
            (!s.is_empty()).then(|| s.to_owned())
        };
        p.nickname = value(&self.nickname).unwrap_or_else(|| host.clone());
        p.host = host;
        p.port = port;
        p.username = value(&self.user);
        p.default_path = value(&self.path);
        if !p.is_s3() {
            p.proxy_jump = value(&self.jump);
            if let Some(jump) = &p.proxy_jump {
                proto_sftp::JumpHop::parse_list(jump).map_err(|e| e.to_string())?;
                if p.proxy_command.is_some() {
                    return Err(tr("不能同时使用 ProxyJump 和 ProxyCommand").into());
                }
            }
        }
        if p.is_s3() {
            p.s3 = Some(S3Options {
                bucket: value(&self.bucket),
                region: value(&self.region).unwrap_or_else(|| "us-east-1".into()),
                ..self.options.clone()
            });
        }
        Ok(p)
    }

    pub(super) fn focus_next(&self, backward: bool, w: &mut Window, cx: &mut Context<MySftpApp>) {
        let mut fields = vec![&self.nickname, &self.host, &self.port, &self.user];
        if self.protocol == ProtocolKind::S3 {
            fields.extend([&self.secret, &self.region, &self.bucket]);
        } else {
            fields.push(&self.jump);
        }
        fields.push(&self.path);
        let next = fields
            .iter()
            .position(|field| field.focus_handle(cx).is_focused(w))
            .map(|i| (i + if backward { fields.len() - 1 } else { 1 }) % fields.len())
            .unwrap_or_default();
        cx.focus_view(fields[next], w);
        cx.notify();
    }

    pub(super) fn render(&self, window: &Window, cx: &mut Context<MySftpApp>) -> gpui::Div {
        let s3 = self.protocol == ProtocolKind::S3;
        let title = match (self.original.is_some(), s3) {
            (true, true) => tr("编辑 S3 书签"),
            (true, false) => tr("编辑 SFTP 书签"),
            (false, true) => tr("保存 S3 书签"),
            (false, false) => tr("保存 SFTP 书签"),
        };
        let choice = |id: &'static str, label: &'static str, active, change: fn(&mut Form)| {
            toggle_pill(
                id,
                label,
                active,
                cx.listener(move |app, _, w, cx| {
                    if let Some(ModalState::SaveBookmark(form)) = &mut app.modal {
                        let old = form.protocol;
                        change(form);
                        form.error = None;
                        if old != form.protocol {
                            cx.focus_view(&form.host, w);
                        }
                        cx.notify();
                    }
                }),
            )
        };
        let o = &self.options;
        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(20.))
            .py(px(14.))
            .child(field(Icon::Bookmark, tr("书签名称"), &self.nickname))
            .when(!self.groups.is_empty(), |d| {
                let items = std::iter::once((None, tr("未分组").to_string()))
                    .chain(self.groups.iter().map(|(id, name)| (Some(*id), name.clone())));
                d.child(div().flex().items_center().gap(px(8.))
                    .child(Icon::Folder.view(14.).text_color(theme::accent_cyan()))
                    .child(div().text_size(px(12.)).text_color(theme::text_secondary()).child(tr("分组")))
                    .child(div().id("bm-group-picker").flex().flex_1().min_w_0().gap(px(4.)).overflow_x_scroll()
                        .children(items.enumerate().map(|(i,(id,label))| {
                            div().flex_none().whitespace_nowrap().child(toggle_pill(("assign-group",i),label,self.group==id,
                                cx.listener(move |s,_,_,cx| {
                                    if let Some(ModalState::SaveBookmark(form))=&mut s.modal {
                                        form.group=id;
                                        cx.notify();
                                    }
                                })))
                        }))))
            })
            .child(
                pair()
                    .child(
                        field(
                            if s3 { Icon::Cloud } else { Icon::Server },
                            if s3 { "S3 Endpoint" } else { tr("主机") },
                            &self.host,
                        )
                        .flex_1(),
                    )
                    .child(field(Icon::Port, tr("端口"), &self.port).w(px(112.))),
            )
            .child(
                pair()
                    .child(
                        field(
                            Icon::User,
                            if s3 { "Access Key ID" } else { tr("用户名") },
                            &self.user,
                        )
                        .flex_1(),
                    )
                    .when(s3, |d| {
                        d.child(field(Icon::Key, "Secret Access Key", &self.secret).flex_1())
                    }),
            )
            .when(s3, |d| {
                d.child(
                    pair()
                        .child(field(Icon::Globe, "Region", &self.region).flex_1())
                        .child(field(Icon::Drive, "Bucket", &self.bucket).flex_1()),
                )
            })
            .when(!s3, |d| d.child(field(Icon::Network, tr("跳板机 · ProxyJump"), &self.jump)))
            .child(field(Icon::Folder, tr("默认远程目录"), &self.path))
            .when(s3, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .border_t_1()
                        .border_color(theme::border())
                        .pt(px(12.))
                        .child(
                            options(tr("签名"))
                                .child(choice(
                                    "sig-auto",
                                    "Auto",
                                    o.signature_version == S3SignatureVersion::Auto,
                                    |f| f.options.signature_version = S3SignatureVersion::Auto,
                                ))
                                .child(choice(
                                    "sig-v4",
                                    "SigV4",
                                    o.signature_version == S3SignatureVersion::V4,
                                    |f| f.options.signature_version = S3SignatureVersion::V4,
                                ))
                                .child(choice(
                                    "sig-v2",
                                    tr("SigV2(老)"),
                                    o.signature_version == S3SignatureVersion::V2,
                                    |f| f.options.signature_version = S3SignatureVersion::V2,
                                ))
                                .child(choice(
                                    "sig-anon",
                                    tr("匿名"),
                                    o.signature_version == S3SignatureVersion::Anonymous,
                                    |f| f.options.signature_version = S3SignatureVersion::Anonymous,
                                )),
                        )
                        .child(
                            options(tr("寻址方式"))
                                .child(choice(
                                    "style-auto",
                                    "Auto",
                                    o.addressing_style == S3AddressingStyle::Auto,
                                    |f| f.options.addressing_style = S3AddressingStyle::Auto,
                                ))
                                .child(choice(
                                    "style-path",
                                    "Path",
                                    o.addressing_style == S3AddressingStyle::Path,
                                    |f| f.options.addressing_style = S3AddressingStyle::Path,
                                ))
                                .child(choice(
                                    "style-host",
                                    "Virtual",
                                    o.addressing_style == S3AddressingStyle::VirtualHosted,
                                    |f| {
                                        f.options.addressing_style =
                                            S3AddressingStyle::VirtualHosted
                                    },
                                )),
                        )
                        .child(
                            options("List API")
                                .child(choice(
                                    "list-auto",
                                    "Auto",
                                    o.list_api_version == S3ListApiVersion::Auto,
                                    |f| f.options.list_api_version = S3ListApiVersion::Auto,
                                ))
                                .child(choice(
                                    "list-v2",
                                    "V2",
                                    o.list_api_version == S3ListApiVersion::V2,
                                    |f| f.options.list_api_version = S3ListApiVersion::V2,
                                ))
                                .child(choice(
                                    "list-v1",
                                    tr("V1(老)"),
                                    o.list_api_version == S3ListApiVersion::V1,
                                    |f| f.options.list_api_version = S3ListApiVersion::V1,
                                )),
                        )
                        .child(
                            options(tr("传输安全"))
                                .child(choice(
                                    "tls",
                                    if o.use_tls { "HTTPS" } else { "HTTP" },
                                    o.use_tls,
                                    |f| f.options.use_tls = !f.options.use_tls,
                                ))
                                .child(choice(
                                    "insecure",
                                    tr("允许自签证书"),
                                    o.allow_invalid_certs,
                                    |f| {
                                        f.options.allow_invalid_certs =
                                            !f.options.allow_invalid_certs
                                    },
                                )),
                        ),
                )
            });
        div()
            .w(px(552.))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .shadow_lg()
            .overflow_hidden()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_strong())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .px(px(20.))
                    .h(px(58.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(Icon::Bookmark.view(19.).text_color(theme::accent_cyan()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(choice("bm-sftp", "SFTP", !s3, |f| {
                        f.protocol = ProtocolKind::Sftp
                    }))
                    .child(choice("bm-s3", "S3", s3, |f| f.protocol = ProtocolKind::S3)),
            )
            .child(
                div()
                    .id(("bookmark-fields", s3 as usize))
                    .overflow_y_scroll()
                    .max_h(window.viewport_size().height - px(210.))
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .px(px(20.))
                    .py(px(14.))
                    .bg(theme::bg_sidebar())
                    .rounded_b(px(15.))
                    .border_t_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.5))
                            .text_color(if self.error.is_some() {
                                theme::accent_red()
                            } else {
                                theme::text_muted()
                            })
                            .child(
                                self.error
                                    .clone()
                                    .unwrap_or_else(|| tr("Tab 切换字段 · ↵ 保存").into()),
                            ),
                    )
                    .child(small_btn(
                        "bm-cancel",
                        tr("取消"),
                        cx.listener(|s, _, w, cx| s.dismiss_bookmark(w, cx)),
                    ))
                    .child(action_btn(
                        "bookmark-save",
                        tr("保存"),
                        theme::accent_cyan(),
                        cx.listener(|s, _, w, cx| s.save_bookmark_form(w, cx)),
                    )),
            )
    }
}

fn pair() -> gpui::Div {
    div().flex().gap(px(14.)).flex_none()
}

fn options(title: &'static str) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(12.))
        .text_color(theme::text_secondary())
        .child(div().w(px(98.)).child(title))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bookmark_endpoint_defaults_and_errors() {
        assert!(endpoint(ProtocolKind::Sftp, "  ", "22").is_err());
        assert_eq!(
            endpoint(ProtocolKind::S3, "", "").unwrap(),
            ("s3.amazonaws.com".into(), None)
        );
        assert_eq!(
            endpoint(ProtocolKind::Sftp, " host ", " 22 ").unwrap(),
            ("host".into(), Some(22))
        );
        for port in ["0", "abc", "65536"] {
            assert!(endpoint(ProtocolKind::Sftp, "host", port).is_err());
        }
    }
}
