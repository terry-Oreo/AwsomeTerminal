//! Check the session identities again after a native confirmation sheet closes.
use super::*;
use uuid::Uuid;

fn requires_confirmation(
    exited: bool,
    remote: bool,
    busy: bool,
    known: bool,
    protect_unknown: bool,
) -> bool {
    !exited && (remote || busy || (!known && protect_unknown))
}

impl Remote {
    pub(super) fn endpoint(&self) -> String {
        let user = self
            .username
            .as_deref()
            .filter(|u| !u.is_empty())
            .map(|u| format!("{u}@"))
            .unwrap_or_default();
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        format!("{user}{host}{port}")
    }
}

impl Pane {
    pub(super) fn close_reason(&self, prefs: &Preferences) -> Option<String> {
        let remote = self.active_remote();
        if !requires_confirmation(
            self.exited,
            remote.is_some(),
            self.shell.busy,
            self.shell.status.is_some(),
            prefs.confirm_unknown,
        ) {
            return None;
        }
        let target = remote
            .map(Remote::endpoint)
            .unwrap_or_else(|| tr("本地终端").to_owned());
        if let Some(name) = remote.and_then(|r| r.tmux.as_deref()) {
            return Some(tf!(
                "{target} · 将断开 tmux 客户端（{name}）",
                "{target} · Disconnect tmux client ({name})"
            ));
        }
        if self.shell.busy {
            // Never echo arguments or complete commands into the native alert.
            let command = self
                .shell
                .prompts
                .last()
                .and_then(|m| m.cmd.split_whitespace().next())
                .filter(|word| {
                    word.len() <= 40
                        && word
                            .chars()
                            .all(|c| c.is_alphanumeric() || "/._-".contains(c))
                })
                .map(|word| format!(" · {word}"))
                .unwrap_or_default();
            return Some(tf!(
                "{target} · 前台任务运行中{command}",
                "{target} · Foreground job running{command}"
            ));
        }
        Some(if remote.is_some() {
            tf!(
                "{target} · 将断开 SSH 连接",
                "{target} · SSH will disconnect"
            )
        } else {
            tf!(
                "{target} · 无法确认是否空闲",
                "{target} · Job status unavailable"
            )
        })
    }
}

pub(super) fn summary(reasons: &[String]) -> String {
    let mut text = reasons
        .iter()
        .take(4)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    if reasons.len() > 4 {
        let n = reasons.len() - 4;
        text.push_str(&tf!("\n另有 {n} 个会话", "\n{n} more sessions"));
    }
    text.push_str(&tf!(
        "\n\n关闭可能会中断任务。",
        "\n\nClosing may interrupt work."
    ));
    text
}

impl Workspace {
    pub(super) fn guard_pane(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.current() else {
            return false;
        };
        let Some(reason) = p.close_reason(&self.prefs) else {
            return false;
        };
        let session = p.session.id;
        let title = tf!("关闭当前分屏？", "Close this pane?");
        let text = summary(std::slice::from_ref(&reason));
        let reply = w.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some(&text),
            &[
                gpui::PromptButton::cancel(tr("取消")),
                gpui::PromptButton::new(tr("关闭")),
            ],
            cx,
        );
        let main = self.main_window.downcast::<Self>().unwrap();
        cx.spawn(async move |_, cx| {
            if matches!(reply.await, Ok(1)) {
                let _ = main.update(cx, |s, w, cx| {
                    if !s.show_files
                        && s.current().is_some_and(|p| {
                            p.session.id == session
                                && p.close_reason(&s.prefs).is_none_or(|r| r == reason)
                        })
                    {
                        s.action(Action::ConfirmedClose, w, cx);
                    }
                });
            }
        })
        .detach();
        true
    }

    fn at_risk(&self) -> Vec<(Uuid, String)> {
        if self.prefs.restore {
            return vec![];
        }
        self.tabs
            .iter()
            .flat_map(|t| &t.panes)
            .filter_map(|p| {
                p.close_reason(&self.prefs)
                    .map(|reason| (p.session.id, reason))
            })
            .collect()
    }

    pub(super) fn install_close_guard(w: &Window, cx: &Context<Self>) {
        let owner = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            owner
                .update(cx, |s, cx| {
                    let sessions = s.at_risk();
                    if sessions.is_empty() {
                        return true;
                    }
                    let title = tf!("关闭此窗口？", "Close this window?");
                    let reasons = sessions.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>();
                    let reply = w.prompt(
                        gpui::PromptLevel::Warning,
                        &title,
                        Some(&summary(&reasons)),
                        &[
                            gpui::PromptButton::cancel(tr("取消")),
                            gpui::PromptButton::new(tr("关闭")),
                        ],
                        cx,
                    );
                    let main = s.main_window.downcast::<Self>().unwrap();
                    cx.spawn(async move |_, cx| {
                        if matches!(reply.await, Ok(1)) {
                            let _ = main.update(cx, |s, w, _| {
                                if s.at_risk().iter().all(|p| sessions.contains(p)) {
                                    w.remove_window();
                                }
                            });
                        }
                    })
                    .detach();
                    false
                })
                .unwrap_or(true)
        });
    }

    fn unprotected_sessions(cx: &gpui::App) -> Vec<(Uuid, String)> {
        cx.windows()
            .into_iter()
            .filter_map(|h| h.downcast::<Self>())
            .filter_map(|h| h.read(cx).ok())
            .flat_map(|s| s.at_risk())
            .collect()
    }

    pub(super) fn request_quit(cx: &mut gpui::App) {
        let sessions = Self::unprotected_sessions(cx);
        let window = cx
            .active_window()
            .or_else(|| cx.windows().into_iter().next());
        let Some(window) = window.filter(|_| !sessions.is_empty()) else {
            cx.quit();
            return;
        };
        let _ = window.update(cx, |_, w, cx| {
            let reasons = sessions.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>();
            let title = tf!("退出 OreoTerm？", "Quit OreoTerm?");
            let reply = w.prompt(
                gpui::PromptLevel::Warning,
                &title,
                Some(&summary(&reasons)),
                &[
                    gpui::PromptButton::cancel(tr("取消")),
                    gpui::PromptButton::new(tr("退出 OreoTerm")),
                ],
                cx,
            );
            cx.spawn(async move |cx| {
                if matches!(reply.await, Ok(1)) {
                    cx.update(|cx| {
                        if Self::unprotected_sessions(cx)
                            .iter()
                            .all(|p| sessions.contains(p))
                        {
                            cx.quit();
                        }
                    });
                }
            })
            .detach();
        });
    }
}

#[test]
fn close_guard_distinguishes_idle_busy_remote_and_unknown() {
    assert!(!requires_confirmation(false, false, false, true, true));
    assert!(requires_confirmation(false, false, true, true, false));
    assert!(requires_confirmation(false, true, false, true, false));
    assert!(requires_confirmation(false, false, false, false, true));
    assert!(!requires_confirmation(false, false, false, false, false));
    assert!(!requires_confirmation(true, true, true, false, true));
}
