use crate::vector::normalize_l2;
use crate::{AnyfileError, Result};
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config as BertConfig};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokenizers::Tokenizer;

pub trait TextEmbedder: Send + Sync {
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>>;
}

/// Pure-Rust BGE (`bge-small-en-v1.5`) embedder powered by Hugging Face `candle` on CPU.
pub struct CandleBgeEmbedder {
    model: BertModel,
    tokenizer: Tokenizer,
    device: Device,
}

impl CandleBgeEmbedder {
    /// Loads `config.json`, `tokenizer.json`, and `model.safetensors` from `model_dir`.
    /// Returns `Ok(None)` if the model files are not present on disk yet.
    pub fn try_load(model_dir: &Path) -> Result<Option<Self>> {
        let config_path = model_dir.join("config.json");
        let tokenizer_path = model_dir.join("tokenizer.json");
        let weights_path = model_dir.join("model.safetensors");

        if !config_path.exists() || !tokenizer_path.exists() || !weights_path.exists() {
            return Ok(None);
        }

        let config_bytes = std::fs::read(&config_path)?;
        let bert_config: BertConfig = serde_json::from_slice(&config_bytes)
            .map_err(|e| AnyfileError::Embed(format!("invalid bert config.json: {e}")))?;

        let tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| AnyfileError::Embed(format!("failed to load tokenizer.json: {e}")))?;

        let device = Device::Cpu;
        // SAFETY: `model.safetensors` is a static read-only weights file mapped for inference.
        let vb = unsafe {
            VarBuilder::from_mmaped_safetensors(&[weights_path], DType::F32, &device)
                .map_err(|e| AnyfileError::Embed(format!("failed to load safetensors: {e}")))?
        };
        let model = BertModel::load(vb, &bert_config)
            .map_err(|e| AnyfileError::Embed(format!("failed to build BertModel: {e}")))?;

        Ok(Some(Self {
            model,
            tokenizer,
            device,
        }))
    }
}

impl TextEmbedder for CandleBgeEmbedder {
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let mut results = Vec::with_capacity(texts.len());
        for &text in texts {
            let encoding = self
                .tokenizer
                .encode(text, true)
                .map_err(|e| AnyfileError::Embed(format!("tokenization failed: {e}")))?;

            let ids = encoding.get_ids();
            let max_len = ids.len().min(512);
            let ids = &ids[..max_len];
            let type_ids = &encoding.get_type_ids()[..max_len];
            let mask = &encoding.get_attention_mask()[..max_len];

            let input_ids = Tensor::new(ids, &self.device)
                .and_then(|t| t.unsqueeze(0))
                .map_err(|e| AnyfileError::Embed(e.to_string()))?;
            let token_type_ids = Tensor::new(type_ids, &self.device)
                .and_then(|t| t.unsqueeze(0))
                .map_err(|e| AnyfileError::Embed(e.to_string()))?;
            let attention_mask = Tensor::new(mask, &self.device)
                .and_then(|t| t.unsqueeze(0))
                .map_err(|e| AnyfileError::Embed(e.to_string()))?;

            let output = self
                .model
                .forward(&input_ids, &token_type_ids, Some(&attention_mask))
                .map_err(|e| AnyfileError::Embed(e.to_string()))?;

            // BGE models use normalized [CLS] token pooling (index 0).
            let cls = output
                .i((0, 0))
                .map_err(|e| AnyfileError::Embed(e.to_string()))?
                .to_vec1::<f32>()
                .map_err(|e| AnyfileError::Embed(e.to_string()))?;

            results.push(normalize_l2(&cls));
        }

        Ok(results)
    }
}

type EmbedderLoader = Box<dyn Fn() -> Result<Option<Arc<dyn TextEmbedder>>> + Send + Sync>;

struct ManagerInner {
    loaded: Option<Arc<dyn TextEmbedder>>,
    last_used: Option<Instant>,
}

/// Manages the AI embedding model with a lazy load-and-evict lifecycle:
/// loads on demand and drops weights after `evict_after` of inactivity so idle RAM returns to baseline.
pub struct ModelManager {
    loader: EmbedderLoader,
    evict_after: Duration,
    inner: Mutex<ManagerInner>,
}

impl ModelManager {
    pub fn for_model_dir(model_dir: PathBuf, evict_after: Duration) -> Self {
        Self::with_loader(
            Box::new(move || {
                Ok(CandleBgeEmbedder::try_load(&model_dir)?
                    .map(|m| Arc::new(m) as Arc<dyn TextEmbedder>))
            }),
            evict_after,
        )
    }

    pub fn with_loader(loader: EmbedderLoader, evict_after: Duration) -> Self {
        Self {
            loader,
            evict_after,
            inner: Mutex::new(ManagerInner {
                loaded: None,
                last_used: None,
            }),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .loaded
            .is_some()
    }

    pub fn embed(&self, texts: &[&str]) -> Result<Option<Vec<Vec<f32>>>> {
        let embedder = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.loaded.is_none() {
                guard.loaded = (self.loader)()?;
            }
            guard.last_used = Some(Instant::now());
            guard.loaded.clone()
        };

        let Some(embedder) = embedder else {
            return Ok(None);
        };

        let vectors = embedder.embed(texts)?;
        Ok(Some(vectors))
    }

    /// Drops the loaded model from memory if `evict_after` has elapsed since last use.
    pub fn evict_if_idle(&self) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.loaded.is_some() {
            if let Some(last) = guard.last_used {
                if last.elapsed() >= self.evict_after {
                    guard.loaded = None;
                    guard.last_used = None;
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    struct DummyEmbedder;
    impl TextEmbedder for DummyEmbedder {
        fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
            Ok(texts.iter().map(|_| vec![1.0, 0.0, 0.0]).collect())
        }
    }

    #[test]
    fn loads_on_demand_and_evicts_after_idle_window() {
        let manager = ModelManager::with_loader(
            Box::new(|| Ok(Some(Arc::new(DummyEmbedder)))),
            Duration::from_millis(40),
        );

        assert!(!manager.is_loaded());
        let vecs = manager.embed(&["hello world"]).unwrap().unwrap();
        assert_eq!(vecs.len(), 1);
        assert!(manager.is_loaded());

        // Still warm immediately after use.
        assert!(!manager.evict_if_idle());
        assert!(manager.is_loaded());

        // Evicted after idle window elapses.
        thread::sleep(Duration::from_millis(60));
        assert!(manager.evict_if_idle());
        assert!(!manager.is_loaded());
    }
}
