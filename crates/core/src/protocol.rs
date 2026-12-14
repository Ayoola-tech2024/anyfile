use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum SearchMode {
    Lexical,
    Hybrid,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub filename: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub score: f32,
    pub offline: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum IpcRequest {
    Ping,
    Status,
    Search {
        query: String,
        limit: usize,
        mode: SearchMode,
    },
    IndexPath {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum IpcResponse {
    Pong,
    Status {
        indexed_files: u64,
        indexed_chunks: u64,
        model_loaded: bool,
    },
    SearchResults {
        hits: Vec<SearchHit>,
        elapsed_ms: u64,
    },
    Ack,
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_roundtrip_with_postcard() {
        let req = IpcRequest::Search {
            query: "ext:pdf invoice".to_string(),
            limit: 25,
            mode: SearchMode::Hybrid,
        };
        let bytes = postcard::to_allocvec(&req).expect("serialize request");
        let decoded: IpcRequest = postcard::from_bytes(&bytes).expect("deserialize request");
        assert_eq!(req, decoded);

        let resp = IpcResponse::SearchResults {
            hits: vec![SearchHit {
                path: PathBuf::from("/docs/invoice.pdf"),
                filename: "invoice.pdf".to_string(),
                size_bytes: 4096,
                modified_unix: 1_700_000_000,
                score: 0.98,
                offline: false,
            }],
            elapsed_ms: 4,
        };
        let resp_bytes = postcard::to_allocvec(&resp).expect("serialize response");
        let decoded_resp: IpcResponse =
            postcard::from_bytes(&resp_bytes).expect("deserialize response");
        assert_eq!(resp, decoded_resp);
    }
}
