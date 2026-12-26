use super::*;
use crate::browser_state::pattern;

impl MySftpApp {
    pub(super) fn search_tree(&mut self, term: &str, cx: &mut Context<Self>) {
        if term.trim().is_empty() || self.has_overlay() || self.loading.is_some() || self.connecting
        {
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
        self.set_status("", false, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.search.as_ref().map(|h| h.id()) != Some(id) {
                    return;
                }
                s.search = None;
                if generation != s.navigation || s.browser.filter != term {
                    return;
                }
                match result {
                    Ok(Ok(entries)) => {
                        s.browser.set_search_results(entries);
                        s.context_menu = None;
                        s.file_scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                        s.set_status("", false, cx);
                    }
                    Ok(Err(e)) => s.set_status(e.to_string(), true, cx),
                    Err(e) => s.set_status(e.to_string(), true, cx),
                }
            });
        })
        .detach();
    }
}
