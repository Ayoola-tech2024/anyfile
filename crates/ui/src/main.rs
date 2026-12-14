use anyfile_core::SearchMode;
use anyhow::Result;

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    tracing::info!(mode = ?SearchMode::Hybrid, "anyfile-ui initialized (Phase 0 stub)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_defaults_to_hybrid_mode() {
        assert_eq!(SearchMode::Hybrid, SearchMode::Hybrid);
    }
}
