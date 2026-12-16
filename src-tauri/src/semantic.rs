//! Meaning-based knowledge search: a small local embedding model
//! (intfloat/multilingual-e5-small, 8-bit ONNX build, 118 MB, CPU) turns each
//! knowledge section and each question into a vector; close vectors mean close
//! meaning, so "is the vulnerable function actually called?" finds "Reachability",
//! and so does "la fonction vulnérable est-elle vraiment appelée ?".
//! Section vectors are cached on disk, keyed by the section's text.
//!
//! The English-only BAAI/bge-small-en-v1.5 (before 0.1.21) still loads, for comparing
//! the two in tests: which one it is is read from the vocabulary size.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use tokenizers::{PaddingParams, PaddingStrategy, Tokenizer, TruncationParams};

/// Tokens embedded per section (the start of it: heading, titles, first paragraphs).
const MAX_TOKENS: usize = 256;
/// Texts per model run. 8, not 16: the model engine keeps working memory at the size of its
/// largest run until the model is freed, and indexing is the only place batches are full.
const BATCH: usize = 8;
/// bge-v1.5 wants this before short queries (not before passages).
const BGE_QUERY_PREFIX: &str = "Represent this sentence for searching relevant passages: ";
pub const DIMS: usize = 384;
const CACHE_FILE: &str = "embeddings.bin";
/// 02: multilingual-e5-small vectors (01, bge's, are rebuilt).
const CACHE_MAGIC: &[u8; 8] = b"APTEMB02";

/// Which model is loaded: they pool and prefix differently.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flavor {
    /// multilingual-e5: "query: " / "passage: " prefixes, mean pooling.
    E5,
    /// bge-small-en-v1.5: an instruction before queries only, CLS pooling.
    Bge,
}

/// How the network runs: candle on safetensors weights (bge, full-precision e5), or
/// ONNX Runtime on an .onnx file (the 8-bit multilingual-e5, 118 MB).
enum Backend {
    Candle { model: BertModel, device: Device },
    Onnx { session: std::sync::Mutex<ort::session::Session>, inputs: Vec<String> },
}

pub struct Embedder {
    backend: Backend,
    tokenizer: Tokenizer,
    pub flavor: Flavor,
}

impl Embedder {
    /// `dir` holds config.json, tokenizer.json and model.onnx or model.safetensors.
    #[cfg(test)]
    pub fn load(dir: &Path) -> Result<Self> {
        let onnx = dir.join("model.onnx");
        let weights = if onnx.exists() { onnx } else { dir.join("model.safetensors") };
        Self::load_files(&dir.join("config.json"), &dir.join("tokenizer.json"), &weights)
    }

    pub fn load_files(config: &Path, tokenizer: &Path, weights: &Path) -> Result<Self> {
        let device = Device::Cpu;
        let raw = std::fs::read(config)?; // vault: plain (a model file)
        // XLM-R's vocabulary (250k pieces): multilingual-e5. bge's has 30k.
        let vocab = serde_json::from_slice::<serde_json::Value>(&raw).ok().and_then(|v| v["vocab_size"].as_u64()).unwrap_or(0);
        let flavor = if vocab > 100_000 { Flavor::E5 } else { Flavor::Bge };
        let config: Config = serde_json::from_slice(&raw).context("embedding config")?;
        let mut tokenizer = Tokenizer::from_file(tokenizer).map_err(|e| anyhow!("tokenizer: {e}"))?;
        tokenizer
            .with_truncation(Some(TruncationParams { max_length: MAX_TOKENS, ..Default::default() }))
            .map_err(|e| anyhow!("tokenizer: {e}"))?;
        let mut padding = PaddingParams { strategy: PaddingStrategy::BatchLongest, ..Default::default() };
        if flavor == Flavor::E5 {
            padding.pad_token = "<pad>".into();
            padding.pad_id = tokenizer.token_to_id("<pad>").unwrap_or(1);
        }
        tokenizer.with_padding(Some(padding));
        if weights.extension().and_then(|e| e.to_str()) == Some("onnx") {
            let session = crate::nemotron::load_session(weights, 2)?;
            let inputs = session.inputs().iter().map(|i| i.name().to_string()).collect();
            return Ok(Self { backend: Backend::Onnx { session: std::sync::Mutex::new(session), inputs }, tokenizer, flavor });
        }
        // SAFETY: the file is ours (downloaded and checksummed) and not modified while mapped.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], DType::F32, &device)? };
        let model = BertModel::load(vb, &config)?;
        Ok(Self { backend: Backend::Candle { model, device }, tokenizer, flavor })
    }

    /// Unit vectors of texts as given (no prefix): mean pooling for e5, CLS for bge,
    /// as each is trained. Use embed_passages / embed_query / embed_similar instead.
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH) {
            let enc = self.tokenizer.encode_batch(chunk.to_vec(), true).map_err(|e| anyhow!("tokenize: {e}"))?;
            let ids: Vec<Vec<u32>> = enc.iter().map(|e| e.get_ids().to_vec()).collect();
            let mask: Vec<Vec<u32>> = enc.iter().map(|e| e.get_attention_mask().to_vec()).collect();
            let n = ids.len();
            let len = ids[0].len();
            let unit = match &self.backend {
                Backend::Candle { model, device } => {
                    let ids = Tensor::new(ids.concat(), device)?.reshape((n, len))?;
                    let mask = Tensor::new(mask.concat(), device)?.reshape((n, len))?;
                    let types = ids.zeros_like()?;
                    let hidden = model.forward(&ids, &types, Some(&mask))?; // (n, len, 384)
                    let pooled = match self.flavor {
                        Flavor::Bge => hidden.get_on_dim(1, 0)?, // CLS
                        Flavor::E5 => {
                            // Mean of the real tokens (padding excluded).
                            let m = mask.to_dtype(DType::F32)?.unsqueeze(2)?; // (n, len, 1)
                            let sum = hidden.broadcast_mul(&m)?.sum(1)?; // (n, 384)
                            let count = m.sum(1)?.clamp(1e-9, f64::MAX)?; // (n, 1)
                            sum.broadcast_div(&count)?
                        }
                    };
                    let norm = pooled.sqr()?.sum_keepdim(1)?.sqrt()?;
                    pooled.broadcast_div(&norm)?.to_vec2::<f32>()?
                }
                Backend::Onnx { session, inputs } => {
                    use ort::value::Tensor as OrtTensor;
                    let shape = vec![n as i64, len as i64];
                    let as_i64 = |v: &[Vec<u32>]| v.iter().flatten().map(|&x| x as i64).collect::<Vec<i64>>();
                    let mut feed: Vec<(String, ort::value::DynValue)> = Vec::new();
                    for name in inputs {
                        let data = match name.as_str() {
                            "input_ids" => as_i64(&ids),
                            "attention_mask" => as_i64(&mask),
                            _ => vec![0i64; n * len], // token_type_ids
                        };
                        feed.push((name.clone(), OrtTensor::from_array((shape.clone(), data)).map_err(|e| anyhow!("{e}"))?.into_dyn()));
                    }
                    let mut session = session.lock().map_err(|_| anyhow!("search model busy"))?;
                    let outputs = session.run(feed).map_err(|e| anyhow!("search model: {e}"))?;
                    let (oshape, hidden) = outputs[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
                    let dims = oshape.iter().map(|&d| d as usize).collect::<Vec<_>>();
                    let (seq, width) = (dims[1], dims[2]);
                    (0..n)
                        .map(|r| {
                            // Mean pooling over the real tokens (e5), then unit length.
                            let mut v = vec![0f32; width];
                            let mut count = 0f32;
                            for t in 0..seq.min(len) {
                                if mask[r][t] == 0 {
                                    continue;
                                }
                                count += 1.0;
                                let base = (r * seq + t) * width;
                                for (d, x) in v.iter_mut().enumerate() {
                                    *x += hidden[base + d];
                                }
                            }
                            let count = count.max(1e-9);
                            v.iter_mut().for_each(|x| *x /= count);
                            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                            v.into_iter().map(|x| x / norm).collect()
                        })
                        .collect()
                }
            };
            out.extend(unit);
        }
        Ok(out)
    }

    /// Above this cosine, two short texts say the same thing (trends' grouping). Each
    /// model scores on its own scale: on the public test's questions, different topics
    /// reached 0.843 at most with bge and 0.926 with the 8-bit e5
    /// (copilot::kb::search_across_languages).
    pub fn same_meaning(&self) -> f32 {
        match self.flavor {
            Flavor::Bge => 0.86,
            Flavor::E5 => 0.93,
        }
    }

    /// A question, to search knowledge sections with.
    pub fn embed_query(&self, q: &str) -> Result<Vec<f32>> {
        let text = match self.flavor {
            Flavor::E5 => format!("query: {q}"),
            Flavor::Bge => format!("{BGE_QUERY_PREFIX}{q}"),
        };
        Ok(self.embed(&[&text])?.remove(0))
    }

    /// Knowledge sections, to be searched.
    pub fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        match self.flavor {
            Flavor::E5 => {
                let owned: Vec<String> = texts.iter().map(|t| format!("passage: {t}")).collect();
                self.embed(&owned.iter().map(String::as_str).collect::<Vec<_>>())
            }
            Flavor::Bge => self.embed(texts),
        }
    }

    /// Short texts compared with each other (grouping questions by topic).
    pub fn embed_similar(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        match self.flavor {
            Flavor::E5 => {
                let owned: Vec<String> = texts.iter().map(|t| format!("query: {t}")).collect();
                self.embed(&owned.iter().map(String::as_str).collect::<Vec<_>>())
            }
            Flavor::Bge => self.embed(texts),
        }
    }
}

/// FNV-1a: a stable key for a section's text (std's hasher may change between Rust versions).
pub fn text_key(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Section vectors, saved in `knowledge/embeddings.bin`.
#[derive(Default)]
pub struct VectorCache {
    pub vectors: HashMap<u64, Vec<f32>>,
    path: PathBuf,
}

impl VectorCache {
    pub fn load(knowledge_dir: &Path) -> Self {
        Self::load_file(knowledge_dir, CACHE_FILE)
    }

    /// A cache kept in another file of the knowledge folder (asks.rs: the questions' vectors).
    pub fn load_file(knowledge_dir: &Path, file: &str) -> Self {
        let path = knowledge_dir.join(file);
        let mut vectors = HashMap::new();
        if let Ok(b) = crate::vault::read(&path) {
            if b.len() >= 8 && &b[..8] == CACHE_MAGIC {
                let rec = 8 + DIMS * 4;
                for r in b[8..].chunks_exact(rec) {
                    let key = u64::from_le_bytes(r[..8].try_into().unwrap());
                    let v: Vec<f32> = r[8..].chunks_exact(4).map(|f| f32::from_le_bytes(f.try_into().unwrap())).collect();
                    vectors.insert(key, v);
                }
            }
        }
        Self { vectors, path }
    }

    /// Keep only `keep` keys (drops vectors of removed sections) and save.
    pub fn save(&mut self, keep: &[u64]) -> Result<()> {
        let keep: std::collections::HashSet<u64> = keep.iter().copied().collect();
        self.vectors.retain(|k, _| keep.contains(k));
        let mut b = Vec::with_capacity(8 + self.vectors.len() * (8 + DIMS * 4));
        b.extend_from_slice(CACHE_MAGIC);
        for (k, v) in &self.vectors {
            b.extend_from_slice(&k.to_le_bytes());
            for f in v {
                b.extend_from_slice(&f.to_le_bytes());
            }
        }
        crate::vault::write(&self.path, b)?;
        Ok(())
    }
}

/// What the copilot needs for meaning-based search.
#[derive(Clone)]
pub struct Semantic {
    pub embedder: Arc<Embedder>,
    pub knowledge_dir: PathBuf,
}

/// Progress of (re)indexing the knowledge.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IndexProgress {
    pub done: usize,
    pub total: usize,
}

/// Compute the vectors of sections that don't have one yet, and save them.
/// Returns how many were computed. Stops between batches when `go_on` says so (a call started:
/// indexing 300 sections takes about 2 minutes of CPU, and on 19 Nov 2026 it ran through two
/// calls); what was done is saved and the rest is indexed later.
pub fn index(embedder: &Embedder, knowledge_dir: &Path, go_on: impl Fn() -> bool, mut on_progress: impl FnMut(IndexProgress)) -> Result<usize> {
    let Some(doc) = crate::knowledge::Knowledge::new(knowledge_dir).combined() else { return Ok(0) };
    let kb = crate::copilot::kb::KnowledgeBase::new(&doc);
    let texts = kb.embedding_texts();
    let keys: Vec<u64> = texts.iter().map(|t| text_key(t)).collect();
    let mut cache = VectorCache::load(knowledge_dir);
    let missing: Vec<usize> = (0..texts.len()).filter(|&i| !cache.vectors.contains_key(&keys[i])).collect();
    let total = missing.len();
    let mut done = 0;
    for (n, chunk) in missing.chunks(32).enumerate() {
        if !go_on() {
            break;
        }
        done += chunk.len();
        let batch: Vec<&str> = chunk.iter().map(|&i| texts[i].as_str()).collect();
        for (&i, v) in chunk.iter().zip(embedder.embed_passages(&batch)?) {
            cache.vectors.insert(keys[i], v);
        }
        on_progress(IndexProgress { done: ((n + 1) * 32).min(total), total });
        // Save as we go: a long first index survives quitting.
        if n % 10 == 9 {
            cache.save(&keys)?;
        }
    }
    // Written only when something changed (audit C.7): new vectors, or sections removed.
    let wanted: std::collections::HashSet<u64> = keys.iter().copied().collect();
    if done > 0 || cache.vectors.keys().any(|k| !wanted.contains(k)) {
        cache.save(&keys)?;
    }
    Ok(done)
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_round_trips_and_prunes() {
        let dir = std::env::temp_dir().join("apartee-vectors-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = VectorCache::load(&dir);
        c.vectors.insert(1, vec![0.5; DIMS]);
        c.vectors.insert(2, vec![0.25; DIMS]);
        c.save(&[1]).unwrap();
        let c = VectorCache::load(&dir);
        assert_eq!(c.vectors.len(), 1);
        assert_eq!(c.vectors[&1][3], 0.5);
        assert_ne!(text_key("a"), text_key("b"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Speed of the embedding model in the current build (dev or release):
/// APARTEE_EMBED_MODEL=<dir>
#[cfg(test)]
#[test]
#[ignore]
fn embed_speed() {
    let e = Embedder::load(Path::new(&std::env::var("APARTEE_EMBED_MODEL").unwrap())).unwrap();
    let t = std::time::Instant::now();
    for _ in 0..10 {
        e.embed_query("Can you tell if a leaked password still works?").unwrap();
    }
    eprintln!("query: {:?}", t.elapsed() / 10);
    let texts: Vec<String> = (0..32).map(|i| format!("Section {i}: ").repeat(60)).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let t = std::time::Instant::now();
    e.embed_passages(&refs).unwrap();
    eprintln!("32 sections: {:?}", t.elapsed());
}
