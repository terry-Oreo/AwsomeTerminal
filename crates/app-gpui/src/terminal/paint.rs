use super::{Look, Pane};
use alacritty_terminal::{
    event::WindowSize,
    index::Point as TermPoint,
    term::{TermMode, cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use gpui::{
    App, Bounds, FontFallbacks, FontStyle, FontWeight, Pixels, Point, TextAlign, TextRun, Window,
    fill, font, point, px, rgb, size,
};

pub const BASE: u32 = 0x0b0f17;
pub const MINT: u32 = 0x22d3ee;
const ANSI: [u32; 16] = [
    0x232938, 0xff768b, 0x87dc9c, 0xfacb83, 0x80b5ff, 0xc49aff, 0x67dada, 0xd8dee9, 0x737d94,
    0xff9aa7, 0xa4efad, 0xffde99, 0x9ecaff, 0xd7b6ff, 0x92e9e7, 0xffffff,
];

pub fn palette(i: usize) -> u32 {
    match i {
        0..=15 => ANSI[i],
        16..=231 => {
            let level = |k: usize| [0u32, 95, 135, 175, 215, 255][k % 6];
            let n = i - 16;
            level(n / 36) << 16 | level(n / 6) << 8 | level(n)
        }
        232..=255 => (8 + 10 * (i as u32 - 232)) * 0x010101,
        257 => BASE,
        258 => MINT,
        259..=266 => (ANSI[i - 259] & 0xfefefe) >> 1,
        _ => 0xe7ecf5,
    }
}

pub fn palette_for(i: usize, look: &Look) -> u32 {
    match i {
        256 => look.foreground(),
        257 => look.base(),
        258 => look.accent(),
        0..=15 if look.scheme == 3 => [
            0x202124, 0xb91c1c, 0x047857, 0x914b12, 0x185bc4, 0x782faf, 0x007483, 0x606770,
            0x505866, 0xda3838, 0x078a58, 0x9c6600, 0x265eff, 0x9327cc, 0x008798, 0x454759,
        ][i],
        0..=15 if look.scheme == 2 => [
            0x19141a, 0xff776d, 0xb8cf76, 0xffc675, 0x84b6d8, 0xe0a0cf, 0x71d4c0, 0xeadbc2,
            0xa28878, 0xff9c95, 0xd5e88a, 0xffd997, 0x9fcbe7, 0xf2b2e0, 0x8aedda, 0xfff2db,
        ][i],
        _ => palette(i),
    }
}

fn resolve(color: Color, colors: &Colors, look: &Look) -> u32 {
    let index = match color {
        Color::Spec(c) => return packed(c),
        Color::Named(n) => n as usize,
        Color::Indexed(n) => n as usize,
    };
    colors[index].map(packed).unwrap_or_else(|| palette_for(index, look))
}

fn packed(c: Rgb) -> u32 {
    u32::from_be_bytes([0, c.r, c.g, c.b])
}

struct Run {
    origin: Point<Pixels>,
    text: String,
    color: u32,
    flags: Flags,
}

impl Run {
    fn paint(
        self,
        look: &Look,
        font_size: Pixels,
        cell: gpui::Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut face = font(if self.text.is_ascii() {
            look.font.clone()
        } else {
            look.alternate.clone()
        });
        face.fallbacks = Some(FontFallbacks::from_fonts(vec![
            look.alternate.clone(),
            "MesloLGS NF".into(),
            "MesloLGS Nerd Font".into(),
            "JetBrains Mono".into(),
            "SF Mono".into(),
            "Menlo".into(),
            "PingFang SC".into(),
        ]));
        if self.flags.contains(Flags::BOLD) {
            face.weight = FontWeight::BOLD;
        }
        if self.flags.contains(Flags::ITALIC) {
            face.style = FontStyle::Italic;
        }
        let style = TextRun {
            len: self.text.len(),
            font: face,
            color: rgb(self.color).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            self.text.into(),
            font_size,
            &[style],
            Some(cell.width),
        );
        let _ = line.paint(self.origin, cell.height, TextAlign::Left, None, window, cx);
    }
}

impl Pane {
    pub fn draw(
        &mut self,
        bounds: Bounds<Pixels>,
        look: &Look,
        blink_on: bool,
        focused: bool,
        marked: &str,
        hover_link: Option<(TermPoint, TermPoint)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let font_size = look.font_size as f32;
        let fonts = window.text_system();
        let face = fonts.resolve_font(&font(look.font.clone()));
        let width = fonts
            .advance(face, px(font_size), 'M')
            .map(|s| s.width)
            .unwrap_or(px(font_size * 0.603))
            .round()
            .max(px(4.));
        let cell = size(width, px((font_size * 1.45).ceil()));
        self.bounds = bounds;
        self.session.resize(WindowSize {
            num_lines: ((bounds.size.height / cell.height) as u16).max(1),
            num_cols: ((bounds.size.width / cell.width) as u16).max(2),
            cell_width: f32::from(cell.width) as u16,
            cell_height: f32::from(cell.height) as u16,
        });
        let term = self.session.term.lock();
        let screen = term.renderable_content();
        let vi_mode = screen.mode.contains(TermMode::VI);
        let cursor_accent = if vi_mode { 0xf59e0b } else { look.accent() };
        let mut runs: Vec<Run> = Vec::new();
        let mut backgrounds = Vec::new();
        let mut cursor = None;
        let mut hollow = None;
        let mut next = None;
        for item in screen.display_iter {
            let flags = item.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let col = item.point.column.0;
            let row = item.point.line.0 + screen.display_offset as i32;
            let origin = bounds.origin + point(cell.width * col as f32, cell.height * row as f32);
            let width = if flags.contains(Flags::WIDE_CHAR) {
                cell.width * 2.
            } else {
                cell.width
            };
            let rect = Bounds::new(origin, size(width, cell.height));
            let mut fg = resolve(item.fg, screen.colors, look);
            let mut bg = resolve(item.bg, screen.colors, look);
            let mut draw_bg = item.bg != Color::Named(NamedColor::Background);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
                draw_bg = true;
            }
            if flags.contains(Flags::DIM) {
                fg = ((fg & 0xfefefe) >> 1) + 0x222222;
            }
            if screen.selection.is_some_and(|s| s.contains(item.point)) {
                bg = 0x355580;
                draw_bg = true;
            }
            if item.point == screen.cursor.point {
                self.cursor = rect;
                if screen.cursor.shape != CursorShape::Hidden && !focused {
                    hollow = Some(rect)
                }
                if screen.cursor.shape != CursorShape::Hidden
                    && focused
                    && (!look.blink || blink_on)
                {
                    let shape = match look.cursor {
                        1 => CursorShape::Block,
                        2 => CursorShape::Beam,
                        3 => CursorShape::Underline,
                        _ => screen.cursor.shape,
                    };
                    match shape {
                        CursorShape::Beam => {
                            cursor = Some(Bounds::new(origin, size(px(2.), cell.height)))
                        }
                        CursorShape::Underline => {
                            cursor = Some(Bounds::new(
                                point(origin.x, rect.bottom() - px(2.)),
                                size(width, px(2.)),
                            ))
                        }
                        _ => {
                            bg = cursor_accent;
                            fg = look.base();
                            draw_bg = true;
                        }
                    }
                }
            }
            if draw_bg {
                let mut color = rgb(bg);
                if !look.solid_ansi
                    && item.point != screen.cursor.point
                    && !screen.selection.is_some_and(|s| s.contains(item.point))
                {
                    color.a = look.background().a;
                }
                backgrounds.push((rect, color));
            }
            if flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                let y = if flags.contains(Flags::STRIKEOUT) {
                    origin.y + cell.height * 0.55
                } else {
                    rect.bottom() - px(2.)
                };
                backgrounds.push((
                    Bounds::new(point(origin.x, y), size(width, px(1.))),
                    rgb(fg),
                ));
            }
            if let Some((ls, le)) = hover_link
                && item.point >= ls
                && item.point <= le
            {
                backgrounds.push((
                    Bounds::new(point(origin.x, rect.bottom() - px(2.)), size(width, px(1.5))),
                    rgb(look.accent()),
                ));
            }
            if flags.contains(Flags::HIDDEN) || item.c.is_control() || item.c == ' ' {
                continue;
            }
            let style = flags & (Flags::ITALIC | Flags::BOLD);
            if next != Some((row, col, fg, style)) || !item.c.is_ascii() {
                runs.push(Run {
                    origin,
                    text: String::new(),
                    color: fg,
                    flags: style,
                });
            }
            let run = runs.last_mut().unwrap();
            run.text.push(item.c);
            if let Some(extra) = item.zerowidth() {
                run.text.extend(extra);
            }
            next = (item.c.is_ascii() && item.zerowidth().is_none()).then_some((
                row,
                col + 1,
                fg,
                style,
            ));
        }
        drop(term);
        for (bounds, color) in backgrounds {
            window.paint_quad(fill(bounds, color));
        }
        for run in runs {
            run.paint(look, px(font_size), cell, window, cx);
        }
        if let Some(r) = hollow {
            window.paint_quad(gpui::outline(
                r,
                rgb(cursor_accent),
                gpui::BorderStyle::Solid,
            ));
        }
        if let Some(rect) = cursor {
            window.paint_quad(fill(rect, rgb(cursor_accent)));
        }
        if focused && !marked.is_empty() {
            window.paint_quad(fill(
                Bounds::new(
                    self.cursor.origin,
                    size(cell.width * marked.len() as f32, cell.height),
                ),
                rgb(BASE),
            ));
            Run {
                origin: self.cursor.origin,
                text: marked.to_string(),
                color: MINT,
                flags: Flags::empty(),
            }
            .paint(look, px(font_size), cell, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_for_reflects_active_color_scheme() {
        let light = Look {
            scheme: 3,
            ..Default::default()
        };
        assert_eq!(palette_for(257, &light), 0xf1f4fa);
        assert_eq!(palette_for(256, &light), 0x182339);
        assert_eq!(palette_for(258, &light), 0x1565cb);

        let dark = Look {
            scheme: 0,
            ..Default::default()
        };
        assert_eq!(palette_for(257, &dark), 0x0b0f17);
        assert_eq!(palette_for(256, &dark), 0xe6f1ff);
    }
}
