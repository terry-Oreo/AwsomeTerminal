//! Give assistive technology a read-only snapshot of the visible rows.
//! No live announcements, scrollback, IME buffer or concealed terminal cells.
use accesskit::{Node, Rect, Role};
use alacritty_terminal::{Term, event::EventListener, grid::Dimensions, term::cell::Flags};

pub(super) fn visible_rows<T: EventListener>(term: &Term<T>) -> Vec<String> {
    let mut rows = vec![String::new(); term.screen_lines()];
    let screen = term.renderable_content();
    for cell in screen.display_iter {
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let row = &mut rows[(cell.point.line.0 + screen.display_offset as i32) as usize];
        if cell.flags.contains(Flags::HIDDEN) || cell.c.is_control() {
            row.push(' ');
        } else {
            row.push(cell.c);
            if let Some(marks) = cell.zerowidth() {
                row.extend(marks.iter().filter(|c| !c.is_control()));
            }
        }
    }
    rows
}

pub(super) fn add_rows(
    builder: &mut gpui::A11ySubtreeBuilder,
    rows: Vec<String>,
    line_height: f32,
) {
    let bounds = builder.parent_node().bounds();
    for (index, row) in rows.into_iter().enumerate() {
        let text = row.trim_end();
        if text.is_empty() {
            continue;
        }
        let mut node = Node::new(Role::Label);
        node.set_value(text);
        if let Some(rect) = bounds {
            let y0 = rect.y0 + 10. + (index as f64 * f64::from(line_height));
            if y0 >= rect.y1 {
                break;
            }
            node.set_bounds(Rect {
                y0,
                y1: (y0 + f64::from(line_height)).min(rect.y1),
                ..rect
            });
        }
        let id = builder.synthetic_node_id(index);
        builder.push_child(id, node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{event::VoidListener, term::Config, vte::ansi::Processor};
    struct Size;
    impl Dimensions for Size {
        fn columns(&self) -> usize {
            40
        }
        fn screen_lines(&self) -> usize {
            2
        }
        fn total_lines(&self) -> usize {
            2
        }
    }

    #[test]
    fn accessible_rows_exclude_concealed_text_and_scrollback() {
        let mut term = Term::new(Config::default(), &Size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(
            &mut term,
            "old\r\n中文 e\u{301}\r\nresult \x1b[8mconcealed\x1b[0m".as_bytes(),
        );
        let rows = visible_rows(&term);
        assert_eq!(rows[0].trim_end(), "中文 e\u{301}");
        assert_eq!(rows[1].trim_end(), "result");
    }
}
