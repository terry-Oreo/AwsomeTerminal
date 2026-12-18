use serde::{Deserialize, Serialize};
use std::fmt;

/// Normalized POSIX-style remote path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RemotePath(String);

impl RemotePath {
    /// Creates and normalizes a remote POSIX path.
    ///
    /// - Collapses repeated `/`
    /// - Resolves `.` and `..` segments
    /// - Preserves leading `/` for absolute paths
    /// - Empty or `.` relative path normalizes to `"."`
    pub fn new(raw: impl AsRef<str>) -> Self {
        Self(normalize_posix(raw.as_ref()))
    }

    /// Root path `"/"`.
    pub fn root() -> Self {
        Self("/".to_string())
    }

    /// Returns the normalized path string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes self and returns the underlying string.
    pub fn into_inner(self) -> String {
        self.0
    }

    /// Whether this path is absolute (starts with `/`).
    pub fn is_absolute(&self) -> bool {
        self.0.starts_with('/')
    }

    /// Whether this path is `"/"`.
    pub fn is_root(&self) -> bool {
        self.0 == "/"
    }

    /// Returns the parent directory if one exists (`"/"` has no parent).
    pub fn parent(&self) -> Option<Self> {
        if self.0 == "/" || self.0 == "." {
            return None;
        }
        match self.0.rfind('/') {
            Some(0) => Some(Self::root()),
            Some(idx) => Some(Self(self.0[..idx].to_string())),
            None => Some(Self(".".to_string())),
        }
    }

    /// Returns the final component of the path, or `None` for `"/"` or `"."`.
    pub fn file_name(&self) -> Option<&str> {
        if self.0 == "/" || self.0 == "." {
            return None;
        }
        match self.0.rfind('/') {
            Some(idx) => Some(&self.0[idx + 1..]),
            None => Some(&self.0),
        }
    }

    /// Joins `child` onto this path and normalizes the result.
    /// If `child` is absolute, `child` replaces `self` (matching POSIX `Path::join`).
    pub fn join(&self, child: impl AsRef<str>) -> Self {
        let child = child.as_ref();
        if child.starts_with('/') {
            return Self::new(child);
        }
        if self.0 == "/" {
            Self::new(format!("/{child}"))
        } else if self.0 == "." {
            Self::new(child)
        } else {
            Self::new(format!("{}/{child}", self.0))
        }
    }

    /// Returns the relative path from `base` to `self`, if `self` is inside `base`.
    pub fn relative_to(&self, base: &Self) -> Option<String> {
        if self == base {
            return Some(String::new());
        }
        if base.is_root() && self.is_absolute() {
            return Some(self.0.trim_start_matches('/').to_string());
        }
        let prefix = format!("{}/", base.0);
        self.0.strip_prefix(&prefix).map(|s| s.to_string())
    }

    /// Escapes the path for safe POSIX `/bin/sh` single-quoted execution.
    pub fn shell_quote(&self) -> String {
        shell_quote_str(&self.0)
    }
}

/// Strictly quotes any string for POSIX `/bin/sh` using single quotes.
pub fn shell_quote_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn normalize_posix(raw: &str) -> String {
    let is_abs = raw.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(&last) = stack.last() {
                    if last != ".." {
                        stack.pop();
                    } else if !is_abs {
                        stack.push("..");
                    }
                } else if !is_abs {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }
    if is_abs {
        if stack.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", stack.join("/"))
        }
    } else if stack.is_empty() {
        ".".to_string()
    } else {
        stack.join("/")
    }
}

impl fmt::Display for RemotePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for RemotePath {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for RemotePath {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_paths() {
        assert_eq!(RemotePath::new("/a//b/./c/../d/").as_str(), "/a/b/d");
        assert_eq!(RemotePath::new("/../../").as_str(), "/");
        assert_eq!(RemotePath::new("").as_str(), ".");
        assert_eq!(RemotePath::new("a/b/../c").as_str(), "a/c");
        assert_eq!(RemotePath::new("../a").as_str(), "../a");
    }

    #[test]
    fn parent_and_file_name() {
        let p = RemotePath::new("/var/log/syslog");
        assert_eq!(p.file_name(), Some("syslog"));
        assert_eq!(p.parent().unwrap().as_str(), "/var/log");
        assert_eq!(RemotePath::root().parent(), None);
        assert_eq!(RemotePath::root().file_name(), None);
    }

    #[test]
    fn join_and_relative() {
        let base = RemotePath::new("/srv/data");
        let child = base.join("2026/report.csv");
        assert_eq!(child.as_str(), "/srv/data/2026/report.csv");
        assert_eq!(
            child.relative_to(&base).as_deref(),
            Some("2026/report.csv")
        );
        assert_eq!(base.join("/etc/hosts").as_str(), "/etc/hosts");
    }

    #[test]
    fn shell_quote_escapes_injection() {
        let p = RemotePath::new("/tmp/a'b; rm -rf /etc");
        assert_eq!(p.shell_quote(), "'/tmp/a'\\''b; rm -rf /etc'");
    }
}
