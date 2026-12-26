//! Monochrome 24-unit line icons. GPUI caches the raster by SVG content.
use crate::theme;
use gpui::{Svg, prelude::*, px, svg};

/// In-window panels have no AppKit title bar of their own.
pub(crate) fn popup_close(id: &'static str) -> gpui::Stateful<gpui::Div> {
    gpui::div()
        .id(id)
        .group("popup-close")
        .flex_none()
        .size(px(24.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(theme::tint(theme::text_primary(), 0.08))
        .hover(|s| s.bg(theme::tint(theme::text_primary(), 0.16)))
        .active(|s| s.bg(theme::tint(theme::text_primary(), 0.22)))
        .tooltip(crate::terminal::hint(crate::i18n::tr("关闭")))
        .child(
            Icon::Close
                .view(16.)
                .group_hover("popup-close", |s| s.text_color(theme::text_primary())),
        )
}

#[derive(Clone, Copy)]
pub enum Icon {
    Activity,
    Download,
    More,
    Warning,
    Play,
    Pause,
    Sidebar,
    ChevronDown,
    ChevronUp,
    Remote,
    Search,
    Undo,
    Server,
    Terminal,
    Folder,
    File,
    Link,
    Bookmark,
    Transfer,
    Plus,
    Close,
    Check,
    Up,
    Refresh,
    NewFolder,
    Upload,
    Drive,
    Lock,
    Connect,
    Disconnect,
    Cloud,
    Sliders,
    Palette,
    Text,
    Split,
    Keyboard,
    Network,
    User,
    Key,
    Globe,
    Port,
    PopOut,
    Edit,
    Trash,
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
            Self::Activity => path!("M2 12H6L9 4L14 20L17 12H22"),
            Self::Download => path!("M4 16V20H20V16M12 3V15M7 10L12 15L17 10"),
            Self::More => path!(
                "M2 12A10 10 0 1 0 22 12A10 10 0 1 0 2 12ZM7 12H7.5M11.75 12H12.25M16.5 12H17"
            ),
            Self::Warning => {
                path!("M10.3 4Q12 1 13.7 4L22 18.5Q23 21 20 21H4Q1 21 2 18.5ZM12 9V13M12 17V17.2")
            }
            Self::Play => path!("M6 4L20 12L6 20Z"),
            Self::Pause => path!("M7 4H9V20H7ZM15 4H17V20H15Z"),
            Self::Sidebar => {
                path!("M5 4H19Q22 4 22 7V17Q22 20 19 20H5Q2 20 2 17V7Q2 4 5 4ZM9 4V20M5 8H6M5 11H6")
            }
            Self::ChevronDown => path!("M5 9L12 16L19 9"),
            Self::ChevronUp => path!("M5 15L12 8L19 15"),
            Self::Remote => path!(
                "M20 9H4Q2 9 2 7V5Q2 3 4 3H20Q22 3 22 5V7Q22 9 20 9ZM5.5 6H6M9 6H10M10 12H4Q2 12 2 14V16Q2 18 4 18H8M5.5 15H6M13 14H22M19 11L22 14L19 17M20 20H11M14 17L11 20L14 23"
            ),
            Self::Search => path!("M17 10A7 7 0 1 1 3 10A7 7 0 1 1 17 10ZM15 15L21 21"),
            Self::Undo => path!("M3 10A9 9 0 1 1 4.5 17M3 4V10H9"),
            Self::Server => path!("M3 4H21V10H3ZM3 14H21V20H3ZM6 7H7M6 17H7M11 7H17M11 17H17"),
            Self::Terminal => path!(
                "M5 4H19Q22 4 22 7V17Q22 20 19 20H5Q2 20 2 17V7Q2 4 5 4ZM6 9L9 12L6 15M12 15H17"
            ),
            Self::Folder => {
                path!("M2 6Q2 4 4 4H9L12 7H20Q22 7 22 9V18Q22 20 20 20H4Q2 20 2 18ZM2 10H22")
            }
            Self::File => path!("M5 2H14L19 7V22H5ZM14 2V8H19M9 13H15M9 17H13"),
            Self::Link => path!(
                "M10 14L14 10M8 11L5 14A4 4 0 0 0 11 20L14 17M10 7L13 4A4 4 0 0 1 19 10L16 13"
            ),
            Self::Bookmark => path!("M5 21V5Q5 3 7 3H17Q19 3 19 5V21L12 16ZM9 8H15"),
            Self::Transfer => path!("M7 20V4L3 8M7 4L11 8M17 4V20L13 16M17 20L21 16"),
            Self::Plus => path!("M5 12H19M12 5V19"),
            Self::Close => path!("M6 6L18 18M6 18L18 6"),
            Self::Check => path!("M4 12L10 18L20 6"),
            Self::Up => path!("M12 20V4M5 11L12 4L19 11"),
            Self::Refresh => path!("M20 10A8 8 0 1 0 19 16M20 4V10H14"),
            Self::NewFolder => path!("M2 5H9L12 8H22V20H2ZM9 14H15M12 11V17"),
            Self::Upload => path!("M4 16V20H20V16M12 15V3M7 8L12 3L17 8"),
            Self::Drive => path!("M2 14L6 5H18L22 14V20H2ZM2 14H22M16 17H18"),
            Self::Lock => path!("M5 10H19V21H5ZM8 10V7A4 4 0 0 1 16 7V10M12 14V17"),
            Self::Connect => path!("M9 3V8M15 3V8M5 8H19M7 8V12A5 5 0 0 0 17 12V8M12 17V21"),
            Self::Disconnect => {
                path!("M3 3L21 21M9 3V5M15 3V8M12 8H19M7 8V12Q7 17 12 17H15M17 8V12M12 17V21")
            }
            Self::Cloud => path!("M6 18A5 5 0 0 1 6 8A7 7 0 0 1 19 10A4 4 0 0 1 18 18Z"),
            Self::Sliders => path!("M3 7H6M10 7H21M3 17H14M18 17H21M6 5H10V9H6ZM14 15H18V19H14Z"),
            Self::Palette => path!(
                "M12 21A9 9 0 1 1 21 12Q21 15 17 15H15Q12 15 14 18Q16 21 12 21ZM7 11H7.5M10 7H10.5M15 8H15.5"
            ),
            Self::Text => path!("M4 8V4H20V8M12 4V20M8 20H16"),
            Self::Split => path!("M6 4H18Q21 4 21 7V17Q21 20 18 20H6Q3 20 3 17V7Q3 4 6 4ZM12 4V20"),
            Self::Keyboard => {
                path!("M2 5H22V19H2ZM6 9H7M11 9H12M16 9H17M6 12H7M11 12H12M16 12H17M8 15H16")
            }
            Self::Network => {
                path!("M9 3H15V9H9ZM3 16H9V21H3ZM15 16H21V21H15ZM12 9V12M6 16V12H18V16")
            }
            Self::User => path!("M8 7A4 4 0 1 0 16 7A4 4 0 1 0 8 7M4 21Q4 14 12 14Q20 14 20 21"),
            Self::Key => path!("M12 13A5 5 0 1 1 11 10L18 3H22V7H19V10H16L13 13ZM7 16H7.5"),
            Self::Globe => {
                path!("M3 12A9 9 0 1 0 21 12A9 9 0 1 0 3 12M3 12H21M12 3Q5 12 12 21Q19 12 12 3")
            }
            Self::PopOut => {
                path!("M14 3H21V10M21 3L11 13M10 5H4Q3 5 3 6V20Q3 21 4 21H18Q19 21 19 20V14")
            }
            Self::Trash => path!("M3 6H21M9 6V3H15V6M6 6L7 21H17L18 6M10 10V17M14 10V17"),
            Self::Edit => path!("M4 16L16 4L20 8L8 20L3 21ZM13 7L17 11"),
            Self::Port => path!("M10 4L7 20M17 4L14 20M5 9H21M3 15H19"),
        };
        svg()
            .data(data.as_bytes())
            .flex_none()
            .size(px(size))
            .text_color(theme::text_secondary())
    }
}
