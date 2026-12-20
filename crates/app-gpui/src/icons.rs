//! Monochrome 24-unit line icons. GPUI caches the raster by SVG content.
use crate::theme;
use gpui::{Svg, prelude::*, px, svg};

#[derive(Clone, Copy)]
pub enum Icon {
    Server,
    Transfer,
    Check,
    Palette,
    Text,
    Split,
    Keyboard,
    Network,
}

impl Icon {
    pub fn view(self, size: f32) -> Svg {
        macro_rules! path {
            ($d:literal) => {
                concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path fill="none" stroke="black" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d=""#,
                    $d, r#""/></svg>"#)
            };
        }
        let data = match self {
            Self::Server => path!("M3 4H21V10H3ZM3 14H21V20H3ZM6 7H7M6 17H7M11 7H17M11 17H17"),
            Self::Transfer => path!("M7 20V4L3 8M7 4L11 8M17 4V20L13 16M17 20L21 16"),
            Self::Check => path!("M4 12L10 18L20 6"),
            Self::Palette => path!(
                "M12 21A9 9 0 1 1 21 12Q21 15 17 15H15Q12 15 14 18Q16 21 12 21ZM7 11H7.5M10 7H10.5M15 8H15.5"
            ),
            Self::Text => path!("M4 8V4H20V8M12 4V20M8 20H16"),
            Self::Split => path!("M3 4H21V20H3ZM12 4V20"),
            Self::Keyboard => {
                path!("M2 5H22V19H2ZM6 9H7M11 9H12M16 9H17M6 12H7M11 12H12M16 12H17M8 15H16")
            }
            Self::Network => {
                path!("M9 3H15V9H9ZM3 16H9V21H3ZM15 16H21V21H15ZM12 9V12M6 16V12H18V16")
            }
        };
        svg()
            .data(data.as_bytes())
            .flex_none()
            .size(px(size))
            .text_color(theme::text_secondary())
    }
}
