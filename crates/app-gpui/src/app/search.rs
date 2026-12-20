use super::*;
use crate::browser_state::pattern;

impl MySftpApp {
    pub(super) fn search_tree(&mut self, term: &str, cx: &mut Context<Self>) {
        if term.trim().is_empty() {
            return;
        }
        let Some(session) = self.bridge.current_session() else {
            return;
        };
        let regex = match pattern(term) {
            Ok(r) => r,
            Err(e) => {
                self.set_status(e.to_string(), true, cx);
                return;
            }
        };
        let root = self.browser.current_dir.clone();
        let generation = self.navigation;
        let term = term.to_owned();
        let rt = self.bridge.rt.clone();
        if let Some(old) = self.search.take() {
            old.abort();
        }
        let task = rt.spawn(async move {
            let mut results = Vec::new();
            let mut stack = vec![root];
            while let Some(dir) = stack.pop() {
                let mut rx = session.list_stream(&dir, 256).await?;
                while let Some(batch) = rx.recv().await {
                    for entry in batch? {
                        if entry.kind == FileKind::Directory
                            && entry.path == dir.join(&entry.name)
                            && entry.path != dir
                            && entry.path.parent().as_ref() == Some(&dir)
                        {
                            stack.push(entry.path.clone());
                        }
                        if regex.is_match(&entry.name) {
                            results.push(entry);
                        }
                    }
                }
            }
            Ok::<_, core_model::CoreError>(results)
        });
        self.search = Some(task.abort_handle());
        let id = task.id();
        self.set_status(
            tf!(
                "正在递归搜索，按 Esc 停止",
                "Searching subfolders. Esc to stop."
            ),
            false,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.search.as_ref().map(|h| h.id()) != Some(id) {
                    return;
                }
                s.search = None;
                if generation != s.navigation || s.browser.filter != term || s.modal.is_some() {
                    return;
                }
                match result {
                    Ok(Ok(entries)) => {
                        s.set_status(tf!("找到 {} 项", "{} results", entries.len()), false, cx);
                        if !entries.is_empty() {
                            s.modal = Some(ModalState::Search(entries));
                        }
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn search_results(count: usize, cx: &mut Context<Self>) -> gpui::Div {
        let rows = uniform_list(
            "search-rows",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(ModalState::Search(entries)) = &s.modal else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| {
                        let entry = entries.get(i)?;
                        let dest = if entry.kind == FileKind::Directory {
                            entry.path.clone()
                        } else {
                            entry.path.parent()?
                        };
                        Some(
                            div()
                                .id(("search-row", i))
                                .h(px(27.))
                                .text_size(px(12.))
                                .cursor_pointer()
                                .hover(|d| d.bg(theme::bg_hover()))
                                .truncate()
                                .child(entry.path.to_string())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, _, cx| {
                                        s.modal = None;
                                        s.filter_input.update(cx, |f, cx| f.clear(cx));
                                        s.browser.set_filter(String::new());
                                        s.navigate_to(dest.clone(), cx);
                                    }),
                                ),
                        )
                    })
                    .collect()
            }),
        );
        div()
            .flex()
            .flex_col()
            .w(px(620.))
            .p(px(16.))
            .gap(px(10.))
            .rounded(px(8.))
            .bg(theme::bg_elevated())
            .child(tf!(
                "找到 {count} 项 · 点击打开所在目录",
                "{count} results · Click to open folder"
            ))
            .child(rows.h(px(320.)).w_full())
            .child(small_btn(
                "search-close",
                tr("关闭"),
                cx.listener(|s, _, _, cx| {
                    s.modal = None;
                    cx.notify();
                }),
            ))
    }
}
