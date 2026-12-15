# Anyfile

**Anyfile** is a 100% pure-Rust, cross-platform (Windows, macOS, Linux) desktop search engine combining *Everything*-speed filename lookup, full-text content indexing, and local AI semantic search—built to idle around 15–25 MB of RAM.

## Architecture
- **`crates/core` (`anyfile-core`)**: Disk-backed `tantivy` (`mmap`) lexical index, pure-Rust document extractors (`.pdf`, `.docx`, `.xlsx`, `.pptx`, `.epub`, code/text, legacy string scraping), `candle` (`bge-small-en-v1.5`) embedder with 60s load-and-evict lifecycle, `rkyv` + `memmap2` + `instant-distance` HNSW vector store, RRF hybrid ranking, and offline Ed25519 license verification.
- **`crates/daemon` (`anyfile-daemon`)**: Background `notify` file watcher, `crossbeam-channel` indexing worker, 60s idle model evictor, and `interprocess` + `postcard` local IPC server.
- **`crates/cli` (`anyfile`)**: Command-line client (`index`, `search`, `status`, `activate`, `license`).
- **`crates/ui` (`anyfile-ui`)**: Ephemeral `eframe` Spotlight overlay (`--listen-hotkey` for `Alt+Space`), exiting cleanly on `Esc` so GPU memory is freed immediately.

## Query Syntax
- **Extensions:** `ext:pdf`
- **File size:** `size:>10mb`, `size:<500kb`, `size:>=1gb`, `size:100b`
- **Path filter:** `path:Downloads`
- **Exclusions:** `!node_modules`, `!ext:tmp`
- **Quoted phrases:** `"quarterly budget"`

## CLI Usage
```bash
# Start background daemon
anyfile-daemon --watch ~/Documents --watch ~/Downloads

# Index a directory
anyfile index ~/Documents

# Search (lexical + filters)
anyfile search "ext:pdf size:>100kb invoice"

# Activate lifetime Pro license offline
anyfile activate ANYFILE-...
```

## Cloud Releases
Push a version tag to build standalone binaries for Windows, macOS (arm64), and Linux via GitHub Actions:
```bash
git tag v0.1.0 && git push --tags
```
