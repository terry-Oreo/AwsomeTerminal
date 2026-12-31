use gpui::{Font, FontRun, RenderGlyphParams, px};

fn main() {
    // Windows uses NoopTextSystem in headless mode. Initialize DirectWrite
    // without opening an application window.
    let platform = gpui_platform::current_platform(!cfg!(windows));
    let ts = platform.text_system();

    let font_names = ts.all_font_names();
    assert!(
        !font_names.is_empty(),
        "expected the native text system to enumerate fonts"
    );

    let font_id = ts.font_id(&Font::default()).expect("resolve .SystemUIFont");

    let text = "连接 OreoTerm";
    let layout = ts.layout_line(
        text,
        px(14.0),
        &[FontRun {
            font_id,
            len: text.len(),
        }],
    );

    assert!(!layout.runs.is_empty(), "expected shaped runs for '{text}'");
    assert!(
        f32::from(layout.width) > 0.0,
        "expected non-zero layout width, got {:?}",
        layout.width
    );

    let cjk_boundary = "连接".len();
    let ascii_start = "连接 ".len();

    let mut cjk_glyph = None;
    let mut ascii_glyph = None;

    for run in &layout.runs {
        for g in &run.glyphs {
            if cjk_glyph.is_none() && g.index < cjk_boundary {
                cjk_glyph = Some((run.font_id, g.id));
            }
            if ascii_glyph.is_none() && g.index >= ascii_start {
                ascii_glyph = Some((run.font_id, g.id));
            }
        }
    }

    let (cjk_font_id, cjk_glyph_id) =
        cjk_glyph.expect("expected at least one CJK glyph for '连接'");
    let (ascii_font_id, ascii_glyph_id) =
        ascii_glyph.expect("expected at least one ASCII glyph for 'OreoTerm'");

    for (label, gid_font, gid) in [
        ("CJK", cjk_font_id, cjk_glyph_id),
        ("ASCII", ascii_font_id, ascii_glyph_id),
    ] {
        let params = RenderGlyphParams {
            font_id: gid_font,
            glyph_id: gid,
            font_size: px(14.0),
            subpixel_variant: gpui::point(0, 0),
            scale_factor: 2.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 1,
        };
        let bounds = ts
            .glyph_raster_bounds(&params)
            .unwrap_or_else(|e| panic!("{label} glyph_raster_bounds failed: {e}"));
        assert!(
            bounds.size.width.0 > 0 && bounds.size.height.0 > 0,
            "{label} glyph raster bounds empty: {:?}",
            bounds
        );

        let (bitmap_size, bytes) = ts
            .rasterize_glyph(&params, bounds)
            .unwrap_or_else(|e| panic!("{label} rasterize_glyph failed: {e}"));
        assert!(
            bitmap_size.width.0 > 0 && bitmap_size.height.0 > 0,
            "{label} bitmap size empty: {:?}",
            bitmap_size
        );
        assert!(
            bytes.iter().any(|&b| b > 0),
            "{label} rasterized glyph bitmap is all zeros"
        );
    }

    println!(
        "font_render_smoke OK: {} system fonts, width={:?}, CJK+ASCII glyphs rasterized",
        font_names.len(),
        layout.width
    );
}
