use crate::theme;
use gpui::{IntoElement, PathBuilder, Styled, canvas, point, px};

/// GPU-accelerated Metal sparkline rendering recent transfer throughput samples (bytes/sec).
pub fn speed_sparkline(samples: Vec<f64>) -> impl IntoElement {
    metric_sparkline(
        samples,
        theme::accent_cyan(),
        theme::tint(theme::accent_cyan(), 0.19),
        theme::tint(theme::accent_cyan(), 0.),
        1024.0,
        px(140.),
        px(20.),
    )
}

/// GPU-accelerated Metal sparkline for numeric telemetry series.
pub fn metric_sparkline(
    samples: Vec<f64>,
    stroke_color: gpui::Rgba,
    fill_top: gpui::Rgba,
    fill_bottom: gpui::Rgba,
    min_scale: f64,
    width: gpui::Pixels,
    height: gpui::Pixels,
) -> impl IntoElement {
    canvas(
        move |_bounds, _window, _cx| samples,
        move |bounds, samples, window, _cx| {
            if samples.len() < 2 {
                return;
            }
            let max_v = samples.iter().copied().fold(min_scale.max(1.0), f64::max);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let step = w / ((samples.len() - 1) as f32);

            let mut stroke = PathBuilder::stroke(px(1.5));
            let mut fill = PathBuilder::fill();
            fill.move_to(point(bounds.left(), bounds.bottom()));
            for (idx, val) in samples.iter().enumerate() {
                let x = bounds.origin.x + px(idx as f32 * step);
                let norm = (*val / max_v).clamp(0.0, 1.0) as f32;
                let y = bounds.origin.y + px(h - norm * (h - 4.0) - 2.0);
                fill.line_to(point(x, y));
                if idx == 0 {
                    stroke.move_to(point(x, y));
                } else {
                    stroke.line_to(point(x, y));
                }
            }
            fill.line_to(point(bounds.right(), bounds.bottom()));
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(
                    path,
                    gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(fill_top, 0.),
                        gpui::linear_color_stop(fill_bottom, 1.),
                    ),
                );
            }
            if let Ok(path) = stroke.build() {
                window.paint_path(path, stroke_color);
            }
        },
    )
    .w(width)
    .h(height)
}
