use super::{Workspace, session::Listener};
use alacritty_terminal::{Term, grid::Dimensions, vte::ansi::CursorShape};
use gpui::{Context, Task, Window};
use std::time::Duration;

// Dropping the task cancels the pending tick. A fresh cycle always starts
// visible, including after a keypress near the end of a previous cycle.
#[derive(Default)]
pub(super) struct Blink {
    running: Option<(usize, Task<()>)>,
    pub(super) off: bool,
}

fn blinkable(term: &Term<Listener>) -> bool {
    let screen = term.renderable_content();
    let row = screen.cursor.point.line.0 + screen.display_offset as i32;
    term.cursor_style().blinking
        && screen.cursor.shape != CursorShape::Hidden
        && (0..term.screen_lines() as i32).contains(&row)
}

impl Workspace {
    pub(super) fn reset_blink(&mut self, cx: &mut Context<Self>) {
        self.blink = Blink::default();
        cx.notify();
    }

    pub(super) fn terminal_focused(&self, w: &Window, cx: &Context<Self>) -> bool {
        w.is_window_active()
            && w.is_visible()
            && self.focus.is_focused(w)
            && !self.show_files
            && self.tool.is_none()
            && self.rename.is_none()
            && self.tab_menu.is_none()
            && self.search.is_none()
            && !self.debug_search_focused(w, cx)
    }

    fn blinking_pane(&self, w: &Window, cx: &Context<Self>) -> Option<usize> {
        if !self.prefs.blink || !self.marked.is_empty() || !self.terminal_focused(w, cx) {
            return None;
        }
        let pane = self.current()?;
        (!pane.exited && blinkable(&pane.session.term.lock())).then_some(pane.id)
    }

    pub(super) fn sync_blink(&mut self, w: &Window, cx: &mut Context<Self>) {
        let target = self.blinking_pane(w, cx);
        if self.blink.running.as_ref().map(|(id, _)| *id) == target {
            return;
        }
        self.blink = Blink::default();
        let Some(id) = target else { return };
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(550))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        s.blink.off = !s.blink.off;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.blink.running = Some((id, task));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::session::Session;
    use alacritty_terminal::{grid::Scroll, vte::ansi::Processor};
    use std::{io::Write, os::unix::net::UnixStream};

    #[test]
    fn parser_controls_blinking_visibility_and_shape() {
        let (client, mut peer) = UnixStream::pair().unwrap();
        peer.write_all(&0u32.to_be_bytes()).unwrap();
        let (session, mut events) =
            Session::connect(uuid::Uuid::new_v4(), client, false, 1000).unwrap();
        events.blocking_recv().unwrap();
        session.set_scrollback(2000);
        let mut parser: Processor = Processor::new();
        let mut term = session.term.lock();
        assert!(blinkable(&term));
        for (seq, shape, blink) in [
            ("\x1b[2 q", CursorShape::Block, false),
            ("\x1b[1 q", CursorShape::Block, true),
            ("\x1b[4 q", CursorShape::Underline, false),
            ("\x1b[3 q", CursorShape::Underline, true),
            ("\x1b[6 q", CursorShape::Beam, false),
            ("\x1b[5 q", CursorShape::Beam, true),
            ("\x1b[?25l", CursorShape::Hidden, false),
            ("\x1b[?25h", CursorShape::Beam, true),
            ("\x1b[?12l", CursorShape::Beam, false),
            ("\x1b[?12h", CursorShape::Beam, true),
            ("\x1b[0 q", CursorShape::Block, true),
        ] {
            parser.advance(&mut *term, seq.as_bytes());
            assert_eq!(term.renderable_content().cursor.shape, shape);
            assert_eq!(blinkable(&term), blink, "{seq:?}");
        }
        parser.advance(&mut *term, &[b'\n'; 80]);
        term.scroll_display(Scroll::Top);
        assert!(!blinkable(&term));
        term.scroll_display(Scroll::Bottom);
        assert!(blinkable(&term));
    }
}
