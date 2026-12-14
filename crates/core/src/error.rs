use thiserror::Error;

pub type Result<T> = std::result::Result<T, AnyfileError>;

#[derive(Debug, Error)]
pub enum AnyfileError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("IPC serialization error: {0}")]
    Serialization(#[from] postcard::Error),

    #[error("Invalid query syntax: {0}")]
    InvalidQuery(String),

    #[error("Daemon is not running")]
    DaemonUnavailable,
}
