//! The grid owns the history. The rail only remembers a pointer gesture, never
//! a copy of the output or a second scroll position.
use super::*;
use alacritty_terminal::{
    Term, event::EventListener, grid::Scroll, index::Line, term::cell::Flags,
};
use gpui::{MouseMoveEvent, fill, point, rgb, size};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Navigation {
    hover: Option<Uuid>,
    drag: Option<(Uuid, f32)>,
}

const TOP: f32 = 6.;
const FOOT: f32 = 36.;
const MAX_ROWS: usize = 240;

#[derive(Clone, Copy)]
struct Rail {
    history: usize,
    offset: usize,
    length: f32,
    thumb: f32,
}

impl Rail {
    fn new<T: EventListener>(term: &Term<T>, height: f32) -> Option<Self> {
        let grid = term.grid();
        let history = grid.history_size();
        let length = height - TOP - FOOT;
        if history == 0 || term.mode().contains(TermMode::ALT_SCREEN) || length < 18. {
            return None;
        }
        // A single line of history must still leave room to move the thumb.
        let thumb = (length * grid.screen_lines() as f32 / grid.total_lines() as f32)
            .clamp(14_f32.min(length * 0.5), length - 8.);
        Some(Self {
            history,
            offset: grid.display_offset(),
            length,
            thumb,
        })
    }

    fn start(self) -> f32 {
        (self.length - self.thumb) * (1. - self.offset as f32 / self.history as f32)
    }

    fn grip(self, y: f32) -> f32 {
        let grip = (y - self.start()) / self.thumb;
        if (0. ..=1.).contains(&grip) {
            grip
        } else {
            0.5
        }
    }

    fn target(self, y: f32, grip: f32) -> usize {
        let fraction = ((y - grip * self.thumb) / (self.length - self.thumb)).clamp(0., 1.);
        ((1. - fraction) * self.history as f32).round() as usize
    }

    fn seek<T: EventListener>(self, term: &mut Term<T>, y: f32, grip: f32) {
        let delta = self.target(y, grip) as i32 - self.offset as i32;
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
        }
    }

    // Sample at most 64 cells in each of 240 evenly spaced rows. Quantize the
    // number of visible marks, discarding the characters and their positions.
    fn density<T: EventListener>(self, term: &Term<T>) -> Vec<u8> {
        let grid = term.grid();
        let count = grid
            .total_lines()
            .min(MAX_ROWS)
            .min((self.length / 2.) as usize);
        let cols = grid.columns().min(64);
        (0..count)
            .map(|i| {
                let row = i * (grid.total_lines() - 1) / (count - 1);
                let line = Line(row as i32 - self.history as i32);
                let marks = (0..cols)
                    .filter(|&col| {
                        let cell = &grid[line][Column(col * grid.columns() / cols)];
                        !cell.flags.contains(Flags::HIDDEN)
                            && !cell.c.is_whitespace()
                            && !cell.c.is_control()
                    })
                    .count();
                (marks * 12).div_ceil(cols) as u8
            })
            .collect()
    }
}

impl Workspace {
    pub(super) fn navigating(&self) -> bool {
        self.navigation.drag.is_some()
    }

    pub(super) fn end_navigation(&mut self, cx: &mut Context<Self>) {
        if self.navigation.drag.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn move_navigation(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((id, grip)) = self.navigation.drag else {
            return;
        };
        if event.pressed_button == Some(MouseButton::Left)
            && !self.show_files
            && let Some(pane) = self
                .tabs
                .get(self.active)
                .and_then(|tab| tab.panes.iter().find(|pane| pane.session.id == id))
        {
            let mut term = pane.session.term.lock();
            if let Some(rail) = Rail::new(
                &term,
                f32::from(pane.bounds.size.height) + 2. * PANE_INSET_Y,
            ) {
                rail.seek(
                    &mut term,
                    f32::from(event.position.y - pane.bounds.top()) + PANE_INSET_Y - TOP,
                    grip,
                );
                cx.notify();
                return;
            }
        }
        self.end_navigation(cx);
    }

    pub(super) fn history_controls(
        &self,
        pane: &Pane,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let id = pane.session.id;
        let expanded = (self.navigation.hover == Some(id)
            || self.navigation.drag.is_some_and(|d| d.0 == id))
            && bounds.size.width >= px(200.)
            && bounds.size.height >= px(110.);
        let height = f32::from(bounds.size.height);
        let term = pane.session.term.lock();
        let rail = Rail::new(&term, height)?;
        let samples = expanded.then(|| rail.density(&term));
        drop(term);
        let colors = self.prefs.colors();
        let base = rgb(colors.base);
        let ink = rgb(theme::legible_foreground(colors.foreground, colors.base));
        let accent = rgb(theme::legible_foreground(colors.accent, colors.base));
        let width = if expanded {
            (f32::from(bounds.size.width) * 0.11).min(44.)
        } else {
            10.
        };
        let track = div()
            .id(("history-rail", pane.id))
            .role(gpui::Role::ScrollBar)
            .aria_label(tf!("滚动历史", "Scroll history"))
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(rail.history as f64)
            .aria_numeric_value((rail.history - rail.offset) as f64)
            .absolute()
            .right_0()
            .top(px(TOP))
            .h(px(rail.length))
            .w(px(width))
            .cursor_pointer()
            .rounded(px(5.))
            .on_hover(cx.listener(move |s, hovered: &bool, _, cx| {
                if *hovered {
                    s.navigation.hover = Some(id);
                } else if s.navigation.hover == Some(id) {
                    s.navigation.hover = None;
                }
                cx.notify();
            }))
            .on_any_mouse_down(cx.listener(move |s, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.button != MouseButton::Left || event.modifiers.modified() {
                    return;
                }
                let Some(pane) = s.tabs[s.active].panes.iter().find(|p| p.session.id == id) else {
                    return;
                };
                let mut term = pane.session.term.lock();
                if let Some(rail) = Rail::new(&term, height) {
                    let y = f32::from(event.position.y - bounds.top()) - TOP;
                    let grip = rail.grip(y);
                    rail.seek(&mut term, y, grip);
                    s.navigation.drag = Some((id, grip));
                    cx.notify();
                }
            }))
            .when_some(samples, |d, samples| {
                d.bg(theme::tint(base, 0.96))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, _| {
                                let pitch = rail.length / samples.len() as f32;
                                for (i, marks) in
                                    samples.iter().enumerate().filter(|(_, m)| **m > 0)
                                {
                                    let x = b.left() + px(3.);
                                    let y = b.top() + px(i as f32 * pitch);
                                    let bar =
                                        size(px((width - 11.) * *marks as f32 / 12.), px(1.5));
                                    w.paint_quad(fill(
                                        Bounds::new(point(x, y), bar),
                                        theme::tint(ink, 0.49),
                                    ));
                                }
                            },
                        )
                        .absolute()
                        .inset_0()
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(rail.start()))
                            .h(px(rail.thumb))
                            .w_full()
                            .rounded(px(3.))
                            .bg(theme::tint(accent, 0.24))
                            .border_1()
                            .border_color(theme::tint(accent, 0.62)),
                    )
            })
            .child(
                div()
                    .absolute()
                    .top(px(rail.start()))
                    .right(px(3.))
                    .h(px(rail.thumb))
                    .w(px(if expanded { 4. } else { 3. }))
                    .rounded(px(2.))
                    .bg(if expanded {
                        accent
                    } else {
                        theme::tint(
                            ink,
                            if theme::increase_contrast() {
                                0.7
                            } else {
                                0.36
                            },
                        )
                    }),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(track)
                .when(rail.offset > 0, |d| {
                    d.child(
                        div()
                            .id(("history-bottom", pane.id))
                            .role(gpui::Role::Button)
                            .aria_label(tf!("回到底部", "Scroll to bottom"))
                            .absolute()
                            .right(px(6.))
                            .bottom(px(6.))
                            .size(px(24.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(base)
                            .border_1()
                            .border_color(theme::tint(accent, 0.6))
                            .text_color(accent)
                            .hover(move |d| d.bg(accent).text_color(base))
                            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(pane) =
                                    s.tabs[s.active].panes.iter().find(|p| p.session.id == id)
                                {
                                    let mut term = pane.session.term.lock();
                                    if !term.mode().contains(TermMode::ALT_SCREEN) {
                                        term.scroll_display(Scroll::Bottom);
                                        cx.notify();
                                    }
                                }
                            }))
                            .child("↓"),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{
        event::{VoidListener, WindowSize},
        term::Config,
        vte::ansi::Processor,
    };
    use session::GridSize;

    fn dimensions(rows: u16) -> GridSize {
        GridSize(WindowSize {
            num_cols: 40,
            num_lines: rows,
            cell_width: 8,
            cell_height: 16,
        })
    }

    fn output(history: usize, n: usize) -> Term<VoidListener> {
        let mut term = Term::new(
            Config {
                scrolling_history: history,
                ..Config::default()
            },
            &dimensions(20),
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        for i in 0..n {
            parser.advance(&mut term, format!("row-{i:04}\r\n").as_bytes());
        }
        term
    }

    #[test]
    fn seek_retained_history_preserves_selection_and_live_follow() {
        let mut a = output(1000, 1320);
        let b = output(2000, 1320);
        let rail = Rail::new(&a, 500.).unwrap();
        assert_eq!(rail.history, 1000);
        rail.seek(&mut a, 0., 0.5);
        assert_eq!(a.grid().display_offset(), 1000);
        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(Line(-1000), Column(0)),
            Side::Left,
        );
        selection.update(Point::new(Line(-1000), Column(7)), Side::Right);
        a.selection = Some(selection);
        let rail = Rail::new(&a, 500.).unwrap();
        rail.seek(&mut a, rail.length * 0.5, 0.5);
        assert_eq!(a.grid().display_offset(), 500);
        assert_eq!(a.selection_to_string().as_deref(), Some("row-0301"));
        assert_eq!(b.grid().display_offset(), 0);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut a, b"appended\r\n");
        assert_eq!(a.grid().display_offset(), 501);
        let rail = Rail::new(&a, 500.).unwrap();
        rail.seek(&mut a, rail.length + 30., 0.5);
        parser.advance(&mut a, b"following\r\n");
        assert_eq!(a.grid().display_offset(), 0);
    }

    #[test]
    fn resizing_short_history_and_alternate_screen() {
        let mut a = output(4, 19);
        assert!(Rail::new(&a, 500.).is_none());
        let mut parser: Processor = Processor::new();
        parser.advance(&mut a, b"first\r\n");
        for height in [60., 110., 600.] {
            let rail = Rail::new(&a, height).unwrap();
            assert_eq!(rail.target(0., 0.5), 1);
            assert_eq!(rail.target(rail.length, 0.5), 0);
            assert!(rail.thumb < rail.length);
        }
        assert!(Rail::new(&a, 50.).is_none());
        a.resize(dimensions(10));
        let rail = Rail::new(&a, 220.).unwrap();
        assert_eq!(rail.history, 4);
        rail.seek(&mut a, 0., 0.);
        parser.advance(&mut a, b"\x1b[?1049h");
        assert!(Rail::new(&a, 500.).is_none());
        parser.advance(&mut a, b"\x1b[?1049l");
        assert_eq!(Rail::new(&a, 500.).unwrap().offset, 4);
    }

    #[test]
    fn density_has_fixed_budget_excludes_hidden_cells_and_covers_both_ends() {
        let mut a = output(2000, 1500);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut a, b"\x1b[8mhidden");
        let rail = Rail::new(&a, 900.).unwrap();
        let samples = rail.density(&a);
        assert_eq!(samples.len(), MAX_ROWS);
        assert!(samples[0] > 0);
        assert_eq!(samples[MAX_ROWS - 1], 0);
        parser.advance(&mut a, b"\x1b[0mvisible");
        assert!(rail.density(&a)[MAX_ROWS - 1] > 0);
        for y in [rail.start(), rail.start() + rail.thumb * 0.8] {
            assert_eq!(rail.target(y, rail.grip(y)), rail.offset);
        }
    }
}
