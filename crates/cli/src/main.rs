use anyfile_core::{AnyfileConfig, LexicalIndex};
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(name = "anyfile", version, about = "Instant local & AI desktop search")]
struct Cli {
    /// Override the index storage directory
    #[arg(long, global = true)]
    index_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Index a directory path
    Index {
        path: PathBuf,
        #[arg(long, default_value = "local")]
        volume: String,
    },
    /// Search indexed files by name, content, or filters
    Search {
        query: String,
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Show index status
    Status,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut cfg = AnyfileConfig::default();
    if let Some(dir) = cli.index_dir {
        cfg.index_dir = dir;
    }

    let index = LexicalIndex::open_or_create(&cfg.index_dir)?;

    match cli.command {
        Commands::Index { path, volume } => {
            let stats = index.index_path(&path, &cfg.ignored_dirs, &volume)?;
            println!(
                "Indexed {} files from {} in {} ms",
                stats.files_indexed,
                path.display(),
                stats.elapsed_ms
            );
        }
        Commands::Search { query, limit } => {
            let start = Instant::now();
            let hits = index.search(&query, limit)?;
            let elapsed_ms = start.elapsed().as_millis();
            for hit in &hits {
                println!("{:>10} B  {}", hit.size_bytes, hit.path.display());
            }
            println!("{} result(s) in {} ms", hits.len(), elapsed_ms);
        }
        Commands::Status => {
            let overview = index.overview()?;
            println!(
                "indexed_files={} index_dir={} model_evict={}s",
                overview.indexed_files,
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
