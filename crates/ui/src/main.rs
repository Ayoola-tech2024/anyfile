mod state;

use anyfile_core::{
    send_ipc, AnyfileConfig, AnyfileError, IpcRequest, IpcResponse, LexicalIndex, SearchHit,
    SearchMode, DEFAULT_IPC_NAME,
};
use anyhow::Result;
use clap::Parser;
use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager};
use state::{format_size, SpotlightState, SEMANTIC_DEBOUNCE};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(name = "anyfile-ui", version, about = "Anyfile ephemeral Spotlight UI")]
struct UiArgs {
    /// Override the index storage directory (direct fallback)
    #[arg(long)]
    index_dir: Option<PathBuf>,

    /// Local IPC socket/pipe name
    #[arg(long, default_value = DEFAULT_IPC_NAME)]
    socket: String,

    /// Stay in background listening for Alt+Space and spawn ephemeral UI windows
    #[arg(long)]
    listen_hotkey: bool,
}

struct SearchJob {
    seq: u64,
    query: String,
    mode: SearchMode,
}

struct SearchOutcome {
    seq: u64,
    hits: std::result::Result<(Vec<SearchHit>, u64), String>,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let args = UiArgs::parse();

    if args.listen_hotkey {
        return run_hotkey_launcher(&args);
    }

    run_spotlight_window(args)
}

fn run_hotkey_launcher(args: &UiArgs) -> Result<()> {
    let manager = GlobalHotKeyManager::new()?;
    let hotkey = HotKey::new(Some(Modifiers::ALT), Code::Space);
    manager.register(hotkey)?;
    tracing::info!("listening for Alt+Space global hotkey");

    let exe = std::env::current_exe()?;
    let receiver = GlobalHotKeyEvent::receiver();

    while let Ok(event) = receiver.recv() {
        if event.id == hotkey.id() {
            let mut cmd = Command::new(&exe);
            cmd.arg("--socket").arg(&args.socket);
            if let Some(dir) = &args.index_dir {
                cmd.arg("--index-dir").arg(dir);
            }
            if let Err(err) = cmd.spawn() {
                tracing::warn!(error = %err, "failed to spawn anyfile-ui");
            }
        }
    }

    Ok(())
}

fn run_spotlight_window(args: UiArgs) -> Result<()> {
    let mut cfg = AnyfileConfig::default();
    if let Some(dir) = args.index_dir {
        cfg.index_dir = dir;
    }

    let (job_tx, job_rx) = unbounded::<SearchJob>();
    let (res_tx, res_rx) = unbounded::<SearchOutcome>();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_always_on_top()
            .with_inner_size([680.0, 440.0])
            .with_resizable(false),
        ..Default::default()
    };

    let socket = args.socket;
    let index_dir = cfg.index_dir;

    eframe::run_native(
        "Anyfile",
        native_options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            spawn_search_worker(socket, index_dir, job_rx, res_tx, ctx);
            Ok(Box::new(AnyfileApp {
                state: SpotlightState::default(),
                job_tx,
                res_rx,
                focused_once: false,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;

    Ok(())
}

fn spawn_search_worker(
    socket: String,
    index_dir: PathBuf,
    job_rx: Receiver<SearchJob>,
    res_tx: Sender<SearchOutcome>,
    ctx: egui::Context,
) {
    let fallback_index = LexicalIndex::open_or_create(&index_dir).ok();

    thread::spawn(move || {
        while let Ok(mut job) = job_rx.recv() {
            // Coalesce queued jobs of the same mode if the user is typing fast.
            while let Ok(newer) = job_rx.try_recv() {
                job = newer;
            }

            let outcome = execute_search(&socket, fallback_index.as_ref(), &job);
            let _ = res_tx.send(SearchOutcome {
                seq: job.seq,
                hits: outcome,
            });
            ctx.request_repaint();
        }
    });
}

fn execute_search(
    socket: &str,
    fallback: Option<&LexicalIndex>,
    job: &SearchJob,
) -> std::result::Result<(Vec<SearchHit>, u64), String> {
    let req = IpcRequest::Search {
        query: job.query.clone(),
        limit: 25,
        mode: job.mode,
    };

    match send_ipc(socket, &req) {
        Ok(IpcResponse::SearchResults { hits, elapsed_ms }) => Ok((hits, elapsed_ms)),
        Ok(IpcResponse::Error(msg)) => Err(msg),
        Ok(_) => Ok((Vec::new(), 0)),
        Err(AnyfileError::DaemonUnavailable) => {
            let Some(index) = fallback else {
                return Err("Daemon offline and local index unavailable".to_string());
            };
            let start = Instant::now();
            let hits = index.search(&job.query, 25).map_err(|e| e.to_string())?;
            Ok((hits, start.elapsed().as_millis() as u64))
        }
        Err(err) => Err(err.to_string()),
    }
}

struct AnyfileApp {
    state: SpotlightState,
    job_tx: Sender<SearchJob>,
    res_rx: Receiver<SearchOutcome>,
    focused_once: bool,
}

impl eframe::App for AnyfileApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Drain completed search outcomes from the worker thread.
        while let Ok(outcome) = self.res_rx.try_recv() {
            match outcome.hits {
                Ok((hits, elapsed_ms)) => {
                    self.state.apply_results(outcome.seq, hits, elapsed_ms);
                }
                Err(msg) => {
                    if outcome.seq == self.state.seq {
                        self.state.error_message = Some(msg);
                    }
                }
            }
        }

        // Ephemeral exit on Esc so GPU context RAM is freed immediately.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            std::process::exit(0);
        }

        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            self.state.move_selection(1);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.state.move_selection(-1);
        }

        let enter_pressed = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let ctrl_held = ctx.input(|i| i.modifiers.ctrl || i.modifiers.mac_cmd);
        if enter_pressed {
            if let Some(hit) = self.state.selected_hit() {
                if ctrl_held {
                    if let Some(parent) = hit.path.parent() {
                        open_with_os(parent);
                    }
                } else {
                    open_with_os(&hit.path);
                }
                std::process::exit(0);
            }
        }

        // 150ms debounced hybrid semantic search after typing pauses.
        if self.state.should_dispatch_semantic(SEMANTIC_DEBOUNCE) {
            let _ = self.job_tx.send(SearchJob {
                seq: self.state.seq,
                query: self.state.query.clone(),
                mode: SearchMode::Hybrid,
            });
        } else if !self.state.semantic_dispatched && !self.state.query.trim().is_empty() {
            ctx.request_repaint_after(SEMANTIC_DEBOUNCE);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            let mut query_buf = self.state.query.clone();
            let input_resp = ui.add_sized(
                [ui.available_width(), 38.0],
                egui::TextEdit::singleline(&mut query_buf)
                    .hint_text("Search files, contents, or ask by meaning (ext:pdf size:>1mb)...")
                    .font(egui::TextStyle::Heading),
            );

            if !self.focused_once {
                input_resp.request_focus();
                self.focused_once = true;
            }

            if input_resp.changed() && self.state.on_query_changed(query_buf) {
                let _ = self.job_tx.send(SearchJob {
                    seq: self.state.seq,
                    query: self.state.query.clone(),
                    mode: SearchMode::Lexical,
                });
            }

            ui.separator();

            if let Some(err) = &self.state.error_message {
                ui.colored_label(egui::Color32::LIGHT_RED, err);
            }

            let mut clicked_path: Option<PathBuf> = None;
            egui::ScrollArea::vertical()
                .max_height(330.0)
                .show(ui, |ui| {
                    for (idx, hit) in self.state.hits.iter().enumerate() {
                        let is_selected = idx == self.state.selected;
                        let badge = if hit.offline { " [offline]" } else { "" };
                        let label = format!(
                            "{}{}  ({})",
                            hit.filename,
                            badge,
                            format_size(hit.size_bytes)
                        );
                        let resp = ui.selectable_label(is_selected, label);
                        ui.label(
                            egui::RichText::new(hit.path.display().to_string())
                                .small()
                                .weak(),
                        );
                        if resp.clicked() {
                            clicked_path = Some(hit.path.clone());
                        }
                        ui.add_space(4.0);
                    }
                });

            if let Some(path) = clicked_path {
                open_with_os(&path);
                std::process::exit(0);
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} results ({} ms)  |  Enter: Open  |  Ctrl+Enter: Folder  |  Esc: Close",
                            self.state.hits.len(),
                            self.state.elapsed_ms
                        ))
                        .small()
                        .weak(),
                    );
                });
            });
        });
    }
}

fn open_with_os(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(path).spawn();

    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(path).spawn();

    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn verify_ui_cli_definition() {
        UiArgs::command().debug_assert();
    }
}
