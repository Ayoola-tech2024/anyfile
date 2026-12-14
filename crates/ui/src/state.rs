use anyfile_core::SearchHit;
use std::time::{Duration, Instant};

pub const SEMANTIC_DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Default)]
pub struct SpotlightState {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub selected: usize,
    pub seq: u64,
    pub last_edit: Option<Instant>,
    pub semantic_dispatched: bool,
    pub elapsed_ms: u64,
    pub error_message: Option<String>,
}

impl SpotlightState {
    /// Updates the query string and returns `true` if a 0ms lexical search should be dispatched.
    pub fn on_query_changed(&mut self, new_query: String) -> bool {
        if new_query == self.query {
            return false;
        }
        self.query = new_query;
        self.seq = self.seq.wrapping_add(1);
        self.selected = 0;
        self.error_message = None;

        if self.query.trim().is_empty() {
            self.hits.clear();
            self.last_edit = None;
            self.semantic_dispatched = true;
            self.elapsed_ms = 0;
            return false;
        }

        self.last_edit = Some(Instant::now());
        self.semantic_dispatched = false;
        true
    }

    /// Returns `true` once after `debounce` has elapsed since the last keystroke.
    pub fn should_dispatch_semantic(&mut self, debounce: Duration) -> bool {
        if self.semantic_dispatched || self.query.trim().is_empty() {
            return false;
        }
        if let Some(last) = self.last_edit {
            if last.elapsed() >= debounce {
                self.semantic_dispatched = true;
                return true;
            }
        }
        false
    }

    pub fn apply_results(&mut self, seq: u64, hits: Vec<SearchHit>, elapsed_ms: u64) {
        if seq != self.seq {
            return;
        }
        self.hits = hits;
        self.elapsed_ms = elapsed_ms;
        if self.selected >= self.hits.len() {
            self.selected = 0;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.hits.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.hits.len() as isize;
        let next = (self.selected as isize + delta).rem_euclid(len);
        self.selected = next as usize;
    }

    pub fn selected_hit(&self) -> Option<&SearchHit> {
        self.hits.get(self.selected)
    }
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::thread;

    fn sample_hit(name: &str) -> SearchHit {
        SearchHit {
            path: PathBuf::from(format!("/docs/{name}")),
            filename: name.to_string(),
            size_bytes: 2048,
            modified_unix: 0,
            score: 1.0,
            offline: false,
        }
    }

    #[test]
    fn debounces_semantic_search_until_typing_pauses() {
        let mut state = SpotlightState::default();
        assert!(state.on_query_changed("invoice".to_string()));
        assert!(!state.should_dispatch_semantic(Duration::from_millis(30)));

        thread::sleep(Duration::from_millis(40));
        assert!(state.should_dispatch_semantic(Duration::from_millis(30)));
        // Does not fire twice for the same query.
        assert!(!state.should_dispatch_semantic(Duration::from_millis(30)));
    }

    #[test]
    fn wraps_selection_and_drops_stale_results() {
        let mut state = SpotlightState::default();
        state.on_query_changed("test".to_string());
        let seq = state.seq;
        state.apply_results(seq.wrapping_sub(1), vec![sample_hit("stale.txt")], 1);
        assert!(state.hits.is_empty());

        state.apply_results(seq, vec![sample_hit("a.txt"), sample_hit("b.txt")], 3);
        assert_eq!(state.selected_hit().unwrap().filename, "a.txt");
        state.move_selection(-1);
        assert_eq!(state.selected_hit().unwrap().filename, "b.txt");
        state.move_selection(1);
        assert_eq!(state.selected_hit().unwrap().filename, "a.txt");
    }

    #[test]
    fn formats_human_readable_sizes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(2 * 1024 * 1024), "2.0 MB");
    }
}
