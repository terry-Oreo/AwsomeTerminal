use super::*;
use core_transfer::manager::TransferLimits;

pub(super) struct Limits {
    fields: [Entity<TextInput>; 3],
    verify: bool,
    error: Option<String>,
}

fn parse(values: [&str; 3], verify: bool) -> Option<TransferLimits> {
    let [parallel, up, down] = values;
    let concurrency = parallel.trim().parse().ok()?;
    if !(1..=32).contains(&concurrency) {
        return None;
    }
    Some(TransferLimits {
        concurrency,
        upload_bps: up.trim().parse::<u64>().ok()?.checked_mul(1024)?,
        download_bps: down.trim().parse::<u64>().ok()?.checked_mul(1024)?,
        verify,
    })
}

impl Limits {
    pub(super) fn open(s: &mut MySftpApp, cx: &mut Context<MySftpApp>) {
        s.context_menu = None;
        let current = s.bridge.manager.limits();
        let fields = [
            current.concurrency as u64,
            current.upload_bps / 1024,
            current.download_bps / 1024,
        ]
        .map(|n| cx.new(|cx| TextInput::new("0", cx).with_value(n.to_string())));
        s.modal = Some(ModalState::Limits(Self {
            fields,
            verify: current.verify,
            error: None,
        }));
        cx.notify();
    }

    pub(super) fn render(&self, cx: &mut Context<MySftpApp>) -> gpui::Div {
        let labels = [
            tf!("并发文件数（1–32）", "Parallel files (1–32)"),
            tf!("上传 KiB/s（0 不限）", "Upload KiB/s (0 unlimited)"),
            tf!("下载 KiB/s（0 不限）", "Download KiB/s (0 unlimited)"),
        ];
        modal_card(
            tf!("传输设置 · 所有标签", "Transfers · All tabs"),
            div()
                .flex()
                .flex_col()
                .text_size(px(12.))
                .gap(px(8.))
                .children(labels.into_iter().zip(&self.fields).map(|(title, input)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(title)
                        .child(input.clone())
                }))
                .child(toggle_pill(
                    "verify-transfer",
                    tf!("传输完成后校验 SHA-256", "Verify SHA-256 after transfer"),
                    self.verify,
                    cx.listener(|s, _, _, cx| {
                        if let Some(ModalState::Limits(l)) = &mut s.modal {
                            l.verify = !l.verify;
                            cx.notify();
                        }
                    }),
                ))
                .when_some(self.error.clone(), |d, e| {
                    d.child(div().text_color(theme::accent_red()).child(e))
                }),
            tr("取消"),
            tr("应用"),
            cx.listener(|s, _, _, cx| {
                s.modal = None;
                cx.notify();
            }),
            cx.listener(|s, _, _, cx| {
                let Some(ModalState::Limits(l)) = &mut s.modal else {
                    return;
                };
                let values = l.fields.each_ref().map(|f| f.read(cx).value());
                if let Some(next) = parse(values, l.verify) {
                    if let Err(e) = s.bridge.manager.configure(next) {
                        l.error = Some(e.to_string());
                    } else {
                        let data = (
                            next.concurrency,
                            next.upload_bps,
                            next.download_bps,
                            next.verify,
                        );
                        let path = core_store::default_db_path().with_file_name("transfers.json");
                        match std::fs::write(path, serde_json::to_vec(&data).unwrap()) {
                            Ok(()) => s.modal = None,
                            Err(e) => l.error = Some(e.to_string()),
                        }
                    }
                } else {
                    l.error = Some(tf!(
                        "请检查并发数和限速值",
                        "Check concurrency and bandwidth values"
                    ));
                }
                cx.notify();
            }),
        )
    }
}

#[test]
fn validate_limits_and_units() {
    assert_eq!(parse(["4", "0", "32"], true).unwrap().download_bps, 32768);
    for bad in [
        ["0", "0", "1"],
        ["33", "1", "2"],
        ["2", "-1", "0"],
        ["2", "0", "18446744073709551615"],
    ] {
        assert!(parse(bad, false).is_none());
    }
}
