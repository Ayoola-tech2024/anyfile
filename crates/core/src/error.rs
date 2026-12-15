use thiserror::Error;

pub type Result<T> = std::result::Result<T, AnyfileError>;

#[derive(Debug, Error)]
pub enum AnyfileError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("IPC serialization error: {0}")]
    Serialization(#[from] postcard::Error),

    #[error("Search index error: {0}")]
    Index(#[from] tantivy::TantivyError),

    #[error("Directory open error: {0}")]
    OpenDirectory(#[from] tantivy::directory::error::OpenDirectoryError),

    #[error("Directory walk error: {0}")]
    Walk(#[from] ignore::Error),

    #[error("Invalid query syntax: {0}")]
    InvalidQuery(String),

    #[error("Vector store error: {0}")]
    Vector(String),

    #[error("Embedding error: {0}")]
    Embed(String),

    #[error("Invalid license key: {0}")]
    InvalidLicense(String),

    #[error("Daemon is not running")]
    DaemonUnavailable,
}
