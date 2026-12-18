use thiserror::Error;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("authentication failed: {0}")]
    AuthFailed(String),

    #[error("host key rejected by user or policy: {0}")]
    HostKeyRejected(String),

    #[error("host key changed for {host}:{port} (known_hosts line {expected_line})")]
    HostKeyChanged {
        host: String,
        port: u16,
        expected_line: usize,
    },

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("already exists: {0}")]
    AlreadyExists(String),

    #[error("directory not empty: {0}")]
    NotEmpty(String),

    #[error("disconnected: {0}")]
    Disconnected(String),

    #[error("operation timed out: {0}")]
    Timeout(String),

    #[error("operation cancelled")]
    Cancelled,

    #[error("unsupported operation: {0}")]
    Unsupported(String),

    #[error("invalid path: {0}")]
    InvalidPath(String),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("store error: {0}")]
    Store(String),

    #[error("{0}")]
    Other(String),
}

impl CoreError {
    /// Returns true if retrying the operation on a fresh connection may succeed.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Disconnected(_) | Self::Timeout(_))
    }
}
