use anyfile_core::AnyfileConfig;
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "anyfile", version, about = "Instant local & AI desktop search")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Index a directory path
    Index { path: PathBuf },
    /// Search indexed files by name, content, or meaning
    Search { query: String },
    /// Show daemon and index status
    Status,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = AnyfileConfig::default();

    match cli.command {
        Commands::Index { path } => {
            println!(
                "anyfile index queued for {} (index_dir: {}) [Phase 0 stub]",
                path.display(),
                cfg.index_dir.display()
            );
        }
        Commands::Search { query } => {
            println!("anyfile search for \"{query}\" [Phase 0 stub]");
        }
        Commands::Status => {
            println!(
                "anyfile status: index_dir={}, model_evict={}s [Phase 0 stub]",
                cfg.index_dir.display(),
                cfg.model_evict_after_secs
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn verify_cli_definition() {
        Cli::command().debug_assert();
    }
}
