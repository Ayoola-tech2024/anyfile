pub mod config;
pub mod crawler;
pub mod error;
pub mod extract;
pub mod ipc;
pub mod lexical;
pub mod protocol;
pub mod query;

pub use config::AnyfileConfig;
pub use crawler::{crawl_stream, FileEntry};
pub use error::{AnyfileError, Result};
pub use extract::extract_text;
pub use ipc::{bind_ipc, read_frame, send_ipc, write_frame, DEFAULT_IPC_NAME};
pub use lexical::{IndexOverview, IndexStats, LexicalIndex};
pub use protocol::{IpcRequest, IpcResponse, SearchHit, SearchMode};
pub use query::{parse_query, ParsedQuery, QueryTerm, SizeFilter};
