//! One decision scope per user action, including all files in a directory.
#[cfg(not(target_os = "macos"))]
use crate::i18n::tr;
use crate::theme;
use core_proto::{ConflictContext, ConflictResolution as Decision};
use gpui::{AnyWindowHandle, AsyncApp};
#[cfg(target_os = "macos")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;
#[cfg(target_os = "macos")]
use std::ffi::{CString, c_char, c_void};
use std::future::Future;
#[cfg(target_os = "macos")]
use tokio::sync::oneshot;

tokio::task_local! {
    static BATCH: (bool, Cell<Option<Decision>>);
}

pub async fn batch<T>(upload: bool, work: impl Future<Output = T>) -> T {
    BATCH.scope((upload, Cell::new(None)), work).await
}

pub fn current() -> Option<(bool, Option<Decision>)> {
    BATCH
        .try_with(|(upload, choice)| (*upload, choice.get()))
        .ok()
}

pub fn remember(choice: Decision) {
    BATCH.with(|(_, previous)| previous.set(Some(choice)));
}

fn describe(size: Option<u64>, time: Option<i64>, exact: bool) -> String {
    let time = time
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| t.with_timezone(&chrono::Local).format("%F %T").to_string())
        .unwrap_or_else(|| "—".into());
    let size = match size {
        Some(n) if exact => format!("{n} B"),
        Some(n) => theme::format_bytes(n),
        None => "—".into(),
    };
    format!("{size}    {time}")
}

fn comparison(host: &str, upload: bool, ctx: &ConflictContext) -> [[String; 3]; 2] {
    let local = tf!("本机", "Local");
    let remote = tf!("远端 · {host}", "Remote · {host}");
    // Rounded sizes must never conceal a difference between conflicting files.
    let exact = ctx.local_size != ctx.remote_size
        && ctx.local_size.map(theme::format_bytes) == ctx.remote_size.map(theme::format_bytes);
    let mut endpoints = [
        [
            local,
            ctx.local_path.display().to_string(),
            describe(ctx.local_size, ctx.local_mtime, exact),
        ],
        [
            remote,
            ctx.remote_path.to_string(),
            describe(ctx.remote_size, ctx.remote_mtime, exact),
        ],
    ];
    if !upload {
        endpoints.swap(0, 1);
    }
    endpoints[0][0] = tf!("来源 · {}", "From · {}", endpoints[0][0]);
    endpoints[1][0] = tf!("目标 · {}", "To · {}", endpoints[1][0]);
    endpoints
}

fn choice(index: isize) -> Decision {
    match index {
        1 => Decision::Rename,
        2 => Decision::Skip,
        3 => Decision::Resume,
        4 => Decision::Overwrite,
        _ => Decision::Cancel,
    }
}

#[cfg(target_os = "macos")]
type Reply = oneshot::Sender<(Decision, bool)>;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn oreo_conflict_sheet(
        view: *mut c_void,
        reply: *mut c_void,
        prompt: *const *const c_char,
        source: *const *const c_char,
        target: *const *const c_char,
        actions: *const *const c_char,
    );
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
unsafe extern "C" fn oreo_conflict_reply(raw: *mut Reply, button: isize, apply: bool) {
    // OreoConflictReply owns this sender and consumes it exactly once.
    let reply = unsafe { Box::from_raw(raw) };
    let decision = choice(button);
    let _ = reply.send((decision, apply && decision != Decision::Cancel));
}

#[cfg(target_os = "macos")]
fn strings<const N: usize>(values: [String; N]) -> [CString; N] {
    values.map(|s| {
        CString::new(s.replace(char::is_control, "�")).expect("control characters removed")
    })
}

#[cfg(target_os = "macos")]
pub async fn ask(
    window: AnyWindowHandle,
    host: &str,
    upload: bool,
    ctx: ConflictContext,
    cx: &mut AsyncApp,
) -> (Decision, bool) {
    let prompt = strings([
        if upload {
            tf!(
                "上传目录中已有同名文件",
                "A file with this name exists on the server"
            )
        } else {
            tf!(
                "下载目录中已有同名文件",
                "A file with this name exists in the download folder"
            )
        },
        tf!(
            "比较来源和目标，再选择处理方式。",
            "Compare both files and choose an action."
        ),
        tf!(
            "应用到本批剩余冲突",
            "Apply to remaining conflicts in this batch"
        ),
        tf!(
            "自动更名，原文件不变。",
            "Use a new name and keep the existing file."
        ),
        tf!(
            "保留目标文件，不传输此项。",
            "Keep the destination and skip this transfer."
        ),
        tf!(
            "校验已有内容。无法续传时会单独询问是否覆盖。",
            "Check existing data. Ask before replacing if resume fails."
        ),
        tf!(
            "将替换上方的目标文件，无法撤销。",
            "Replace the destination above. This cannot be undone."
        ),
        tf!(
            "将替换本项和本批后续所有同名目标，无法撤销。",
            "Replace this file and all remaining conflicts. This cannot be undone."
        ),
        tf!("全部覆盖", "Replace All"),
    ]);
    let [source, target] = comparison(host, upload, &ctx).map(strings);
    let actions = strings([
        tf!("保留两份", "Keep Both"),
        tf!("跳过", "Skip"),
        tf!("续传", "Resume"),
        tf!("覆盖", "Replace"),
        tf!("取消", "Cancel"),
    ]);
    let (reply, answer) = oneshot::channel();
    let Ok(true) = window.update(cx, |_, w, _| {
        let Ok(handle) = HasWindowHandle::window_handle(w) else {
            return false;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return false;
        };
        // AppKit copies all UTF-8 strings before returning. Only the reply is
        // transferred to the sheet, which can outlive its originating file tab.
        unsafe {
            oreo_conflict_sheet(
                handle.ns_view.as_ptr(),
                Box::into_raw(Box::new(reply)).cast(),
                prompt.each_ref().map(|s| s.as_ptr()).as_ptr(),
                source.each_ref().map(|s| s.as_ptr()).as_ptr(),
                target.each_ref().map(|s| s.as_ptr()).as_ptr(),
                actions.each_ref().map(|s| s.as_ptr()).as_ptr(),
            )
        }
        true
    }) else {
        return (Decision::Cancel, false);
    };
    answer.await.unwrap_or((Decision::Cancel, false))
}

#[cfg(not(target_os = "macos"))]
pub async fn ask(
    window: AnyWindowHandle,
    host: &str,
    upload: bool,
    ctx: ConflictContext,
    cx: &mut AsyncApp,
) -> (Decision, bool) {
    use gpui::{PromptButton, PromptLevel};
    let rows = comparison(host, upload, &ctx);
    let detail = rows.map(|row| row.join("\n")).join("\n\n");
    let cancelled = (Decision::Cancel, false);
    let Ok(answer) = window.update(cx, |_, w, cx| {
        w.prompt(
            PromptLevel::Warning,
            &tf!("已存在同名文件", "A file with this name already exists"),
            Some(&detail),
            &[
                PromptButton::cancel(tr("取消")),
                PromptButton::new(tf!("保留两份", "Keep Both")),
                PromptButton::new(tf!("跳过", "Skip")),
                PromptButton::new(tf!("续传", "Resume")),
                PromptButton::new(tf!("覆盖…", "Replace…")),
            ],
            cx,
        )
    }) else {
        return cancelled;
    };
    let index = answer.await.unwrap_or(0);
    let decision = choice(index as isize);
    if decision == Decision::Cancel {
        return cancelled;
    }
    let Ok(answer) = window.update(cx, |_, w, cx| {
        let replace = decision == Decision::Overwrite;
        let warning = tf!(
            "将替换目标文件，无法撤销。",
            "Replacing destination files cannot be undone."
        );
        w.prompt(
            if replace {
                PromptLevel::Warning
            } else {
                PromptLevel::Info
            },
            &tf!(
                "将操作应用到哪些文件？",
                "Which files should this apply to?"
            ),
            replace.then_some(warning.as_str()),
            &[
                PromptButton::cancel(tr("取消")),
                PromptButton::new(if replace {
                    tf!("覆盖此文件", "Replace This File")
                } else {
                    tf!("仅此文件", "This File Only")
                }),
                PromptButton::new(if replace {
                    tf!("全部覆盖", "Replace All")
                } else {
                    tf!("本批剩余冲突", "Remaining Conflicts")
                }),
            ],
            cx,
        )
    }) else {
        return cancelled;
    };
    match answer.await {
        Ok(1) => (decision, false),
        Ok(2) => (decision, true),
        _ => cancelled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_defaults_to_non_destructive_action_and_orders_by_direction() {
        assert_eq!(choice(1), Decision::Rename);
        assert_eq!(choice(2), Decision::Skip);
        assert_eq!(choice(3), Decision::Resume);
        assert_eq!(choice(4), Decision::Overwrite);
        assert_eq!(choice(5), Decision::Cancel);
        assert_eq!(choice(-999), Decision::Cancel);
        let mut ctx = ConflictContext {
            local_path: "/local/atlas".into(),
            remote_path: core_model::RemotePath::new("/remote/atlas"),
            local_size: None,
            remote_size: Some(4096),
            local_mtime: None,
            remote_mtime: Some(0),
        };
        for upload in [true, false] {
            let rows = comparison("dev-01", upload, &ctx);
            let local = &rows[usize::from(!upload)];
            let remote = &rows[usize::from(upload)];
            assert_eq!(local[1], "/local/atlas");
            assert_eq!(local[2], "—    —");
            assert!(remote[0].contains("dev-01"));
            assert_eq!(remote[1], "/remote/atlas");
            assert!(remote[2].contains("4.0 KiB"));
        }
        ctx.local_size = Some(4097);
        let rows = comparison("dev-01", true, &ctx);
        assert!(rows[0][2].starts_with("4097 B"));
        assert!(rows[1][2].starts_with("4096 B"));
    }

    #[tokio::test]
    async fn decisions_are_local_to_a_batch_and_fail_closed() {
        assert_eq!(choice(0), Decision::Cancel);
        assert_eq!(choice(99), Decision::Cancel);
        batch(true, async {
            remember(choice(4));
            batch(false, async {
                assert_eq!(current(), Some((false, None)));
                remember(choice(1));
            })
            .await;
            assert_eq!(current(), Some((true, Some(Decision::Overwrite))));
        })
        .await;
        assert_eq!(current(), None);
    }
}
