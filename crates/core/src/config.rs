use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Core runtime configuration for Anyfile, designed around a <25 MB idle RAM budget.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnyfileConfig {
    /// Directory where disk-backed lexical and vector indexes are stored.
    pub index_dir: PathBuf,
    /// User directories enabled for deep content and semantic AI indexing.
    pub content_roots: Vec<PathBuf>,
    /// Directory names skipped during crawling and watching.
    pub ignored_dirs: Vec<String>,
    /// Seconds to keep the AI embedding model warm in RAM after the last query or batch.
    pub model_evict_after_secs: u64,
}

impl Default for AnyfileConfig {
    fn default() -> Self {
        Self {
            index_dir: PathBuf::from(".anyfile"),
            content_roots: Vec::new(),
            ignored_dirs: vec![
                ".git".to_string(),
                "node_modules".to_string(),
                "target".to_string(),
                ".venv".to_string(),
                "__pycache__".to_string(),
            ],
            model_evict_after_secs: 60,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_sets_safe_defaults() {
        let cfg = AnyfileConfig::default();
        assert_eq!(cfg.model_evict_after_secs, 60);
        assert!(cfg.ignored_dirs.contains(&"node_modules".to_string()));
        assert!(cfg.ignored_dirs.contains(&".git".to_string()));
        assert!(cfg.ignored_dirs.contains(&"target".to_string()));
    }
}
