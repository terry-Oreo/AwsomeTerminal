use crate::theme;
use gpui::{IntoElement, PathBuilder, Styled, canvas, point, px};

/// GPU-accelerated Metal sparkline rendering recent transfer throughput samples (bytes/sec).
pub fn speed_sparkline(samples: Vec<f64>) -> impl IntoElement {
    canvas(
        move |_bounds, _window, _cx| samples,
        move |bounds, samples, window, _cx| {
            if samples.len() < 2 {
                return;
            }
            let max_v = samples
                .iter()
                .copied()
                .fold(1024.0_f64, f64::max);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let step = w / ((samples.len() - 1) as f32);

            let mut stroke = PathBuilder::stroke(px(1.6));
            for (idx, val) in samples.iter().enumerate() {
                let x = bounds.origin.x + px(idx as f32 * step);
                let norm = (*val / max_v).clamp(0.0, 1.0) as f32;
                let y = bounds.origin.y + px(h - norm * (h - 4.0) - 2.0);
                if idx == 0 {
                    stroke.move_to(point(x, y));
                } else {
                    stroke.line_to(point(x, y));
                }
            }
            if let Ok(path) = stroke.build() {
                window.paint_path(path, theme::accent_blue());
            }
        },
    )
    .w(px(160.))
    .h(px(26.))
}
