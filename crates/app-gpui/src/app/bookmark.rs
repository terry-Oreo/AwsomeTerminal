use super::*;
use proto_s3::S3Preset;

fn preset_label(preset: Option<S3Preset>) -> &'static str {
    match preset {
        None => tr("自定义"),
        Some(S3Preset::Aws) => "AWS S3",
        Some(S3Preset::Aliyun) => tr("阿里云 OSS"),
        Some(S3Preset::OosClassicI) => tr("天翼云 OOS"),
        Some(S3Preset::Huawei) => tr("华为云 OBS"),
    }
}

fn preset_hint(preset: Option<S3Preset>) -> &'static str {
    tr(match preset {
        None => "自定义 S3 兼容服务。切换预设会重置连接参数并清空密钥。",
        Some(S3Preset::Aws) => {
            "美国东部（弗吉尼亚北部）· 请按桶所在区域同时修改 Region 和 Endpoint。"
        }
        Some(S3Preset::Aliyun) => "杭州 · 使用 OSS 的 S3 兼容域名和该服务的密钥，非原生 OSS 接口。",
        Some(S3Preset::OosClassicI) => {
            "仅限经典版 I 型 · 中国大陆统一入口。独立资源池请按控制台填写，其他产品用自定义。"
        }
        Some(S3Preset::Huawei) => {
            "北京四 · 仅限支持 S3 的桶。自动尝试 V4 / V2，不支持 OBS 原生签名。"
        }
    })
}

// The endpoint is stored separately from TLS, the port and the bucket. Never
// silently substitute the AWS endpoint when a provider field was cleared.
fn preset_endpoint(
    raw: &str,
    port: Option<u16>,
    tls: bool,
    region: &str,
) -> Result<(String, Option<u16>), String> {
    let invalid = || tr("请填写有效的服务域名，桶名和路径请单独填写。").to_string();
    let scheme = if tls { "https" } else { "http" };
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(char::is_whitespace) {
        return Err(invalid());
    }
    if region.trim().is_empty() || region.trim().chars().any(|c| c.is_whitespace() || c == '/') {
        return Err(tr("请按服务商控制台填写签名区域。").into());
    }
    let url = if raw.contains("://") {
        Url::parse(raw)
    } else {
        Url::parse(&format!("{scheme}://{raw}"))
    }
    .map_err(|_| invalid())?;
    if url.scheme() != scheme
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
        || matches!((port,url.port()), (Some(a),Some(b)) if a != b)
    {
        return Err(invalid());
    }
    Ok((
        url.host_str().ok_or_else(invalid)?.to_owned(),
        port.or(url.port()),
    ))
}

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
    key_only: bool,
    forget: bool,
    options: S3Options,
    preset: Option<S3Preset>,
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
        self.pending_delete = None;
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
            .filter(|p| p.protocol == protocol && protocol != ProtocolKind::S3)
        {
            p.default_path = Some(self.browser.current_dir.as_str().to_owned());
            p
        } else {
            SftpProfile::default()
        };
        let key_only = source.ssh_key_only();
        let mut options = source.s3_options();
        if editing.is_none() {
            // A quick connection may contain ephemeral credentials.
            options.session_token = None;
        }
        let nickname =
            cx.new(|cx| TextInput::new("留空使用主机名", cx).with_value(source.nickname));
        cx.on_next_frame(window, |app, w, cx| {
            if let Some(ModalState::SaveBookmark(form)) = &app.modal {
                cx.focus_view(&form.nickname, w);
            }
        });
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
                TextInput::new(if protocol.is_ftp() { "user" } else { "可选" }, cx)
                    .with_value(source.username.unwrap_or_default())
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
            key_only,
            forget: false,
            secret: cx.new(|cx| {
                TextInput::new(
                    if protocol == ProtocolKind::Sftp {
                        if editing.is_some_and(|p| p.ssh_login.is_some()) {
                            "留空保留原密码"
                        } else {
                            "填写后存入系统钥匙串"
                        }
                    } else if editing.is_some() && protocol == ProtocolKind::S3 {
                        "留空保留原密钥"
                    } else {
                        "保存到系统钥匙串"
                    },
                    cx,
                )
                .masked(true)
            }),
            options,
            preset: None,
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
        let result = form.profile(cx).and_then(|mut p| {
            if p.is_s3() {
                let secret = form.secret.read(cx).value().trim();
                if !secret.is_empty() {
                    self.bridge
                        .save_s3_secret(&p, secret)
                        .map_err(|e| tf!("保存密钥失败: {e}", "Could not save key: {e}"))?;
                }
            }
            let password = if p.protocol == ProtocolKind::Sftp && !p.ssh_key_only() {
                form.secret.read(cx).value()
            } else {
                ""
            };
            crate::passwords::save(
                &self.bridge.store,
                &crate::passwords::keychain(),
                &mut p,
                group,
                password,
                form.forget,
            )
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
                    self.groups.filter =
                        group.map_or(groups::Filter::Ungrouped, groups::Filter::Group);
                }
                if !bookmark_list::profile_matches(
                    &p,
                    &self.bookmark_filter.read(cx).value().trim().to_lowercase(),
                ) {
                    self.bookmark_filter.update(cx, |input, cx| input.clear(cx));
                }
                self.reload_bookmarks();
                self.selected_bookmark = Some(BookmarkTarget::Saved(p.id));
                cx.emit(BookmarksChanged);
                if self.bookmark_category != BookmarkCategory::All {
                    self.bookmark_category = if p.protocol.is_ftp() {
                        BookmarkCategory::Ftp
                    } else if p.is_s3() {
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
        (ProtocolKind::S3, "") => "s3.amazonaws.com",
        (_, "") => return Err(tr("请输入主机名或 IP 地址").into()),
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
    fn select_preset(&mut self, preset: Option<S3Preset>, cx: &mut Context<MySftpApp>) {
        if self.original.is_some() || self.preset == preset {
            return;
        }
        self.preset = preset;
        self.options = preset.map(S3Preset::options).unwrap_or(S3Options {
            inherit_aws_defaults: false,
            ..Default::default()
        });
        self.host = cx.new(|cx| {
            TextInput::new("host.example.com", cx)
                .with_value(preset.map(S3Preset::endpoint).unwrap_or_default())
        });
        self.region =
            cx.new(|cx| TextInput::new("Region", cx).with_value(self.options.region.clone()));
        for input in [
            &self.port,
            &self.user,
            &self.secret,
            &self.bucket,
            &self.path,
            &self.jump,
        ] {
            input.update(cx, |input, cx| input.clear(cx));
        }
        self.error = None;
    }

    fn preset_picker(&self, cx: &Context<MySftpApp>) -> gpui::Div {
        let services = std::iter::once(None).chain(S3Preset::ALL.into_iter().map(Some));
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(5.))
                    .children(services.enumerate().map(|(i, preset)| {
                        toggle_pill(
                            ("s3-preset", i),
                            preset_label(preset),
                            self.preset == preset,
                            cx.listener(move |app, _, window, cx| {
                                if let Some(ModalState::SaveBookmark(form)) = &mut app.modal {
                                    form.select_preset(preset, cx);
                                    cx.focus_view(&form.host, window);
                                    cx.notify();
                                }
                            }),
                        )
                    })),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme::text_secondary())
                    .child(preset_hint(self.preset)),
            )
    }

    fn profile(&self, cx: &App) -> Result<SftpProfile, String> {
        let raw = self.host.read(cx).value();
        let (host, port) = endpoint(self.protocol, raw, self.port.read(cx).value())?;
        let (host, port) =
            if self.protocol == ProtocolKind::S3 && !self.options.inherit_aws_defaults {
                preset_endpoint(
                    raw,
                    port,
                    self.options.use_tls,
                    self.region.read(cx).value(),
                )?
            } else {
                (host, port)
            };
        let mut p = match self.protocol {
            kind @ (ProtocolKind::Ftp | ProtocolKind::Ftps | ProtocolKind::FtpsImplicit) => {
                SftpProfile {
                    protocol: kind,
                    ..SftpProfile::new(&host)
                }
            }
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
        if p.protocol.is_ftp() {
            proto_sftp::rclone::ftp::validate(&p).map_err(|_| {
                tr("请单独填写主机名和 FTP 用户名，端口不要写在主机名中。").to_owned()
            })?;
        }
        if p.protocol == ProtocolKind::Sftp {
            p.set_ssh_key_only(self.key_only);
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
        } else if self.protocol == ProtocolKind::Sftp {
            if !self.forget && !self.key_only {
                fields.push(&self.secret);
            }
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
        let ftp = self.protocol.is_ftp();
        let title = match (self.original.is_some(), s3) {
            (true, _) if ftp => tr("编辑 FTP 书签"),
            (false, _) if ftp => tr("新建 FTP 连接"),
            (true, true) => tr("编辑 S3 书签"),
            (true, false) => tr("编辑 SSH 书签"),
            (false, true) => tr("新建 S3 连接"),
            (false, false) => tr("保存 SSH 书签"),
        };
        let choice = |id: &'static str, label: &'static str, active, change: fn(&mut Form)| {
            toggle_pill(
                id,
                label,
                active,
                cx.listener(move |app, _, w, cx| {
                    if let Some(ModalState::SaveBookmark(form)) = &mut app.modal {
                        let old = form.protocol;
                        let was_key_only = form.key_only;
                        change(form);
                        if was_key_only != form.key_only {
                            form.forget = false;
                            form.secret.update(cx, |input, cx| input.clear(cx));
                            cx.focus_view(&form.user, w);
                        }
                        form.error = None;
                        if old != form.protocol {
                            form.key_only = form
                                .original
                                .as_ref()
                                .is_some_and(SftpProfile::ssh_key_only);
                            form.forget = false;
                            form.secret =
                                cx.new(|cx| TextInput::new("保存到系统钥匙串", cx).masked(true));
                            if old.is_ftp() != form.protocol.is_ftp() {
                                form.user = cx.new(|cx| {
                                    TextInput::new(
                                        if form.protocol.is_ftp() {
                                            "user"
                                        } else {
                                            "可选"
                                        },
                                        cx,
                                    )
                                });
                                for input in [&form.port, &form.secret] {
                                    input.update(cx, |input, cx| input.clear(cx));
                                }
                            }
                            if form.original.is_none() {
                                form.select_preset(None, cx);
                            }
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
            .when(s3 && self.original.is_none(), |d| {
                d.child(self.preset_picker(cx))
            })
            .when(ftp, |d| {
                d.child(
                    options(tr("传输安全"))
                        .child(choice(
                            "bm-explicit",
                            tr("显式 FTPS"),
                            self.protocol == ProtocolKind::Ftps,
                            |f| f.protocol = ProtocolKind::Ftps,
                        ))
                        .child(choice(
                            "bm-implicit",
                            tr("隐式 FTPS"),
                            self.protocol == ProtocolKind::FtpsImplicit,
                            |f| f.protocol = ProtocolKind::FtpsImplicit,
                        ))
                        .child(choice(
                            "bm-plain",
                            tr("明文 FTP"),
                            self.protocol == ProtocolKind::Ftp,
                            |f| f.protocol = ProtocolKind::Ftp,
                        )),
                )
                .child(ftp_notice(self.protocol))
            })
            .child(field(Icon::Bookmark, tr("书签名称"), &self.nickname))
            .when(!self.groups.is_empty(), |d| {
                let items = std::iter::once((None, tr("未分组").to_string())).chain(
                    self.groups
                        .iter()
                        .map(|(id, name)| (Some(*id), name.clone())),
                );
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(Icon::Folder.view(14.).text_color(theme::text_muted()))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::text_secondary())
                                .child(tr("分组")),
                        )
                        .child(
                            div()
                                .id("bm-group-picker")
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .overflow_x_scroll()
                                .children(items.enumerate().map(|(i, (id, label))| {
                                    div().flex_none().whitespace_nowrap().child(toggle_pill(
                                        ("assign-group", i),
                                        label,
                                        self.group == id,
                                        cx.listener(move |s, _, _, cx| {
                                            if let Some(ModalState::SaveBookmark(form)) =
                                                &mut s.modal
                                            {
                                                form.group = id;
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                })),
                        ),
                )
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
            .when(!s3 && !ftp, |d| {
                d.child(
                    options(tr("SSH 认证"))
                        .child(choice("bm-auth-auto", tr("自动"), !self.key_only, |f| {
                            f.key_only = false
                        }))
                        .child(choice(
                            "bm-auth-key",
                            tr("仅密钥 / 证书"),
                            self.key_only,
                            |f| f.key_only = true,
                        )),
                )
            })
            .child(
                pair()
                    .child(
                        field(
                            Icon::User,
                            if s3 {
                                "Access Key ID"
                            } else if ftp {
                                tr("FTP 用户名（必填）")
                            } else {
                                tr("用户名")
                            },
                            &self.user,
                        )
                        .flex_1(),
                    )
                    .when(!s3 && !ftp && self.key_only, |d| {
                        let removing = self
                            .original
                            .as_ref()
                            .is_some_and(|p| p.ssh_login.is_some());
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap(px(5.))
                                .text_size(px(12.))
                                .text_color(theme::text_secondary())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .child(Icon::Key.view(14.).text_color(theme::accent_cyan()))
                                        .child(tr("使用 SSH 配置或 SSH Agent")),
                                )
                                .child(if removing {
                                    div()
                                        .text_color(theme::accent_red())
                                        .child(tr("保存时将移除已记住的密码"))
                                } else {
                                    div().child(tr("主机可填 ~/.ssh/config 中的别名"))
                                }),
                        )
                    })
                    .when(!s3 && !ftp && !self.forget && !self.key_only, |d| {
                        d.child(
                            field(Icon::Key, tr("记住 SSH 密码（可选）"), &self.secret).flex_1(),
                        )
                    })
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
            .when(!s3 && !ftp, |d| {
                d.when(
                    !self.key_only
                        && self
                            .original
                            .as_ref()
                            .is_some_and(|p| p.ssh_login.is_some()),
                    |row| {
                        row.child(
                            options(tr("钥匙串密码"))
                                .child(choice(
                                    "bm-keep",
                                    tr("保留或更新"),
                                    !self.forget,
                                    |f| f.forget = false,
                                ))
                                .child(choice(
                                    "bm-forget",
                                    tr("保存时忘记"),
                                    self.forget,
                                    |f| f.forget = true,
                                )),
                        )
                    },
                )
                .child(field(Icon::Network, tr("跳板机 · ProxyJump"), &self.jump))
            })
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
            .w(px(588.))
            .max_w(gpui::relative(0.94))
            .flex()
            .flex_col()
            .rounded(px(14.))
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
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(choice("bm-sftp", "SSH / SFTP", !s3 && !ftp, |f| {
                        f.protocol = ProtocolKind::Sftp
                    }))
                    .child(choice("bm-ftp", "FTP / FTPS", ftp, |f| {
                        if !f.protocol.is_ftp() {
                            f.protocol = ProtocolKind::Ftps;
                        }
                    }))
                    .child(choice("bm-s3", "S3", s3, |f| f.protocol = ProtocolKind::S3))
                    .child(crate::icons::popup_close("bm-close").on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| s.dismiss_bookmark(w, cx)),
                    )),
            )
            .child(
                div()
                    .id(("bookmark-fields", self.protocol as usize))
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
                    .rounded_b(px(13.))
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
                            .child(self.error.clone().unwrap_or_else(|| {
                                if ftp {
                                    tr("通过 rclone 连接，密码仅在连接时输入。").into()
                                } else {
                                    tr("Tab 切换字段 · ↵ 保存").into()
                                }
                            })),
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

pub(super) fn sftp_address(profile: &SftpProfile) -> String {
    let host = if profile.host.contains(':') && !profile.host.starts_with('[') {
        format!("[{}]", profile.host)
    } else {
        profile.host.clone()
    };
    let user = profile
        .username
        .as_deref()
        .filter(|u| !u.is_empty())
        .map(|u| format!("{u}@"))
        .unwrap_or_default();
    format!("{user}{host}:{}", profile.effective_port())
}

impl MySftpApp {
    pub(super) fn bookmark_actions(
        &self,
        bm: Arc<SftpProfile>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let id = bm.id;
        let row = div().flex_none().flex().items_center().gap(px(6.));
        if self.pending_delete == Some(id) {
            // Keep Cancel under the pointer that opened confirmation.
            return row
                .child(
                    div()
                        .id(SharedString::from(format!("confirm-bm-{id}")))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .px(px(8.))
                        .py(px(5.))
                        .text_color(theme::accent_red())
                        .bg(theme::tint(theme::accent_red(), 0.10))
                        .hover(|d| d.bg(theme::tint(theme::accent_red(), 0.18)))
                        .cursor_pointer()
                        .child(tr("确认删除"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if e.click_count != 1 || app.pending_delete != Some(id) {
                                    return;
                                }
                                app.pending_delete = None;
                                match app.bridge.delete_bookmark(id) {
                                    Ok(changed) => {
                                        app.reload_bookmarks();
                                        cx.emit(BookmarksChanged);
                                        if changed {
                                            app.set_status(tr("已删除书签"), false, cx);
                                        }
                                    }
                                    Err(err) => app.set_status(
                                        tf!(
                                            "删除书签失败 · {err}",
                                            "Could not delete bookmark · {err}"
                                        ),
                                        true,
                                        cx,
                                    ),
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(tiny_btn(
                    SharedString::from(format!("cancel-bm-{id}")),
                    tr("取消"),
                    cx.listener(|app, _, _, cx| {
                        app.pending_delete = None;
                        cx.notify();
                    }),
                ));
        }
        let action = |key: &str, icon: Icon, tip: &'static str, color| {
            div()
                .id(SharedString::from(format!("{key}-{id}")))
                .role(gpui::Role::Button)
                .aria_label(tip)
                .group("bookmark-action")
                .flex_none()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .tooltip(crate::terminal::hint(tip.to_string()))
                .hover(move |s| s.bg(theme::tint(color, 0.12)))
                .active(|d| d.opacity(0.8))
                .child(
                    icon.view(16.)
                        .group_hover("bookmark-action", move |i| i.text_color(color)),
                )
        };
        let launch = Arc::clone(&bm);
        row.child(bind_press(
            action(
                "connect-bm",
                Icon::Connect,
                tr("连接"),
                theme::accent_cyan(),
            ),
            cx.listener(move |app, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                if e.click_count <= 1 && app.pending_delete.take().is_none() {
                    w.focus(&app.focus_handle, cx);
                    app.connect_profile((*launch).clone(), cx);
                }
                cx.notify();
            }),
        ))
        .child(bind_press(
            action("edit-bm", Icon::Edit, tr("编辑书签"), theme::accent_cyan()),
            cx.listener(move |app, _, w, cx| {
                cx.stop_propagation();
                app.open_bookmark_modal(w, bm.protocol, Some(&bm), None, cx);
            }),
        ))
        .child(bind_press(
            action("del-bm", Icon::Trash, tr("删除书签"), theme::accent_red()),
            cx.listener(move |app, _, w, cx| {
                cx.stop_propagation();
                w.focus(&app.focus_handle, cx);
                app.selected_bookmark = None;
                app.pending_delete = Some(id);
                cx.notify();
            }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_form_accepts_edits_and_rejects_ambiguous_endpoints() {
        for preset in S3Preset::ALL {
            let options = preset.options();
            assert!(!preset_label(Some(preset)).is_empty());
            assert!(!preset_hint(Some(preset)).is_empty());
            let (host, port) =
                preset_endpoint(preset.endpoint(), None, true, &options.region).unwrap();
            assert_eq!(host, preset.endpoint());
            assert!(port.is_none());
        }
        assert_eq!(
            preset_endpoint("https://custom.invalid:9443/", None, true, "lab").unwrap(),
            ("custom.invalid".into(), Some(9443))
        );
        for input in [
            "",
            "https://user:secret@host",
            "host/bucket",
            "http://host",
            "host:0",
            "host?q=a",
        ] {
            assert!(preset_endpoint(input, None, true, "cn").is_err(), "{input}");
        }
        assert!(preset_endpoint("custom.invalid", None, true, " ").is_err());
        assert!(preset_endpoint("custom.invalid:9443", Some(9000), true, "lab").is_err());
    }

    #[test]
    fn optional_user_and_ipv6_addresses_are_unambiguous() {
        let mut p = SftpProfile::new("localhost");
        assert_eq!(sftp_address(&p), "localhost:22");
        p.host = "::1".into();
        p.username = Some("demo".into());
        assert_eq!(sftp_address(&p), "demo@[::1]:22");
    }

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
