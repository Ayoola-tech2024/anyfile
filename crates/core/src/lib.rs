pub mod chunker;
pub mod config;
pub mod crawler;
pub mod embed;
pub mod error;
pub mod extract;
pub mod hybrid;
pub mod ipc;
pub mod lexical;
pub mod license;
pub mod protocol;
pub mod query;
pub mod vector;

pub use chunker::{chunk_text, DEFAULT_CHUNK_OVERLAP, DEFAULT_CHUNK_SIZE};
pub use config::AnyfileConfig;
pub use crawler::{crawl_stream, FileEntry};
pub use embed::{CandleBgeEmbedder, ModelManager, TextEmbedder};
pub use error::{AnyfileError, Result};
pub use extract::extract_text;
pub use hybrid::{rrf_merge, DEFAULT_RRF_K};
pub use ipc::{bind_ipc, read_frame, send_ipc, write_frame, DEFAULT_IPC_NAME};
pub use lexical::{IndexOverview, IndexStats, LexicalIndex};
pub use license::{
    activate_license, load_license_tier, sign_license_key, verify_license_key, LicensePayload,
    LicenseTier, DEFAULT_PUBLIC_KEY,
};
pub use protocol::{IpcRequest, IpcResponse, SearchHit, SearchMode};
pub use query::{parse_query, ParsedQuery, QueryTerm, SizeFilter};
pub use vector::VectorStore;
