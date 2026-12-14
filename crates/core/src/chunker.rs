/// Default target chunk size in bytes (~300-400 tokens for English text).
pub const DEFAULT_CHUNK_SIZE: usize = 1200;
/// Default overlap between consecutive chunks in bytes.
pub const DEFAULT_CHUNK_OVERLAP: usize = 200;

/// Splits `text` into overlapping UTF-8 chunks, preferring whitespace boundaries.
pub fn chunk_text(text: &str, max_bytes: usize, overlap_bytes: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || max_bytes == 0 {
        return Vec::new();
    }
    if trimmed.len() <= max_bytes {
        return vec![trimmed.to_string()];
    }

    let safe_overlap = overlap_bytes.min(max_bytes / 2);
    let mut chunks = Vec::new();
    let mut start = 0;

    while start < trimmed.len() {
        let raw_end = (start + max_bytes).min(trimmed.len());
        let mut end = floor_char_boundary(trimmed, raw_end);

        if end < trimmed.len() {
            if let Some(ws) = trimmed[start..end].rfind(char::is_whitespace) {
                if ws > max_bytes / 3 {
                    end = start + ws;
                }
            }
        }

        if end <= start {
            end = ceil_char_boundary(trimmed, (start + max_bytes).min(trimmed.len()));
        }

        let slice = trimmed[start..end].trim();
        if !slice.is_empty() {
            chunks.push(slice.to_string());
        }

        if end >= trimmed.len() {
            break;
        }

        let next_start = end.saturating_sub(safe_overlap);
        let aligned = ceil_char_boundary(trimmed, next_start);
        start = if aligned <= start { end } else { aligned };
    }

    chunks
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_text_with_overlap() {
        let text = "word ".repeat(400); // 2000 bytes
        let chunks = chunk_text(&text, 600, 100);
        assert!(chunks.len() >= 3);
        assert!(chunks.iter().all(|c| !c.is_empty() && c.len() <= 600));
    }

    #[test]
    fn handles_multibyte_utf8_safely() {
        let text = "₦1,500 invoice — ".repeat(100);
        let chunks = chunk_text(&text, 100, 20);
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|c| !c.is_empty()));
    }
}
