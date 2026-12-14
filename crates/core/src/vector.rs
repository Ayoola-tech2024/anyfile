use crate::protocol::SearchHit;
use crate::{AnyfileError, Result};
use instant_distance::{Builder, HnswMap, Point, Search};
use memmap2::Mmap;
use rkyv::{Archive, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

#[derive(Archive, RkyvSerialize, RkyvDeserialize, Debug, Clone)]
pub struct VectorRecord {
    pub path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub chunk_index: u32,
    pub vector: Vec<f32>,
}

#[derive(Archive, RkyvSerialize, RkyvDeserialize, Debug, Clone, Default)]
pub struct VectorSlab {
    pub dim: u32,
    pub records: Vec<VectorRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EmbeddingPoint(Vec<f32>);

impl Point for EmbeddingPoint {
    fn distance(&self, other: &Self) -> f32 {
        // Cosine distance for L2-normalized vectors: 1.0 - dot(a, b).
        let dot: f32 = self.0.iter().zip(other.0.iter()).map(|(a, b)| a * b).sum();
        (1.0 - dot).max(0.0)
    }
}

struct LoadedVectorState {
    mmap: Option<Mmap>,
    hnsw: Option<HnswMap<EmbeddingPoint, u32>>,
    num_chunks: u64,
}

/// Disk-backed vector store using `rkyv` + `memmap2` for zero-copy record access
/// and `instant-distance` (serialized with `postcard`) for HNSW nearest-neighbor search.
pub struct VectorStore {
    slab_path: PathBuf,
    hnsw_path: PathBuf,
    state: RwLock<LoadedVectorState>,
}

impl VectorStore {
    pub fn open_or_create(index_dir: &Path) -> Result<Self> {
        let vec_dir = index_dir.join("vectors");
        std::fs::create_dir_all(&vec_dir)?;
        let slab_path = vec_dir.join("vectors.rkyv");
        let hnsw_path = vec_dir.join("hnsw.bin");

        let state = Self::load_state(&slab_path, &hnsw_path)?;
        Ok(Self {
            slab_path,
            hnsw_path,
            state: RwLock::new(state),
        })
    }

    pub fn chunk_count(&self) -> u64 {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .num_chunks
    }

    /// Replaces all chunk embeddings for `path` and persists the updated `rkyv` slab + HNSW graph.
    pub fn upsert_document(
        &self,
        path: &Path,
        filename: &str,
        size_bytes: u64,
        modified_unix: u64,
        vectors: Vec<Vec<f32>>,
    ) -> Result<()> {
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        let mut slab = self.read_slab_from_mmap(guard.mmap.as_ref())?;

        let path_str = path.to_string_lossy().into_owned();
        slab.records.retain(|r| r.path != path_str);

        if let Some(first) = vectors.first() {
            slab.dim = first.len() as u32;
        }
        for (idx, vec) in vectors.into_iter().enumerate() {
            slab.records.push(VectorRecord {
                path: path_str.clone(),
                filename: filename.to_string(),
                size_bytes,
                modified_unix,
                chunk_index: idx as u32,
                vector: normalize_l2(&vec),
            });
        }

        self.persist_and_reload(&mut guard, &slab)
    }

    /// Removes all chunk embeddings belonging to `path`.
    pub fn remove_document(&self, path: &Path) -> Result<()> {
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        let mut slab = self.read_slab_from_mmap(guard.mmap.as_ref())?;
        let path_str = path.to_string_lossy();
        let before = slab.records.len();
        slab.records.retain(|r| r.path != path_str);
        if slab.records.len() == before {
            return Ok(());
        }
        self.persist_and_reload(&mut guard, &slab)
    }

    /// Searches the memory-mapped HNSW index and returns file-level hits deduplicated by path.
    pub fn search(&self, query_embedding: &[f32], limit: usize) -> Result<Vec<SearchHit>> {
        if limit == 0 || query_embedding.is_empty() {
            return Ok(Vec::new());
        }

        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        let (Some(mmap), Some(hnsw)) = (guard.mmap.as_ref(), guard.hnsw.as_ref()) else {
            return Ok(Vec::new());
        };

        let archived = rkyv::access::<ArchivedVectorSlab, rkyv::rancor::Error>(mmap)
            .map_err(|e| AnyfileError::Vector(e.to_string()))?;

        let query_point = EmbeddingPoint(normalize_l2(query_embedding));
        let mut search = Search::default();
        let mut best_by_path: HashMap<String, SearchHit> = HashMap::new();

        // Over-fetch chunks slightly so multiple chunks from one file still yield `limit` unique files.
        let chunk_limit = limit.saturating_mul(4).max(limit);
        for item in hnsw.search(&query_point, &mut search).take(chunk_limit) {
            let idx = *item.value as usize;
            let Some(rec) = archived.records.get(idx) else {
                continue;
            };
            let similarity = (1.0 - item.distance).max(0.0);
            let path_str = rec.path.as_str().to_string();

            best_by_path
                .entry(path_str.clone())
                .and_modify(|existing| {
                    if similarity > existing.score {
                        existing.score = similarity;
                    }
                })
                .or_insert_with(|| SearchHit {
                    path: PathBuf::from(&path_str),
                    filename: rec.filename.as_str().to_string(),
                    size_bytes: rec.size_bytes.into(),
                    modified_unix: rec.modified_unix.into(),
                    score: similarity,
                    offline: false,
                });
        }

        let mut hits: Vec<SearchHit> = best_by_path.into_values().collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit);
        Ok(hits)
    }

    fn load_state(slab_path: &Path, hnsw_path: &Path) -> Result<LoadedVectorState> {
        if !slab_path.exists() || !hnsw_path.exists() {
            return Ok(LoadedVectorState {
                mmap: None,
                hnsw: None,
                num_chunks: 0,
            });
        }

        let file = File::open(slab_path)?;
        if file.metadata()?.len() == 0 {
            return Ok(LoadedVectorState {
                mmap: None,
                hnsw: None,
                num_chunks: 0,
            });
        }

        // SAFETY: `vectors.rkyv` is only replaced atomically via write-then-rename under our RwLock.
        let mmap = unsafe { Mmap::map(&file)? };
        let archived = rkyv::access::<ArchivedVectorSlab, rkyv::rancor::Error>(&mmap)
            .map_err(|e| AnyfileError::Vector(e.to_string()))?;
        let num_chunks = archived.records.len() as u64;

        let hnsw_bytes = std::fs::read(hnsw_path)?;
        let hnsw: HnswMap<EmbeddingPoint, u32> = postcard::from_bytes(&hnsw_bytes)?;

        Ok(LoadedVectorState {
            mmap: Some(mmap),
            hnsw: Some(hnsw),
            num_chunks,
        })
    }

    fn read_slab_from_mmap(&self, mmap: Option<&Mmap>) -> Result<VectorSlab> {
        let Some(mmap) = mmap else {
            return Ok(VectorSlab::default());
        };
        let archived = rkyv::access::<ArchivedVectorSlab, rkyv::rancor::Error>(mmap)
            .map_err(|e| AnyfileError::Vector(e.to_string()))?;
        let slab = rkyv::deserialize::<VectorSlab, rkyv::rancor::Error>(archived)
            .map_err(|e| AnyfileError::Vector(e.to_string()))?;
        Ok(slab)
    }

    fn persist_and_reload(&self, guard: &mut LoadedVectorState, slab: &VectorSlab) -> Result<()> {
        if slab.records.is_empty() {
            guard.mmap = None;
            guard.hnsw = None;
            guard.num_chunks = 0;
            let _ = std::fs::remove_file(&self.slab_path);
            let _ = std::fs::remove_file(&self.hnsw_path);
            return Ok(());
        }

        let slab_bytes = rkyv::to_bytes::<rkyv::rancor::Error>(slab)
            .map_err(|e| AnyfileError::Vector(e.to_string()))?;
        let tmp_slab = self.slab_path.with_extension("rkyv.tmp");
        {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_slab)?;
            f.write_all(&slab_bytes)?;
            f.flush()?;
        }
        std::fs::rename(&tmp_slab, &self.slab_path)?;

        let points: Vec<EmbeddingPoint> = slab
            .records
            .iter()
            .map(|r| EmbeddingPoint(r.vector.clone()))
            .collect();
        let values: Vec<u32> = (0..slab.records.len() as u32).collect();
        let hnsw = Builder::default().build(points, values);
        let hnsw_bytes = postcard::to_allocvec(&hnsw)?;
        let tmp_hnsw = self.hnsw_path.with_extension("bin.tmp");
        {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_hnsw)?;
            f.write_all(&hnsw_bytes)?;
            f.flush()?;
        }
        std::fs::rename(&tmp_hnsw, &self.hnsw_path)?;

        // Drop old mmap before opening new one.
        guard.mmap = None;
        let file = File::open(&self.slab_path)?;
        // SAFETY: `vectors.rkyv` is immutable while mapped and replaced atomically under write lock.
        guard.mmap = Some(unsafe { Mmap::map(&file)? });
        guard.hnsw = Some(hnsw);
        guard.num_chunks = slab.records.len() as u64;

        Ok(())
    }
}

pub fn normalize_l2(v: &[f32]) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm <= f32::EPSILON {
        return v.to_vec();
    }
    v.iter().map(|x| x / norm).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn persists_with_rkyv_mmap_and_searches_hnsw() {
        let base = std::env::temp_dir().join(format!("anyfile_vec_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        {
            let store = VectorStore::open_or_create(&base).unwrap();
            store
                .upsert_document(
                    Path::new("/docs/invoice.pdf"),
                    "invoice.pdf",
                    1024,
                    100,
                    vec![vec![1.0, 0.0, 0.0], vec![0.9, 0.1, 0.0]],
                )
                .unwrap();
            store
                .upsert_document(
                    Path::new("/docs/recipe.md"),
                    "recipe.md",
                    512,
                    200,
                    vec![vec![0.0, 1.0, 0.0]],
                )
                .unwrap();
            assert_eq!(store.chunk_count(), 3);
        }

        // Reopen from disk via memmap2 + rkyv + postcard HNSW.
        let reopened = VectorStore::open_or_create(&base).unwrap();
        assert_eq!(reopened.chunk_count(), 3);

        let hits = reopened.search(&[0.95, 0.05, 0.0], 5).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].filename, "invoice.pdf");

        reopened
            .remove_document(Path::new("/docs/invoice.pdf"))
            .unwrap();
        assert_eq!(reopened.chunk_count(), 1);

        let _ = fs::remove_dir_all(&base);
    }
}
