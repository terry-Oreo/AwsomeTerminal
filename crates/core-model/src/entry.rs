use crate::path::RemotePath;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Kind of a remote filesystem object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    File,
    Directory,
    Symlink,
    Other,
}

/// POSIX file permission bits (including setuid/setgid/sticky).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PosixPermissions(pub u32);

impl PosixPermissions {
    /// Returns the lowest 12 mode bits (`0o7777`).
    pub fn mode_bits(self) -> u32 {
        self.0 & 0o7777
    }

    /// Returns standard rwx 9 bits (`0o777`).
    pub fn rwx_bits(self) -> u32 {
        self.0 & 0o777
    }

    /// Formats as 4-digit octal when special bits exist, otherwise 3-digit (e.g. `0755` or `4755`).
    pub fn octal_string(self) -> String {
        let bits = self.mode_bits();
        if bits > 0o777 {
            format!("{bits:04o}")
        } else {
            format!("{bits:03o}")
        }
    }

    /// Formats as Unix symbolic permissions string (e.g. `rwxr-xr-x`, `rwsr-xr-t`).
    pub fn symbolic_string(self) -> String {
        let m = self.mode_bits();
        let mut s = String::with_capacity(9);
        let triplet = |shift: u32,
                       special_bit: u32,
                       special_char_exec: char,
                       special_char_noexec: char,
                       out: &mut String| {
            out.push(if (m & (0o4 << shift)) != 0 { 'r' } else { '-' });
            out.push(if (m & (0o2 << shift)) != 0 { 'w' } else { '-' });
            let exec = (m & (0o1 << shift)) != 0;
            let special = (m & special_bit) != 0;
            out.push(match (exec, special) {
                (true, true) => special_char_exec,
                (false, true) => special_char_noexec,
                (true, false) => 'x',
                (false, false) => '-',
            });
        };
        triplet(6, 0o4000, 's', 'S', &mut s);
        triplet(3, 0o2000, 's', 'S', &mut s);
        triplet(0, 0o1000, 't', 'T', &mut s);
        s
    }

    pub fn is_setuid(self) -> bool {
        (self.0 & 0o4000) != 0
    }

    pub fn is_setgid(self) -> bool {
        (self.0 & 0o2000) != 0
    }

    pub fn is_sticky(self) -> bool {
        (self.0 & 0o1000) != 0
    }
}

impl fmt::Display for PosixPermissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.symbolic_string())
    }
}

/// Metadata associated with a remote file or directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMetadata {
    pub size: Option<u64>,
    pub permissions: Option<PosixPermissions>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
    pub atime: Option<DateTime<Utc>>,
    pub mtime: Option<DateTime<Utc>>,
    pub symlink_target: Option<String>,
    pub checksum: Option<String>,
}

/// Remote filesystem entry returned by `list`, `stat`, `lstat`, and `find`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: RemotePath,
    pub name: String,
    pub kind: FileKind,
    /// When `kind == FileKind::Symlink`, indicates the resolved target's kind if known.
    pub resolved_kind: Option<FileKind>,
    pub metadata: FileMetadata,
}

impl FileEntry {
    /// Returns true if this entry is a directory or a symlink pointing to a directory.
    pub fn is_dir_or_link_to_dir(&self) -> bool {
        self.kind == FileKind::Directory
            || (self.kind == FileKind::Symlink && self.resolved_kind == Some(FileKind::Directory))
    }

    /// Returns true if this entry is a regular file.
    pub fn is_file(&self) -> bool {
        self.kind == FileKind::File
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_formatting() {
        assert_eq!(PosixPermissions(0o755).octal_string(), "755");
        assert_eq!(PosixPermissions(0o755).symbolic_string(), "rwxr-xr-x");
        assert_eq!(PosixPermissions(0o4755).symbolic_string(), "rwsr-xr-x");
        assert_eq!(PosixPermissions(0o1777).symbolic_string(), "rwxrwxrwt");
        assert_eq!(PosixPermissions(0o4644).symbolic_string(), "rwSr--r--");
    }
}
