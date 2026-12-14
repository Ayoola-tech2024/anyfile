use anyfile_core::ipc::ListenerExt;
use anyfile_core::{
    bind_ipc, read_frame, write_frame, AnyfileConfig, IpcRequest, IpcResponse, LexicalIndex,
    DEFAULT_IPC_NAME,
};
use anyhow::Result;
use clap::Parser;
use crossbeam_channel::{unbounded, Sender};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(
    name = "anyfile-daemon",
    version,
    about = "Anyfile background indexing daemon"
)]
struct DaemonArgs {
    /// Override the index storage directory
    #[arg(long)]
    index_dir: Option<PathBuf>,

    /// Directories to watch for real-time content updates
    #[arg(long = "watch")]
    watch_dirs: Vec<PathBuf>,

    /// Local IPC socket/pipe name
    #[arg(long, default_value = DEFAULT_IPC_NAME)]
    socket: String,
}

#[derive(Debug)]
enum WatchJob {
    Upsert(PathBuf),
    Remove(PathBuf),
}

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let args = DaemonArgs::parse();

    let mut config = AnyfileConfig::default();
    if let Some(dir) = args.index_dir {
        config.index_dir = dir;
    }
    if !args.watch_dirs.is_empty() {
        config.content_roots = args.watch_dirs;
    }

    let index = Arc::new(LexicalIndex::open_or_create(&config.index_dir)?);
    let (job_tx, job_rx) = unbounded::<WatchJob>();

    // Worker thread: processes file changes with content extraction without blocking IPC.
    let worker_index = Arc::clone(&index);
    thread::spawn(move || {
        while let Ok(job) = job_rx.recv() {
            match job {
                WatchJob::Upsert(path) => {
                    if let Err(err) = worker_index.upsert_file(&path, "local", true) {
                        tracing::warn!(path = %path.display(), error = %err, "failed to upsert file");
                    }
                }
                WatchJob::Remove(path) => {
                    if let Err(err) = worker_index.remove_file(&path) {
                        tracing::warn!(path = %path.display(), error = %err, "failed to remove file");
                    }
                }
            }
        }
    });

    // Keep watcher alive for the lifetime of the daemon.
    let _watcher = start_watchers(&config.content_roots, &config.ignored_dirs, job_tx)?;

    let listener = bind_ipc(&args.socket)?;
    tracing::info!(
        socket = %args.socket,
        index_dir = %config.index_dir.display(),
        roots = config.content_roots.len(),
        "anyfile-daemon listening"
    );

    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!(error = %err, "IPC accept error");
                continue;
            }
        };

        let req: IpcRequest = match read_frame(&mut stream) {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!(error = %err, "IPC read error");
                continue;
            }
        };

        let resp = handle_ipc_request(&index, &config.ignored_dirs, req);
        if let Err(err) = write_frame(&mut stream, &resp) {
            tracing::warn!(error = %err, "IPC write error");
        }
    }

    Ok(())
}

fn start_watchers(
    roots: &[PathBuf],
    ignored_dirs: &[String],
    tx: Sender<WatchJob>,
) -> Result<Option<notify::RecommendedWatcher>> {
    if roots.is_empty() {
        return Ok(None);
    }

    let ignored = ignored_dirs.to_vec();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let event = match res {
            Ok(ev) => ev,
            Err(err) => {
                tracing::warn!(error = %err, "file watcher error");
                return;
            }
        };

        for path in event.paths {
            if should_skip_path(&path, &ignored) {
                continue;
            }
            match event.kind {
                EventKind::Create(_) | EventKind::Modify(_) => {
                    if path.is_file() {
                        let _ = tx.send(WatchJob::Upsert(path));
                    }
                }
                EventKind::Remove(_) => {
                    let _ = tx.send(WatchJob::Remove(path));
                }
                _ => {}
            }
        }
    })?;

    for root in roots {
        if root.exists() {
            watcher.watch(root, RecursiveMode::Recursive)?;
            tracing::info!(root = %root.display(), "watching directory");
        }
    }

    Ok(Some(watcher))
}

fn should_skip_path(path: &Path, ignored_dirs: &[String]) -> bool {
    path.components().any(|comp| {
        if let Component::Normal(name) = comp {
            if let Some(s) = name.to_str() {
                return ignored_dirs.iter().any(|skip| skip == s);
            }
        }
        false
    })
}

fn handle_ipc_request(
    index: &LexicalIndex,
    ignored_dirs: &[String],
    req: IpcRequest,
) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::Status => match index.overview() {
            Ok(overview) => IpcResponse::Status {
                indexed_files: overview.indexed_files,
                indexed_chunks: 0,
                model_loaded: false,
            },
            Err(err) => IpcResponse::Error(err.to_string()),
        },
        IpcRequest::Search { query, limit, .. } => {
            let start = Instant::now();
            match index.search(&query, limit) {
                Ok(hits) => IpcResponse::SearchResults {
                    hits,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                },
                Err(err) => IpcResponse::Error(err.to_string()),
            }
        }
        IpcRequest::IndexPath { path } => match index.index_path(&path, ignored_dirs, "local") {
            Ok(_) => IpcResponse::Ack,
            Err(err) => IpcResponse::Error(err.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyfile_core::SearchMode;
    use std::fs;

    #[test]
    fn skips_ignored_directories() {
        let ignored = vec![".git".to_string(), "node_modules".to_string()];
        assert!(should_skip_path(
            Path::new("/repo/node_modules/pkg/index.js"),
            &ignored
        ));
        assert!(should_skip_path(Path::new("/repo/.git/HEAD"), &ignored));
        assert!(!should_skip_path(Path::new("/repo/src/main.rs"), &ignored));
    }

    #[test]
    fn handles_ipc_requests_against_lexical_index() {
        let base = std::env::temp_dir().join(format!("anyfile_daemon_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let docs = base.join("docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("roadmap.txt"), b"Pure Rust search engine").unwrap();

        let index = LexicalIndex::open_or_create(&base.join("idx")).unwrap();
        assert_eq!(
            handle_ipc_request(&index, &[], IpcRequest::Ping),
            IpcResponse::Pong
        );

        let ack = handle_ipc_request(&index, &[], IpcRequest::IndexPath { path: docs });
        assert_eq!(ack, IpcResponse::Ack);

        let resp = handle_ipc_request(
            &index,
            &[],
            IpcRequest::Search {
                query: "roadmap".to_string(),
                limit: 10,
                mode: SearchMode::Lexical,
            },
        );
        match resp {
            IpcResponse::SearchResults { hits, .. } => {
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].filename, "roadmap.txt");
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let _ = fs::remove_dir_all(&base);
    }
}
