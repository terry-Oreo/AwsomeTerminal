use super::super::status::{self, Capacity, Item, Status, Style};
use super::*;

impl Workspace {
    fn update_status(&mut self, change: impl FnOnce(&mut Status), cx: &mut Context<Self>) {
        let previous = self.prefs.status.probe();
        change(&mut self.prefs.status);
        if previous != self.prefs.status.probe() {
            self.poll_machines(cx);
        }
        self.save(cx, None);
        cx.notify();
    }

    fn status_options<T: Copy + PartialEq + 'static>(
        &self,
        title: &'static str,
        current: T,
        choices: &[(T, &'static str)],
        change: fn(&mut Status, T),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut options = segmented(title);
        for &(value, label) in choices {
            options = options.child(segment(label, label, current == value).on_click(
                cx.listener(move |s, _, _, cx| s.update_status(|bar| change(bar, value), cx)),
            ));
        }
        row(title).child(options)
    }

    fn status_items(
        &self,
        title: &'static str,
        items: &[(Item, &'static str)],
        columns: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut group = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(caption(title).font_weight(gpui::FontWeight::SEMIBOLD));
        for line in items.chunks(columns) {
            let mut options = div().flex().gap(px(6.));
            for &(item, label) in line {
                let active = self.prefs.status.shows(item);
                let check = div()
                    .size(px(15.))
                    .flex_none()
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(theme::border_strong())
                    .when(active, |d| {
                        d.bg(theme::accent_cyan())
                            .border_color(theme::accent_cyan())
                            .child(Icon::Check.view(13.).text_color(theme::on_accent()))
                    });
                options = options.child(
                    self.setting_target(
                        match item {
                            Item::Host => "host",
                            Item::Path => "path",
                            Item::Command => "command",
                            Item::Font => "encoding",
                            Item::Cpu => "cpu",
                            Item::Memory => "memory",
                            Item::Disk => "disk",
                            Item::Swap => "swap",
                            Item::Download => "download",
                            Item::Upload => "upload",
                        },
                        button_base(div().id(("status-item", item as usize)), tr(label)),
                    )
                    .role(gpui::Role::CheckBox)
                    .aria_toggled(active.into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(4.))
                    .h(px(28.))
                    .rounded(px(5.))
                    .hover(|d| d.bg(theme::bg_hover()))
                    .child(check)
                    .child(if item == Item::Font {
                        tf!("字号与编码", "Font & encoding")
                    } else {
                        tr(label).to_owned()
                    })
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.update_status(|bar| bar.toggle(item), cx)),
                    ),
                );
            }
            group = group.child(options);
        }
        group
    }

    fn status_style(&self, cx: &mut Context<Self>) -> gpui::Div {
        let style = self.prefs.status.style;
        let accent = theme::accent_cyan();
        let sample = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(12.))
            .text_color(theme::text_secondary())
            .child(div().text_color(accent).child("CPU"))
            .child("42%")
            .when(style == Style::Trend, |d| {
                d.child(crate::sparkline::metric_sparkline(
                    vec![13., 24., 18., 72., 33., 53., 42.],
                    accent,
                    theme::tint(accent, 0.35),
                    theme::tint(accent, 0.),
                    100.,
                    px(42.),
                    px(18.),
                ))
            })
            .when(style == Style::Meter, |d| {
                d.child(status::meter(42., accent))
            });
        self.status_options(
            tr("资源样式"),
            style,
            &[
                (Style::Trend, tr("趋势图")),
                (Style::Meter, tr("用量条")),
                (Style::Plain, tr("纯数值")),
            ],
            |bar, style| bar.style = style,
            cx,
        )
        .child(div().w(px(110.)).child(sample))
    }

    pub(super) fn status_panel(&self, cx: &mut Context<Self>) -> gpui::Div {
        let bar = &self.prefs.status;
        let label = tf!("在状态栏展开资源读数", "Show metrics in status bar");
        let explanation = tf!(
            "关闭时，可点按资源详情按钮查看已选读数。",
            "When off, select Resource Details to see the metrics you chose."
        );
        let toggle = self
            .setting_target(
                "status-expanded",
                switch_control("status-expanded", label.clone(), bar.expanded),
            )
            .aria_description(explanation.clone())
            .tooltip(crate::terminal::hint(explanation))
            .on_click(
                cx.listener(|s, _, _, cx| s.update_status(|bar| bar.expanded = !bar.expanded, cx)),
            );
        let height = self.status_options(
            tr("状态栏高度"),
            bar.compact,
            &[(false, tr("标准")), (true, tr("紧凑"))],
            |bar, compact| bar.compact = compact,
            cx,
        );
        let layout = section().child(row(label).child(toggle)).child(height);
        let session = self.status_items(
            tr("会话信息"),
            &[
                (Item::Host, "主机"),
                (Item::Path, "工作目录"),
                (Item::Command, "命令状态"),
                (Item::Font, "字号与编码"),
            ],
            4,
            cx,
        );
        let resources = self.status_items(
            tr("系统资源"),
            &[
                (Item::Cpu, "CPU"),
                (Item::Memory, "内存"),
                (Item::Disk, "系统盘"),
                (Item::Swap, "交换空间"),
                (Item::Download, "网络接收"),
                (Item::Upload, "网络发送"),
            ],
            3,
            cx,
        );
        let items = section().child(session).child(rule()).child(resources);
        let show_disk = bar.shows(Item::Disk);
        let styles = section()
            .when(bar.expanded && bar.probe().is_some(), |d| {
                d.child(self.status_style(cx))
            })
            .when(show_disk, |d| {
                d.child(self.status_options(
                    tr("系统盘显示"),
                    bar.disk,
                    &[
                        (Capacity::Percent, tr("占用百分比")),
                        (Capacity::Free, tr("可用容量")),
                        (Capacity::Both, tr("已用 / 可用")),
                    ],
                    |bar, disk| bar.disk = disk,
                    cx,
                ))
            });
        let restore = button_base(div().id("status-reset"), tr("恢复默认"))
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(28.))
            .px(px(8.))
            .rounded(px(6.))
            .text_color(theme::text_secondary())
            .hover(|d| d.bg(theme::bg_hover()))
            .child(Icon::Undo.view(15.))
            .child(tr("恢复默认"))
            .on_click(
                cx.listener(|s, _, _, cx| s.update_status(|bar| *bar = Status::default(), cx)),
            );
        sections()
            .child(layout)
            .child(items)
            .when(show_disk || (bar.expanded && bar.probe().is_some()), |d| {
                d.child(styles)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(bar.probe().is_none(), |d| {
                        d.child(
                            caption(tf!(
                                "选择一项系统资源即可查看读数。",
                                "Select a system resource to see its metrics."
                            ))
                            .flex_1(),
                        )
                    })
                    .child(restore),
            )
    }
}
