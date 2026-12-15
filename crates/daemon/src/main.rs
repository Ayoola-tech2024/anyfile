use anyfile_core::ipc::ListenerExt;
use anyfile_core::{
    bind_ipc, chunk_text, extract_text, load_license_tier, read_frame, rrf_merge, write_frame,
    AnyfileConfig, IpcRequest, IpcResponse, LexicalIndex, LicenseTier, ModelManager, SearchMode,
    VectorStore, DEFAULT_CHUNK_OVERLAP, DEFAULT_CHUNK_SIZE, DEFAULT_IPC_NAME, DEFAULT_PUBLIC_KEY,
    DEFAULT_RRF_K,
};
use anyhow::Result;
use clap::Parser;
use crossbeam_channel::{unbounded, Sender};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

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

struct DaemonState {
    lexical: LexicalIndex,
    vectors: VectorStore,
    models: ModelManager,
    ignored_dirs: Vec<String>,
    license_tier: LicenseTier,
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

    let model_dir = config.index_dir.join("models").join("bge-small-en-v1.5");
    let license_tier = load_license_tier(&config.index_dir, &DEFAULT_PUBLIC_KEY);
    let state = Arc::new(DaemonState {
        lexical: LexicalIndex::open_or_create(&config.index_dir)?,
        vectors: VectorStore::open_or_create(&config.index_dir)?,
        models: ModelManager::for_model_dir(
            model_dir,
            Duration::from_secs(config.model_evict_after_secs),
        ),
        ignored_dirs: config.ignored_dirs.clone(),
        license_tier,
    });

    let (job_tx, job_rx) = unbounded::<WatchJob>();

    // Worker thread: processes file changes with content extraction & AI embeddings.
    let worker_state = Arc::clone(&state);
    thread::spawn(move || {
        while let Ok(job) = job_rx.recv() {
            match job {
                WatchJob::Upsert(path) => {
                    if let Err(err) = index_file_with_ai(&worker_state, &path) {
                        tracing::warn!(path = %path.display(), error = %err, "failed to index file");
                    }
                }
                WatchJob::Remove(path) => {
                    if let Err(err) = worker_state.lexical.remove_file(&path) {
                        tracing::warn!(path = %path.display(), error = %err, "failed to remove lexical entry");
                    }
                    if let Err(err) = worker_state.vectors.remove_document(&path) {
                        tracing::warn!(path = %path.display(), error = %err, "failed to remove vector entry");
                    }
                }
            }
        }
    });

    // Eviction thread: drops AI weights from RAM after the 60s idle warm window.
    let evict_state = Arc::clone(&state);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(5));
        if evict_state.models.evict_if_idle() {
            tracing::info!("evicted AI embedding model from RAM after idle window");
        }
    });

    // Initial background crawl of watched folders so existing files are searchable immediately.
    if !config.content_roots.is_empty() {
        let init_state = Arc::clone(&state);
        let init_roots = config.content_roots.clone();
        thread::spawn(move || {
            for root in init_roots {
                if root.exists() {
                    match init_state
                        .lexical
                        .index_path(&root, &init_state.ignored_dirs, "local")
                    {
                        Ok(stats) => {
                            tracing::info!(
                                root = %root.display(),
                                files = stats.files_indexed,
                                elapsed_ms = stats.elapsed_ms,
                                "initial crawl complete"
                            );
                        }
                        Err(err) => {
                            tracing::warn!(root = %root.display(), error = %err, "initial crawl failed");
                        }
                    }
                }
            }
        });
    }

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

        let resp = handle_ipc_request(&state, req);
        if let Err(err) = write_frame(&mut stream, &resp) {
            tracing::warn!(error = %err, "IPC write error");
        }
    }

    Ok(())
}

fn index_file_with_ai(state: &DaemonState, path: &Path) -> Result<()> {
    state.lexical.upsert_file(path, "local", true)?;

    let Some(text) = extract_text(path) else {
        return Ok(());
    };
    let chunks = chunk_text(&text, DEFAULT_CHUNK_SIZE, DEFAULT_CHUNK_OVERLAP);
    if chunks.is_empty() {
        return Ok(());
    }
    let chunk_refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
    let Some(vectors) = state.models.embed(&chunk_refs)? else {
        return Ok(());
    };

    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let meta = std::fs::metadata(path)?;
    let modified_unix = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    state
        .vectors
        .upsert_document(path, filename, meta.len(), modified_unix, vectors)?;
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

fn handle_ipc_request(state: &DaemonState, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::Status => match state.lexical.overview() {
            Ok(overview) => IpcResponse::Status {
                indexed_files: overview.indexed_files,
                indexed_chunks: state.vectors.chunk_count(),
                model_loaded: state.models.is_loaded(),
            },
            Err(err) => IpcResponse::Error(err.to_string()),
        },
        IpcRequest::Search { query, limit, mode } => {
            let start = Instant::now();
            let lexical_hits = match state.lexical.search(&query, limit) {
                Ok(h) => h,
                Err(err) => return IpcResponse::Error(err.to_string()),
            };

            let hits = if mode == SearchMode::Hybrid
                && state.license_tier == LicenseTier::ProLifetime
                && state.vectors.chunk_count() > 0
            {
                match state.models.embed(&[query.as_str()]) {
                    Ok(Some(mut qvecs)) if !qvecs.is_empty() => {
                        let qvec = qvecs.remove(0);
                        match state.vectors.search(&qvec, limit) {
                            Ok(semantic_hits) => {
                                rrf_merge(&lexical_hits, &semantic_hits, DEFAULT_RRF_K, limit)
                            }
                            Err(_) => lexical_hits,
                        }
                    }
                    _ => lexical_hits,
                }
            } else {
                lexical_hits
            };

            IpcResponse::SearchResults {
                hits,
                elapsed_ms: start.elapsed().as_millis() as u64,
            }
        }
        IpcRequest::IndexPath { path } => {
            match state
                .lexical
                .index_path(&path, &state.ignored_dirs, "local")
            {
                Ok(_) => IpcResponse::Ack,
                Err(err) => IpcResponse::Error(err.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyfile_core::TextEmbedder;
    use std::fs;

    struct KeywordTestEmbedder;
    impl TextEmbedder for KeywordTestEmbedder {
        fn embed(&self, texts: &[&str]) -> anyfile_core::Result<Vec<Vec<f32>>> {
            Ok(texts
                .iter()
                .map(|t| {
                    let lower = t.to_ascii_lowercase();
                    if lower.contains("receipt") || lower.contains("invoice") {
                        vec![1.0, 0.0]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect())
        }
    }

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
    fn handles_hybrid_search_with_vector_store_and_rrf() {
        let base = std::env::temp_dir().join(format!("anyfile_daemon_ai_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let docs = base.join("docs");
        fs::create_dir_all(&docs).unwrap();
        let file_path = docs.join("october_bill.txt");
        fs::write(&file_path, b"Monthly utility receipt for Lagos office").unwrap();

        let idx_dir = base.join("idx");
        let state = DaemonState {
            lexical: LexicalIndex::open_or_create(&idx_dir).unwrap(),
            vectors: VectorStore::open_or_create(&idx_dir).unwrap(),
            models: ModelManager::with_loader(
                Box::new(|| Ok(Some(Arc::new(KeywordTestEmbedder)))),
                Duration::from_secs(60),
            ),
            ignored_dirs: Vec::new(),
            license_tier: LicenseTier::ProLifetime,
        };

        index_file_with_ai(&state, &file_path).unwrap();

        // Semantic query ("invoice") doesn't appear literally in "october_bill.txt",
        // but vector similarity finds it via Hybrid search.
        let resp = handle_ipc_request(
            &state,
            IpcRequest::Search {
                query: "invoice".to_string(),
                limit: 5,
                mode: SearchMode::Hybrid,
            },
        );
        match resp {
            IpcResponse::SearchResults { hits, .. } => {
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].filename, "october_bill.txt");
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let _ = fs::remove_dir_all(&base);
    }
}
