use gpui::{Hsla, Rgba, rgb, rgba};

pub fn bg_base() -> Rgba {
    rgb(0x16181d)
}

pub fn bg_sidebar() -> Rgba {
    rgb(0x1b1e24)
}

pub fn bg_surface() -> Rgba {
    rgb(0x20242c)
}

pub fn bg_elevated() -> Rgba {
    rgb(0x282d37)
}

pub fn bg_hover() -> Rgba {
    rgb(0x2d333f)
}

pub fn bg_selected() -> Hsla {
    rgba(0x3b82f638).into()
}

pub fn border() -> Rgba {
    rgb(0x2e3440)
}

pub fn border_strong() -> Rgba {
    rgb(0x3e4656)
}

pub fn text_primary() -> Rgba {
    rgb(0xe6edf3)
}

pub fn text_secondary() -> Rgba {
    rgb(0x9da7b3)
}

pub fn text_muted() -> Rgba {
    rgb(0x6e7681)
}

pub fn accent_blue() -> Rgba {
    rgb(0x58a6ff)
}

pub fn accent_green() -> Rgba {
    rgb(0x3fb950)
}

pub fn accent_amber() -> Rgba {
    rgb(0xd29922)
}

pub fn accent_red() -> Rgba {
    rgb(0xf85149)
}

pub fn badge_dir() -> Rgba {
    rgb(0x6cb6ff)
}

pub fn badge_link() -> Rgba {
    rgb(0xc792ea)
}

pub fn modal_backdrop() -> Hsla {
    rgba(0x00000088).into()
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    format!("{val:.1} {}", UNITS[idx])
}

pub fn format_speed(bps: f64) -> String {
    if bps < 1024.0 {
        format!("{bps:.0} B/s")
    } else if bps < 1024.0 * 1024.0 {
        format!("{:.1} KiB/s", bps / 1024.0)
    } else {
        format!("{:.2} MiB/s", bps / (1024.0 * 1024.0))
    }
}
