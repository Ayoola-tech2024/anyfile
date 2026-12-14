use crate::protocol::SearchHit;
use std::collections::HashMap;
use std::path::PathBuf;

/// Default Reciprocal Rank Fusion smoothing constant.
pub const DEFAULT_RRF_K: f32 = 60.0;

/// Merges lexical and semantic search hits using Reciprocal Rank Fusion (RRF),
/// deduplicating by file path and sorting by descending fused score.
pub fn rrf_merge(
    lexical_hits: &[SearchHit],
    semantic_hits: &[SearchHit],
    k: f32,
    limit: usize,
) -> Vec<SearchHit> {
    if limit == 0 {
        return Vec::new();
    }

    let mut fused: HashMap<PathBuf, (f32, SearchHit)> = HashMap::new();

    for (rank, hit) in lexical_hits.iter().enumerate() {
        let rrf_score = 1.0 / (k + (rank as f32) + 1.0);
        fused
            .entry(hit.path.clone())
            .and_modify(|(score, _)| *score += rrf_score)
            .or_insert_with(|| (rrf_score, hit.clone()));
    }

    for (rank, hit) in semantic_hits.iter().enumerate() {
        let rrf_score = 1.0 / (k + (rank as f32) + 1.0);
        fused
            .entry(hit.path.clone())
            .and_modify(|(score, _)| *score += rrf_score)
            .or_insert_with(|| (rrf_score, hit.clone()));
    }

    let mut merged: Vec<SearchHit> = fused
        .into_values()
        .map(|(score, mut hit)| {
            hit.score = score;
            hit
        })
        .collect();

    merged.sort_by(|a, b| b.score.total_cmp(&a.score));
    merged.truncate(limit);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(path: &str, score: f32) -> SearchHit {
        SearchHit {
            path: PathBuf::from(path),
            filename: path.rsplit('/').next().unwrap_or(path).to_string(),
            size_bytes: 100,
            modified_unix: 0,
            score,
            offline: false,
        }
    }

    #[test]
    fn boosts_documents_appearing_in_both_lists() {
        let lexical = vec![hit("/a.pdf", 10.0), hit("/b.pdf", 8.0)];
        let semantic = vec![hit("/c.pdf", 0.9), hit("/b.pdf", 0.85)];

        let merged = rrf_merge(&lexical, &semantic, DEFAULT_RRF_K, 10);
        assert_eq!(merged.len(), 3);
        // /b.pdf appears in both lists, so it should outrank /a.pdf and /c.pdf.
        assert_eq!(merged[0].path, PathBuf::from("/b.pdf"));
    }
}
