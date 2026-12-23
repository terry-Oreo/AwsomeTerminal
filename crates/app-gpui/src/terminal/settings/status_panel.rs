use super::super::status::{self, Capacity, Item, Status, Style};
use super::*;

fn choice(
    label: &'static str,
    active: bool,
    change: impl Fn(&mut Status) + 'static,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(label)
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(13.))
        .h(px(32.))
        .cursor_pointer()
        .rounded(px(7.))
        .bg(theme::bg_base())
        .text_color(theme::text_secondary())
        .when(active, |d| {
            d.bg(theme::bg_selected()).text_color(theme::accent_cyan())
        })
        .hover(|d| d.bg(theme::bg_hover()).text_color(theme::text_primary()))
        .active(|d| d.opacity(0.8))
        .child(label)
        .on_click(cx.listener(move |s, _, _, cx| {
            let previous = s.prefs.status.probe();
            change(&mut s.prefs.status);
            if previous != s.prefs.status.probe() {
                s.poll_machines(cx);
            }
            s.save(cx, None);
            cx.notify();
        }))
}

fn group(title: &'static str) -> gpui::Div {
    div().flex().flex_col().gap(px(8.)).flex_none().child(
        div()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(title),
    )
}

impl Workspace {
    pub(super) fn status_panel(&self, cx: &mut Context<Self>) -> gpui::Div {
        let bar = &self.prefs.status;
        let mut styles = div().flex().gap(px(10.));
        for (style, label) in [
            (Style::Trend, tr("趋势图")),
            (Style::Meter, tr("用量条")),
            (Style::Plain, tr("纯数值")),
        ] {
            let accent = theme::accent_cyan();
            let sample = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(theme::text_primary())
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
            styles = styles.child(
                choice(label, bar.style == style, move |b| b.style = style, cx)
                    .h(px(68.))
                    .flex_col_reverse()
                    .child(sample),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .py(px(4.))
            .child(group(tr("资源样式")).child(styles))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .child(div().w(px(106.)).child(tr("状态栏高度")))
                    .child(choice(tr("标准"), !bar.compact, |b| b.compact = false, cx))
                    .child(choice(tr("紧凑"), bar.compact, |b| b.compact = true, cx)),
            );
        for (title, items, cols) in [
            (
                tr("会话信息"),
                &[
                    (Item::Host, "主机"),
                    (Item::Path, "工作目录"),
                    (Item::Command, "命令状态"),
                    (Item::Font, "字号与编码"),
                ][..],
                4,
            ),
            (
                tr("系统资源"),
                &[
                    (Item::Cpu, "CPU"),
                    (Item::Memory, "内存"),
                    (Item::Disk, "系统盘"),
                    (Item::Swap, "交换空间"),
                    (Item::Download, "网络接收"),
                    (Item::Upload, "网络发送"),
                ][..],
                3,
            ),
        ] {
            let mut section = group(title);
            for line in items.chunks(cols) {
                let mut row = div().flex().gap(px(8.));
                for &(item, label) in line {
                    let active = bar.shows(item);
                    row = row.child(
                        choice(tr(label), false, move |b| b.toggle(item), cx)
                            .bg(theme::bg_surface())
                            .when(active, |d| d.text_color(theme::text_primary()))
                            .h(px(36.))
                            .justify_between()
                            .px(px(12.))
                            .child(
                                div()
                                    .size(px(15.))
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .when(active, |d| {
                                        d.bg(theme::accent_cyan())
                                            .border_color(theme::accent_cyan())
                                            .child(
                                                Icon::Check
                                                    .view(13.)
                                                    .text_color(theme::on_accent()),
                                            )
                                    }),
                            ),
                    );
                }
                section = section.child(row);
            }
            panel = panel.child(section);
        }
        panel
            .when(bar.shows(Item::Disk), |d| {
                d.child(
                    group(tr("系统盘显示")).child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(choice(
                                tr("占用百分比"),
                                bar.disk == Capacity::Percent,
                                |b| b.disk = Capacity::Percent,
                                cx,
                            ))
                            .child(choice(
                                tr("可用容量"),
                                bar.disk == Capacity::Free,
                                |b| b.disk = Capacity::Free,
                                cx,
                            ))
                            .child(choice(
                                tr("已用 / 可用"),
                                bar.disk == Capacity::Both,
                                |b| b.disk = Capacity::Both,
                                cx,
                            )),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(theme::text_secondary())
                            .child(tr("资源跟随当前主机。将鼠标悬停在数值或 +N 上可查看详情。")),
                    )
                    .child(div().w(px(140.)).flex().child(choice(
                        tr("恢复默认"),
                        false,
                        |b| *b = Status::default(),
                        cx,
                    ))),
            )
    }
}
