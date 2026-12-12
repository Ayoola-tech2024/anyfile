# AGENTS.md — Anyfile Architectural & Engineering Contract

## Project Goal
Build **Anyfile**, a pure-Rust, cross-platform (Windows, macOS, Linux) desktop search engine combining instant whole-drive filename lookup, full-text content search, and local AI semantic search while typically idling around 15–25 MB of RAM.

## Core Engineering Rules
1. **Pure Rust Stack Only:** Avoid crates that require CMake, `vcpkg`, LLVM/Clang headers, Python, Node/WebView, or external `.dll`/`.so` runtime libraries (do not use `ort`, `usearch`, `sqlite-vec`, `openssl-sys`, or `onig`). OS kernel ABI bindings (`windows-sys`, `libc`) are permitted.
2. **Low-RAM Memory Architecture (~15–25 MB Idle Target):**
   - Do not hold full file contents or full vector arrays in heap memory.
   - Keep lexical indexes (`tantivy`) and vector slabs (`rkyv` + `memmap2`) disk-backed and memory-mapped.
   - **Load-and-Evict AI Worker:** Load `candle` weights (`bge-small-en-v1.5`) on demand when indexing queued files or answering a semantic query. Keep the model warm in memory for ~60 seconds after the last query to prevent typing lag, then drop the struct so RAM returns to baseline.
   - **Ephemeral UI Process:** `crates/ui` (`anyfile-ui`) is a separate executable from `crates/daemon` (`anyfile-daemon`). It launches on global hotkey and calls `std::process::exit(0)` when `Esc` is pressed or focus is lost so GPU context memory is released immediately.
3. **Concurrency Model:** Prefer `std::thread` and `crossbeam-channel` over `tokio` unless required by a specific OS IPC binding.
4. **Two-Tier Indexing & Offline Volumes:**
   - **Tier 1 (Global Filenames + Offline Drive Memory):** Index filenames, paths, sizes, timestamps, and volume IDs across mounted drives (`ntfs` / USN journal on Windows; `ignore::WalkBuilder` on macOS/Linux). Retain entries for disconnected external drives with an `offline` flag rather than deleting them on unmount.
   - **Tier 2 (Deep Content + AI):** Default to user directories (`Documents`, `Desktop`, `Downloads`, and user-configured code folders). Skip `.git`, `node_modules`, `target`, `.venv`, `__pycache__`, Time Machine backups, and binary media files.
5. **Query Syntax & Hybrid Ranking:**
   - Support structured filters (`ext:`, `size:>`, `size:<`, `path:`, and `!` exclusion prefixes) parsed into `tantivy` queries.
   - Run lexical/filename matching immediately on every keystroke (0ms debounce).
   - After a ~150ms typing pause on natural-language queries, embed the query via `candle`, search the `instant-distance` HNSW graph, and merge results using Reciprocal Rank Fusion (RRF).

## Workspace Crates
- `crates/core` (`anyfile-core`): Pure library containing parsers, query syntax parser, `tantivy` indexer, `candle` embedder, and `memmap2` vector store. Must compile and pass `cargo test` headlessly.
- `crates/daemon` (`anyfile-daemon`): Background file watcher, indexing queue, 60s load-and-evict AI worker, and `interprocess` IPC server.
- `crates/cli` (`anyfile`): CLI client (`index`, `search`, `status`) communicating with `anyfile-daemon` over IPC.
- `crates/ui` (`anyfile-ui`): Lightweight `eframe` Spotlight-style search overlay communicating with `anyfile-daemon` over IPC.

## Required Checks Before Any PR
Every agent must verify:
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
