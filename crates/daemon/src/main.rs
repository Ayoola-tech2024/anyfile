use anyfile_core::AnyfileConfig;
use anyhow::Result;

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let config = AnyfileConfig::default();
    tracing::info!(
        index_dir = %config.index_dir.display(),
        evict_secs = config.model_evict_after_secs,
        "anyfile-daemon initialized (Phase 0 stub)"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_default_config_loads() {
        let cfg = AnyfileConfig::default();
        assert_eq!(cfg.model_evict_after_secs, 60);
    }
}
