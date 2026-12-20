//! One decision scope per user action, including all files in a directory.
use crate::i18n::tr;
use core_proto::{ConflictContext, ConflictResolution as Decision};
use gpui::{AnyWindowHandle, AsyncApp, PromptButton, PromptLevel};
use std::cell::Cell;
use std::future::Future;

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

fn describe(size: Option<u64>, time: Option<i64>) -> String {
    let time = time
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| t.with_timezone(&chrono::Local).format("%F %T").to_string())
        .unwrap_or_else(|| "—".into());
    format!(
        "{} B   {time}",
        size.map(|s| s.to_string()).unwrap_or_else(|| "—".into())
    )
}

fn choice(index: usize) -> Decision {
    match index {
        1 => Decision::Skip,
        2 => Decision::Rename,
        3 => Decision::Resume,
        4 => Decision::Overwrite,
        _ => Decision::Cancel,
    }
}

pub async fn ask(
    window: AnyWindowHandle,
    host: &str,
    upload: bool,
    ctx: ConflictContext,
    cx: &mut AsyncApp,
) -> (Decision, bool) {
    let local = ctx.local_path.display();
    let remote = ctx.remote_path;
    let a = describe(ctx.local_size, ctx.local_mtime);
    let b = describe(ctx.remote_size, ctx.remote_mtime);
    let detail = tf!(
        "本地  {local}\n{a}\n远端  {host}  {remote}\n{b}\n续传无法匹配时会重新传输并覆盖目标。",
        "Local  {local}\n{a}\nRemote  {host}  {remote}\n{b}\nResume replaces the destination if a full transfer is needed."
    );
    let title = if upload {
        tf!("上传目标已存在", "Upload destination exists")
    } else {
        tf!("下载目标已存在", "Download destination exists")
    };
    let mut all = false;
    loop {
        let mut buttons = vec![
            PromptButton::cancel(tr("取消")),
            PromptButton::new(tf!("跳过", "Skip")),
            PromptButton::new(tf!("保留两份", "Keep Both")),
            PromptButton::new(tf!("续传", "Resume")),
            PromptButton::new(tf!("覆盖", "Overwrite")),
        ];
        if !all {
            buttons.push(PromptButton::new(tf!(
                "为本批剩余冲突选择操作…",
                "Choose for all remaining conflicts…"
            )));
        }
        let message = if all {
            tf!("对本批所有剩余冲突执行", "Apply to all remaining conflicts")
        } else {
            title.clone()
        };
        let Ok(answer) = window.update(cx, |_, w, cx| {
            w.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
        }) else {
            return (Decision::Cancel, false);
        };
        let index = answer.await.unwrap_or(0);
        if index == 5 && !all {
            all = true;
        } else {
            return (choice(index), all);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
