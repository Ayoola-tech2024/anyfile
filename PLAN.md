# Anyfile — Phased Execution Plan

## Phase 0: Workspace & CI Foundation (Current)
**Goal:** Establish a compiling, tested, lint-clean 4-crate pure-Rust workspace with automated cloud CI.
- **Deliverables:**
  - `crates/core` (`anyfile-core`): Shared config, core error types, query AST/IPC message stubs, and unit tests.
  - `crates/daemon` (`anyfile-daemon`): Daemon binary entrypoint with config/lifecycle skeleton.
  - `crates/cli` (`anyfile`): `clap` CLI skeleton (`status`, `search`, `index`, `daemon`) with `--help` and version output.
  - `crates/ui` (`anyfile-ui`): Ephemeral UI binary entrypoint stub.
  - `PLAN.md` and green GitHub Actions CI (`cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`).
- **Exit Criteria:** All 4 workspace crates compile and pass `fmt`, `clippy`, and `test` in CI.

---

## Phase 1: Lexical & Filename Search (`crates/core` + `crates/cli`)
**Goal:** Deliver *Everything*-speed filename + metadata indexing and structured query parsing.
- **Deliverables:**
  - Directory crawler using `ignore::WalkBuilder` (plus Windows NTFS/USN journal interface).
  - Disk-backed `tantivy` schema and `mmap` indexer (`filename`, `path`, `ext`, `size`, `modified_at`, `volume_id`, `offline`).
  - Power-user query parser supporting `ext:`, `size:>`, `size:<`, `path:`, and `!` exclusions.
  - CLI commands `anyfile index <path>` and `anyfile search <query>` for headless benchmarking.
- **Exit Criteria:** Sub-10ms lexical queries over 100k+ indexed entries; full unit test coverage in `crates/core`.

---

## Phase 2: Content Extraction & Background Daemon (`crates/core` + `crates/daemon`)
**Goal:** Index inside files in the background with negligible idle RAM and offline external drive memory.
- **Deliverables:**
  - Pure-Rust document extractors: plain text/code/Markdown, `pdf-extract` (PDF), `zip` + `quick-xml` (`.docx`, `.xlsx`, `.pptx`, `.epub`), and printable UTF-8/UTF-16 fallback for legacy binaries.
  - `notify` file watcher scoped to user folders (`Documents`, `Desktop`, `Downloads`, code dirs), skipping `.git`, `node_modules`, `target`, `.venv`, `__pycache__`.
  - `interprocess` + `postcard` local IPC server/client (named pipes on Windows, Unix domain sockets on macOS/Linux).
  - Offline volume tracking (`offline: bool` retained when external drives unmount).
- **Exit Criteria:** Daemon idles under ~25 MB RAM, updates index on file save, and serves `anyfile` CLI queries over IPC.

---

## Phase 3: Local AI Semantic Search (`crates/core` + `crates/daemon`)
**Goal:** Search by meaning using 100% pure-Rust local embeddings without keeping the model in RAM.
- **Deliverables:**
  - Text chunker + `candle` (`bge-small-en-v1.5`) + `tokenizers` (`default-features = false`).
  - Disk-backed `instant-distance` HNSW graph (`postcard`) + `rkyv` + `memmap2` vector slabs.
  - **Load-and-Evict Worker:** Loads model on demand, stays warm for 60s after last query/batch, then drops from RAM.
  - Hybrid ranking using Reciprocal Rank Fusion (RRF) over `tantivy` + vector results.
- **Exit Criteria:** Natural-language queries match relevant documents by meaning; idle RAM returns to baseline after 60s.

---

## Phase 4: Ephemeral Spotlight UI (`crates/ui`)
**Goal:** Fast, keyboard-first floating search bar that consumes zero RAM when closed.
- **Deliverables:**
  - `eframe` (`egui` + `glow`) floating overlay + `global-hotkey` (`Alt+Space` / `Cmd+Space`).
  - 0ms lexical results on keystroke + 150ms debounced semantic RRF merge.
  - Keyboard actions (open file, reveal in folder, copy path, open in terminal) and `std::process::exit(0)` on `Esc` or focus loss.
- **Exit Criteria:** Instant launch, smooth typing, and 0 MB UI RAM when dismissed.

---

## Phase 5: Packaging & Lifetime Licensing
**Goal:** Ship standalone cross-platform binaries with a one-time lifetime license for Pro AI/content features.
- **Deliverables:**
  - GitHub Release builds (`.zip` / `.tar.gz` / installers) for Windows, macOS, and Linux.
  - Offline-verifiable license key check (Polar.sh / Lemon Squeezy) keeping filename search free and gating Pro features.
