pub mod config;
pub mod crawler;
pub mod error;
pub mod lexical;
pub mod protocol;
pub mod query;

pub use config::AnyfileConfig;
pub use crawler::{crawl_stream, FileEntry};
pub use error::{AnyfileError, Result};
pub use lexical::{IndexOverview, IndexStats, LexicalIndex};
pub use protocol::{IpcRequest, IpcResponse, SearchHit, SearchMode};
pub use query::{parse_query, ParsedQuery, QueryTerm, SizeFilter};
