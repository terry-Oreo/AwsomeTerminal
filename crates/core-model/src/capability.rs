use bitflags::bitflags;
use serde::{Deserialize, Serialize};

bitflags! {
    /// Protocol and session capabilities advertised dynamically after handshake.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct Capabilities: u32 {
        const LIST          = 1 << 0;
        const READ          = 1 << 1;
        const WRITE         = 1 << 2;
        /// Byte-range download resume.
        const RESUME        = 1 << 3;
        const POSIX_PERMS   = 1 << 4;
        const CHOWN         = 1 << 5;
        const TIMESTAMPS    = 1 << 6;
        const SYMLINK       = 1 << 7;
        const HARDLINK      = 1 << 8;
        const POSIX_RENAME  = 1 << 9;
        const FSYNC         = 1 << 10;
        const QUOTA         = 1 << 11;
        const SERVER_COPY   = 1 << 12;
        const ARCHIVE       = 1 << 13;
        const CHECKSUM      = 1 << 14;
        const FIND          = 1 << 15;
        const REMOTE_EXEC   = 1 << 16;
        const UPLOAD_RESUME = 1 << 17;
    }
}
