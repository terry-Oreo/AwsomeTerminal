use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Point},
    term::cell::Flags,
};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    LocalPath { path: PathBuf, line: Option<usize> },
    RemotePath(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLink {
    pub start: Point,
    pub end: Point,
    pub target: LinkTarget,
}

fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"https?://[^\s<>"'`]+"#).unwrap())
}

fn path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?:[A-Za-z]:[\\/][^\s<>"'`():;,]+|(?:~|\.{1,2})?/[^\s<>"'`():;,]+|[A-Za-z0-9_.\-]+/[^\s<>"'`():;,]+)(?::(\d+)(?::\d+)?)?"#).unwrap()
    })
}

fn trim_url_trailing(raw: &str) -> &str {
    let mut s = raw;
    loop {
        if let Some(last) = s.chars().last() {
            let strip = match last {
                '.' | ',' | ';' | ':' | '!' | '?' => true,
                ')' => s.matches(')').count() > s.matches('(').count(),
                ']' => s.matches(']').count() > s.matches('[').count(),
                '}' => s.matches('}').count() > s.matches('{').count(),
                _ => false,
            };
            if strip {
                s = &s[..s.len() - last.len_utf8()];
                continue;
            }
        }
        break;
    }
    s
}

fn logical_line_at<T: EventListener>(
    term: &Term<T>,
    point: Point,
) -> (String, Vec<Point>, Option<usize>) {
    let grid = term.grid();
    let topmost = term.topmost_line();
    let bottommost = term.bottommost_line();
    let last_col = term.last_column();
    let mut start_line = point.line;
    while start_line > topmost
        && grid[Point::new(start_line - 1, last_col)]
            .flags
            .contains(Flags::WRAPLINE)
    {
        start_line -= 1;
    }
    let mut end_line = point.line;
    while end_line < bottommost
        && grid[Point::new(end_line, last_col)]
            .flags
            .contains(Flags::WRAPLINE)
    {
        end_line += 1;
    }

    let mut text = String::new();
    let mut points = Vec::new();
    let mut hit_byte = None;
    let mut line = start_line;
    loop {
        let row = &grid[line];
        for col in 0..term.columns() {
            let pt = Point::new(line, Column(col));
            let cell = &row[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let byte_idx = text.len();
            if pt == point {
                hit_byte = Some(byte_idx);
            }
            let ch = if cell.c == '\0' { ' ' } else { cell.c };
            text.push(ch);
            for _ in 0..ch.len_utf8() {
                points.push(pt);
            }
        }
        if line >= end_line {
            break;
        }
        line += 1;
    }
    (text, points, hit_byte)
}

fn resolve_local_candidate(raw: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let expanded = if raw == "~" {
        dirs::home_dir()?
    } else if let Some(rest) = raw.strip_prefix("~/") {
        dirs::home_dir()?.join(rest)
    } else if Path::new(raw).is_absolute() || raw.starts_with('/') {
        PathBuf::from(raw)
    } else if let Some(base) = cwd {
        base.join(raw)
    } else {
        PathBuf::from(raw)
    };
    expanded.exists().then_some(expanded)
}

pub fn detect_link_in_text(
    text: &str,
    cursor_byte: usize,
    cwd: Option<&Path>,
    is_remote: bool,
) -> Option<(usize, usize, LinkTarget)> {
    for m in url_regex().find_iter(text) {
        let trimmed = trim_url_trailing(m.as_str());
        let end = m.start() + trimmed.len();
        if cursor_byte >= m.start() && cursor_byte < end && !trimmed.is_empty() {
            return Some((m.start(), end, LinkTarget::Url(trimmed.to_owned())));
        }
    }
    for caps in path_regex().captures_iter(text) {
        let full = caps.get(0)?;
        if cursor_byte < full.start() || cursor_byte >= full.end() {
            continue;
        }
        let line_num = caps.get(1).and_then(|m| m.as_str().parse::<usize>().ok());
        let raw_path = if let Some(lm) = caps.get(1) {
            let colon = lm.start() - full.start() - 1;
            &full.as_str()[..colon]
        } else {
            full.as_str()
        };
        if raw_path.len() < 2 || raw_path.starts_with("//") {
            continue;
        }
        if is_remote {
            if raw_path.as_bytes().get(1) == Some(&b':') {
                continue;
            }
            let resolved = if raw_path.starts_with('/') || raw_path.starts_with("~/") {
                raw_path.to_owned()
            } else if let Some(base) = cwd {
                format!(
                    "{}/{}",
                    base.to_string_lossy().trim_end_matches('/'),
                    raw_path.strip_prefix("./").unwrap_or(raw_path)
                )
            } else {
                continue;
            };
            return Some((full.start(), full.end(), LinkTarget::RemotePath(resolved)));
        } else if let Some(path) = resolve_local_candidate(raw_path, cwd) {
            return Some((
                full.start(),
                full.end(),
                LinkTarget::LocalPath {
                    path,
                    line: line_num,
                },
            ));
        }
    }
    None
}

pub fn detect_link_at<T: EventListener>(
    term: &Term<T>,
    point: Point,
    cwd: Option<&Path>,
    is_remote: bool,
) -> Option<DetectedLink> {
    if point.line < term.topmost_line() || point.line > term.bottommost_line() {
        return None;
    }
    let (text, points, hit_byte) = logical_line_at(term, point);
    let cursor_byte = hit_byte?;
    let (start_b, end_b, target) = detect_link_in_text(&text, cursor_byte, cwd, is_remote)?;
    let start = *points.get(start_b)?;
    let end = *points.get(end_b.saturating_sub(1))?;
    Some(DetectedLink { start, end, target })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_links_preserve_parents_and_resolve_home_on_the_server() {
        for (text, expected) in [
            ("~/app.v2", "~/app.v2"),
            ("../README", "/srv/current/../README"),
            ("./src/main.rs:12", "/srv/current/src/main.rs"),
        ] {
            assert_eq!(
                detect_link_in_text(text, 3, Some(Path::new("/srv/current")), true)
                    .unwrap()
                    .2,
                LinkTarget::RemotePath(expected.into())
            );
        }
        assert!(detect_link_in_text("./src", 3, None, true).is_none());
    }

    #[test]
    fn detects_urls_and_trims_trailing_punctuation() {
        let s = "see (https://example.com/a/b?c=1).";
        let idx = s.find("example").unwrap();
        let (_, _, target) = detect_link_in_text(s, idx, None, false).unwrap();
        assert_eq!(
            target,
            LinkTarget::Url("https://example.com/a/b?c=1".into())
        );
    }

    #[test]
    fn detects_local_path_with_line_and_remote_path() {
        let dir = std::env::temp_dir().join(format!("mysftp-link-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("demo.rs");
        std::fs::write(&f, "fn main() {}\n").unwrap();
        let text = format!("error at {}:12:5", f.display());
        let (_, _, target) = detect_link_in_text(&text, 12, None, false).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            target,
            LinkTarget::LocalPath {
                path: f,
                line: Some(12),
            }
        );

        let rtext = "open ./logs/app.log now";
        let (_, _, rtarget) =
            detect_link_in_text(rtext, 8, Some(Path::new("/var/www")), true).unwrap();
        assert_eq!(
            rtarget,
            LinkTarget::RemotePath("/var/www/logs/app.log".into())
        );
    }
}
