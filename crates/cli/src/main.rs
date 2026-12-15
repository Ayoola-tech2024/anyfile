use anyfile_core::{
    activate_license, load_license_tier, send_ipc, AnyfileConfig, AnyfileError, IpcRequest,
    IpcResponse, LexicalIndex, SearchMode, DEFAULT_IPC_NAME, DEFAULT_PUBLIC_KEY,
};
use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(name = "anyfile", version, about = "Instant local & AI desktop search")]
struct Cli {
    /// Override the index storage directory (used in direct fallback mode)
    #[arg(long, global = true)]
    index_dir: Option<PathBuf>,

    /// Local IPC socket/pipe name for talking to anyfile-daemon
    #[arg(long, global = true, default_value = DEFAULT_IPC_NAME)]
    socket: String,

    /// Bypass the daemon and read/write the local index directly
    #[arg(long, global = true)]
    direct: bool,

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
    /// Show daemon and index status
    Status,
    /// Activate a lifetime Pro license key offline
    Activate { key: String },
    /// Show current license tier
    License,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut cfg = AnyfileConfig::default();
    if let Some(dir) = cli.index_dir {
        cfg.index_dir = dir;
    }

    match cli.command {
        Commands::Index { path, volume } => {
            if !cli.direct {
                match send_ipc(&cli.socket, &IpcRequest::IndexPath { path: path.clone() }) {
                    Ok(IpcResponse::Ack) => {
                        println!("Indexed {} via daemon", path.display());
                        return Ok(());
                    }
                    Ok(IpcResponse::Error(msg)) => bail!("daemon error: {msg}"),
                    Ok(_) => {}
                    Err(AnyfileError::DaemonUnavailable) => {}
                    Err(err) => return Err(err.into()),
                }
            }

            let index = LexicalIndex::open_or_create(&cfg.index_dir)?;
            let stats = index.index_path(&path, &cfg.ignored_dirs, &volume)?;
            println!(
                "Indexed {} files from {} in {} ms (direct)",
                stats.files_indexed,
                path.display(),
                stats.elapsed_ms
            );
        }
        Commands::Search { query, limit } => {
            if !cli.direct {
                match send_ipc(
                    &cli.socket,
                    &IpcRequest::Search {
                        query: query.clone(),
                        limit,
                        mode: SearchMode::Lexical,
                    },
                ) {
                    Ok(IpcResponse::SearchResults { hits, elapsed_ms }) => {
                        for hit in &hits {
                            let tag = if hit.offline { " [offline]" } else { "" };
                            println!("{:>10} B  {}{}", hit.size_bytes, hit.path.display(), tag);
                        }
                        println!("{} result(s) in {} ms (daemon)", hits.len(), elapsed_ms);
                        return Ok(());
                    }
                    Ok(IpcResponse::Error(msg)) => bail!("daemon error: {msg}"),
                    Ok(_) => {}
                    Err(AnyfileError::DaemonUnavailable) => {}
                    Err(err) => return Err(err.into()),
                }
            }

            let index = LexicalIndex::open_or_create(&cfg.index_dir)?;
            let start = Instant::now();
            let hits = index.search(&query, limit)?;
            let elapsed_ms = start.elapsed().as_millis();
            for hit in &hits {
                let tag = if hit.offline { " [offline]" } else { "" };
                println!("{:>10} B  {}{}", hit.size_bytes, hit.path.display(), tag);
            }
            println!("{} result(s) in {} ms (direct)", hits.len(), elapsed_ms);
        }
        Commands::Status => {
            if !cli.direct {
                match send_ipc(&cli.socket, &IpcRequest::Status) {
                    Ok(IpcResponse::Status {
                        indexed_files,
                        indexed_chunks,
                        model_loaded,
                    }) => {
                        println!(
                            "daemon=online indexed_files={} indexed_chunks={} model_loaded={}",
                            indexed_files, indexed_chunks, model_loaded
                        );
                        return Ok(());
                    }
                    Ok(IpcResponse::Error(msg)) => bail!("daemon error: {msg}"),
                    Ok(_) => {}
                    Err(AnyfileError::DaemonUnavailable) => {}
                    Err(err) => return Err(err.into()),
                }
            }

            let index = LexicalIndex::open_or_create(&cfg.index_dir)?;
            let overview = index.overview()?;
            println!(
                "daemon=offline indexed_files={} index_dir={} model_evict={}s",
                overview.indexed_files,
                cfg.index_dir.display(),
                cfg.model_evict_after_secs
            );
        }
        Commands::Activate { key } => {
            let payload = activate_license(&cfg.index_dir, &key, &DEFAULT_PUBLIC_KEY)?;
            println!(
                "Activated {:?} license for {}",
                payload.tier, payload.licensee_id
            );
        }
        Commands::License => {
            let tier = load_license_tier(&cfg.index_dir, &DEFAULT_PUBLIC_KEY);
            println!("license_tier={tier:?}");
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
