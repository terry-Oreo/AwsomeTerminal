use core_model::CoreError;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::StatusCode;

pub fn map_sftp_error(err: SftpError) -> CoreError {
    match err {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => CoreError::NotFound(status.error_message),
            StatusCode::PermissionDenied => CoreError::PermissionDenied(status.error_message),
            StatusCode::OpUnsupported => CoreError::Unsupported(status.error_message),
            StatusCode::ConnectionLost | StatusCode::NoConnection => {
                CoreError::Disconnected(status.error_message)
            }
            StatusCode::Failure => {
                let msg = status.error_message;
                let lower = msg.to_lowercase();
                if lower.contains("not empty") {
                    CoreError::NotEmpty(msg)
                } else if lower.contains("exist") {
                    CoreError::AlreadyExists(msg)
                } else if lower.contains("no such") || lower.contains("not found") {
                    CoreError::NotFound(msg)
                } else if lower.contains("permission") || lower.contains("denied") {
                    CoreError::PermissionDenied(msg)
                } else {
                    CoreError::Protocol(msg)
                }
            }
            other => CoreError::Protocol(format!("{other}: {}", status.error_message)),
        },
        SftpError::Timeout => CoreError::Timeout("SFTP request timed out".into()),
        SftpError::Limited(msg) => CoreError::Protocol(format!("server limit exceeded: {msg}")),
        SftpError::IO(msg) => CoreError::Disconnected(format!("SFTP I/O: {msg}")),
        SftpError::UnexpectedPacket => CoreError::Protocol("unexpected SFTP packet".into()),
        SftpError::UnexpectedBehavior(msg) => {
            if msg.contains("closed") || msg.contains("RecvError") || msg.contains("SendError") {
                CoreError::Disconnected(msg)
            } else {
                CoreError::Protocol(msg)
            }
        }
    }
}

pub fn map_russh_error(err: russh::Error) -> CoreError {
    match err {
        russh::Error::Disconnect
        | russh::Error::HUP
        | russh::Error::SendError
        | russh::Error::RecvError => CoreError::Disconnected(err.to_string()),
        russh::Error::InactivityTimeout | russh::Error::KeepaliveTimeout => {
            CoreError::Timeout(err.to_string())
        }
        russh::Error::UnknownKey | russh::Error::WrongServerSig => {
            CoreError::HostKeyRejected(err.to_string())
        }
        russh::Error::NotAuthenticated => CoreError::AuthFailed(err.to_string()),
        russh::Error::IO(io) => CoreError::Io(io),
        other => CoreError::Protocol(other.to_string()),
    }
}
