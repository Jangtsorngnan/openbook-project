use crate::store::{
    ApiError, BookSummary, atomic_write_bytes, chapter_paths, chapter_title, edition_text,
    file_mtime_ns, is_symlink, load_json, load_json_typed, raw_blocks, version_chain,
};
#[cfg(feature = "semantic-local")]
use ort::session::Session;
#[cfg(feature = "semantic-local")]
use ort::session::builder::GraphOptimizationLevel;
#[cfg(feature = "semantic-local")]
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
#[cfg(feature = "semantic-local")]
use std::fs::File;
use std::path::{Path, PathBuf};
#[cfg(any(feature = "semantic-local", feature = "semantic-cloud"))]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
#[cfg(any(feature = "semantic-local", feature = "semantic-cloud"))]
use std::time::Duration;
#[cfg(feature = "semantic-local")]
use tokenizers::{EncodeOptions, Tokenizer, TruncationParams};

pub const SHARD_MAGIC: &[u8; 8] = b"OBVEC001";
pub const SHARD_VERSION: u32 = 1;

pub const DEFAULT_LOCAL_MODEL_ID: &str = "intfloat/multilingual-e5-small";
pub const DEFAULT_LOCAL_MODEL_DISPLAY: &str = "intfloat/multilingual-e5-small (qint8)";
pub const DEFAULT_LOCAL_MODEL_FILE: &str = "onnx/model_qint8_avx512_vnni.onnx";
pub const DEFAULT_LOCAL_TOKENIZER_FILE: &str = "onnx/tokenizer.json";
pub const DEFAULT_LOCAL_DIMS: usize = 384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolingKind {
    Mean,
    Cls,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalModelPreset {
    pub key: &'static str,
    pub hf_repo: &'static str,
    pub display_name: &'static str,
    pub cache_dir_name: &'static str,
    pub onnx_file: &'static str,
    pub tokenizer_file: &'static str,
    pub dims: usize,
    pub pad_token_id: i64,
    pub pooling: PoolingKind,
    pub query_prefix: &'static str,
    pub passage_prefix: &'static str,
    pub min_score: f32,
}

impl LocalModelPreset {
    pub const fn multilingual_e5_small() -> Self {
        Self {
            key: "multilingual-e5-small",
            hf_repo: DEFAULT_LOCAL_MODEL_ID,
            display_name: DEFAULT_LOCAL_MODEL_DISPLAY,
            cache_dir_name: "intfloat-multilingual-e5-small-qint8",
            onnx_file: DEFAULT_LOCAL_MODEL_FILE,
            tokenizer_file: DEFAULT_LOCAL_TOKENIZER_FILE,
            dims: DEFAULT_LOCAL_DIMS,
            pad_token_id: 1, // XLM-RoBERTa <pad> id = 1
            pooling: PoolingKind::Mean,
            query_prefix: "query: ",
            passage_prefix: "passage: ",
            min_score: 0.72,
        }
    }

    pub const fn bge_small_zh() -> Self {
        Self {
            key: "bge-small-zh",
            hf_repo: "Xenova/bge-small-zh-v1.5",
            display_name: "BAAI/bge-small-zh-v1.5 (qint8)",
            cache_dir_name: "baai-bge-small-zh-v1-5-qint8",
            onnx_file: "onnx/model_quantized.onnx",
            tokenizer_file: "tokenizer.json",
            dims: 512,
            pad_token_id: 0, // BERT [PAD] id = 0
            pooling: PoolingKind::Cls,
            query_prefix: "为这个句子生成表示以用于检索相关文章：",
            passage_prefix: "",
            min_score: 0.45,
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bge-small-zh" | "bge-small-zh-v1.5" | "baai/bge-small-zh-v1.5"
            | "xenova/bge-small-zh-v1.5" => Self::bge_small_zh(),
            _ => Self::multilingual_e5_small(),
        }
    }

    pub fn from_env() -> Self {
        env::var("OBL_LOCAL_MODEL")
            .ok()
            .map(|s| Self::parse(&s))
            .unwrap_or_else(Self::multilingual_e5_small)
    }

    pub fn model_slug(&self) -> String {
        slugify_model("local-onnx", self.cache_dir_name)
    }
}

pub fn env_flag_true(name: &str) -> bool {
    env::var(name)
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

#[cfg(feature = "semantic-local")]
const MAX_TOKEN_LENGTH: usize = 384;
#[cfg(feature = "semantic-local")]
const ONNX_SUB_BATCH: usize = 24;
const TARGET_MIN_CHARS: usize = 320;
const TARGET_MAX_CHARS: usize = 480;
const HARD_MAX_CHARS: usize = 650;
const MAX_HITS_PER_BOOK: usize = 3;
const DEFAULT_SEARCH_LIMIT: usize = 24;
const MAX_SEARCH_LIMIT: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedderInfo {
    pub provider: String,
    pub model: String,
    pub model_slug: String,
    pub dimensions: usize,
}

pub trait Embedder: Send + Sync {
    fn info(&self) -> EmbedderInfo;
    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
    fn embed_query(&self, query: &str) -> Result<Vec<f32>, String>;

    /// Minimum cosine similarity threshold for filtering unrelated noise.
    fn min_score(&self) -> f32 {
        0.15
    }
}

pub fn slugify_model(provider: &str, model: &str) -> String {
    let raw = format!("{}_{}", provider, model);
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "default-model".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn l2_normalize(v: &mut [f32]) {
    let sum_sq: f32 = v.iter().map(|x| x * x).sum();
    let norm = sum_sq.sqrt();
    if norm > 1e-12 {
        let inv = 1.0 / norm;
        for x in v.iter_mut() {
            *x *= inv;
        }
    }
}

#[inline]
pub fn dot_product(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

pub fn default_model_cache_dir(data_dir: &Path) -> PathBuf {
    if let Ok(custom) = env::var("OBL_MODEL_CACHE_DIR") {
        let t = custom.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    data_dir.join("models")
}

// =========================================================================
// 1. LocalOnnxEmbedder (intfloat/multilingual-e5-small INT8 quantized ONNX)
// =========================================================================

#[cfg(feature = "semantic-local")]
struct QueryPriorityGuard<'a>(&'a AtomicUsize);

#[cfg(feature = "semantic-local")]
impl<'a> QueryPriorityGuard<'a> {
    fn acquire(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter)
    }
}

#[cfg(feature = "semantic-local")]
impl Drop for QueryPriorityGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(feature = "semantic-local")]
pub struct LocalOnnxEmbedder {
    info: EmbedderInfo,
    tokenizer: Tokenizer,
    session: Mutex<Session>,
    needs_token_type_ids: bool,
    pad_token_id: i64,
    pooling: PoolingKind,
    query_prefix: &'static str,
    passage_prefix: &'static str,
    min_score: f32,
    pending_queries: AtomicUsize,
}

#[cfg(feature = "semantic-local")]
fn download_file_atomic(url: &str, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建模型缓存目录失败：{}", e))?;
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("初始化 HTTP 下载客户端失败：{}", e))?;

    tracing::info!("Downloading model file {} -> {}", url, dest.display());
    let mut resp = client
        .get(url)
        .send()
        .map_err(|e| format!("下载模型文件失败（{}）：{}", url, e))?;
    if !resp.status().is_success() {
        return Err(format!(
            "下载模型文件返回异常状态 {}（{}）",
            resp.status(),
            url
        ));
    }

    let part_path = dest.with_extension("part");
    {
        let mut f = File::create(&part_path)
            .map_err(|e| format!("创建模型临时文件失败：{}", e))?;
        std::io::copy(&mut resp, &mut f)
            .map_err(|e| format!("写入模型文件失败：{}", e))?;
        f.sync_all()
            .map_err(|e| format!("同步模型文件失败：{}", e))?;
    }
    fs::rename(&part_path, dest).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("保存模型文件失败：{}", e)
    })?;
    Ok(())
}

#[cfg(feature = "semantic-local")]
impl LocalOnnxEmbedder {
    pub fn load_or_download(cache_dir: &Path) -> Result<Self, String> {
        Self::load_or_download_preset(cache_dir, LocalModelPreset::from_env())
    }

    pub fn load_or_download_preset(
        cache_dir: &Path,
        preset: LocalModelPreset,
    ) -> Result<Self, String> {
        let model_dir = cache_dir.join(preset.cache_dir_name);
        fs::create_dir_all(&model_dir)
            .map_err(|e| format!("无法创建模型目录 {}：{}", model_dir.display(), e))?;

        let hf_base = env::var("HF_ENDPOINT")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://huggingface.co".to_string());

        let model_path = model_dir.join("model.onnx");
        let tokenizer_path = model_dir.join("tokenizer.json");

        if (!model_path.is_file() || !tokenizer_path.is_file())
            && env::var("OBL_MODEL_DOWNLOAD").as_deref() != Ok("1")
        {
            return Err("本地模型文件未准备；如需联网下载，请显式设置 OBL_MODEL_DOWNLOAD=1".into());
        }
        if !model_path.is_file() {
            let url = format!(
                "{}/{}/resolve/main/{}",
                hf_base, preset.hf_repo, preset.onnx_file
            );
            download_file_atomic(&url, &model_path)?;
        }
        if !tokenizer_path.is_file() {
            let url = format!(
                "{}/{}/resolve/main/{}",
                hf_base, preset.hf_repo, preset.tokenizer_file
            );
            download_file_atomic(&url, &tokenizer_path)?;
        }

        Self::from_files_with_preset(&model_path, &tokenizer_path, preset)
    }

    pub fn from_files(model_path: &Path, tokenizer_path: &Path) -> Result<Self, String> {
        Self::from_files_with_preset(
            model_path,
            tokenizer_path,
            LocalModelPreset::multilingual_e5_small(),
        )
    }

    pub fn from_files_with_preset(
        model_path: &Path,
        tokenizer_path: &Path,
        preset: LocalModelPreset,
    ) -> Result<Self, String> {
        let tokenizer = tokenizers::from_file(tokenizer_path)
            .map_err(|e| format!("加载分词器失败（{}）：{}", tokenizer_path.display(), e))?;

        let ort_env = ort::init()
            .build()
            .map_err(|e| format!("初始化 ONNX Runtime 环境失败：{}", e))?;

        let cpus = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let intra_threads = (cpus / 2).clamp(2, 6);

        let session = Session::builder(&ort_env)
            .map_err(|e| format!("创建 ONNX SessionBuilder 失败：{}", e))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| format!("配置 ONNX 图优化失败：{}", e))?
            .with_intra_threads(intra_threads)
            .map_err(|e| format!("配置 ONNX 线程数失败：{}", e))?
            .commit_from_file(model_path)
            .map_err(|e| format!("加载 ONNX 模型失败（{}）：{}", model_path.display(), e))?;

        let needs_token_type_ids = session
            .inputs()
            .iter()
            .any(|inp| inp.name() == "token_type_ids");

        let info = EmbedderInfo {
            provider: "local-onnx".to_string(),
            model: preset.display_name.to_string(),
            model_slug: preset.model_slug(),
            dimensions: preset.dims,
        };

        Ok(Self {
            info,
            tokenizer,
            session: Mutex::new(session),
            needs_token_type_ids,
            pad_token_id: preset.pad_token_id,
            pooling: preset.pooling,
            query_prefix: preset.query_prefix,
            passage_prefix: preset.passage_prefix,
            min_score: preset.min_score,
            pending_queries: AtomicUsize::new(0),
        })
    }

    fn run_batch(&self, token_lists: &[&[u32]]) -> Result<Vec<Vec<f32>>, String> {
        let batch = token_lists.len();
        if batch == 0 {
            return Ok(Vec::new());
        }
        let seq_len = token_lists
            .iter()
            .map(|ids| ids.len())
            .max()
            .unwrap_or(1)
            .max(1);

        let mut input_ids = vec![self.pad_token_id; batch * seq_len];
        let mut attention_mask = vec![0i64; batch * seq_len];
        for (b, ids) in token_lists.iter().enumerate() {
            let base = b * seq_len;
            for (t, &tok) in ids.iter().enumerate() {
                input_ids[base + t] = tok as i64;
                attention_mask[base + t] = 1;
            }
        }

        let ids_tensor = Tensor::from_array(([batch, seq_len], input_ids))
            .map_err(|e| format!("构建 input_ids 张量失败：{}", e))?;
        let mask_tensor = Tensor::from_array(([batch, seq_len], attention_mask.clone()))
            .map_err(|e| format!("构建 attention_mask 张量失败：{}", e))?;

        let mut guard = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let outputs = if self.needs_token_type_ids {
            let type_ids = vec![0i64; batch * seq_len];
            let type_tensor = Tensor::from_array(([batch, seq_len], type_ids))
                .map_err(|e| format!("构建 token_type_ids 张量失败：{}", e))?;
            guard
                .run(ort::inputs![
                    "input_ids" => ids_tensor,
                    "attention_mask" => mask_tensor,
                    "token_type_ids" => type_tensor
                ])
                .map_err(|e| format!("ONNX 推理失败：{}", e))?
        } else {
            guard
                .run(ort::inputs![
                    "input_ids" => ids_tensor,
                    "attention_mask" => mask_tensor
                ])
                .map_err(|e| format!("ONNX 推理失败：{}", e))?
        };

        let (shape, hidden) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("提取 ONNX 输出向量失败：{}", e))?;

        let dims_slice: &[i64] = shape;
        if dims_slice.len() != 3 {
            return Err(format!("ONNX 输出张量维度异常：{:?}", dims_slice));
        }
        let out_batch = dims_slice[0] as usize;
        let out_seq = dims_slice[1] as usize;
        let hidden_dim = dims_slice[2] as usize;
        if out_batch != batch || out_seq != seq_len {
            return Err(format!(
                "ONNX 输出形状与输入不匹配：expected [{}, {}, _], got {:?}",
                batch, seq_len, dims_slice
            ));
        }

        let mut results = Vec::with_capacity(batch);
        for b in 0..batch {
            let mut pooled = match self.pooling {
                PoolingKind::Cls => {
                    let h_offset = (b * out_seq) * hidden_dim;
                    hidden[h_offset..h_offset + hidden_dim].to_vec()
                }
                PoolingKind::Mean => {
                    let mut acc_vec = vec![0.0f32; hidden_dim];
                    let mut mask_sum = 0.0f32;
                    let mask_base = b * seq_len;
                    for t in 0..seq_len {
                        if attention_mask[mask_base + t] != 0 {
                            mask_sum += 1.0;
                            let h_offset = (b * out_seq + t) * hidden_dim;
                            let token_vec = &hidden[h_offset..h_offset + hidden_dim];
                            for (acc, &val) in acc_vec.iter_mut().zip(token_vec.iter()) {
                                *acc += val;
                            }
                        }
                    }
                    let denom = mask_sum.max(1e-9);
                    for acc in acc_vec.iter_mut() {
                        *acc /= denom;
                    }
                    acc_vec
                }
            };
            l2_normalize(&mut pooled);
            results.push(pooled);
        }
        Ok(results)
    }

    fn encode_prefixed(&self, texts: Vec<String>) -> Result<Vec<Vec<u32>>, String> {
        let mut trunc = TruncationParams::default();
        trunc.max_length = MAX_TOKEN_LENGTH;
        let opts = EncodeOptions::default()
            .without_padding()
            .with_truncation(trunc);
        let encodings = self
            .tokenizer
            .encode(texts, &opts)
            .wait()
            .map_err(|e| format!("文本分词失败：{}", e))?;
        Ok(encodings.into_iter().map(|e| e.ids().to_vec()).collect())
    }
}

#[cfg(feature = "semantic-local")]
impl Embedder for LocalOnnxEmbedder {
    fn info(&self) -> EmbedderInfo {
        self.info.clone()
    }

    fn min_score(&self) -> f32 {
        self.min_score
    }

    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let prefixed: Vec<String> = if self.passage_prefix.is_empty() {
            texts.to_vec()
        } else {
            texts
                .iter()
                .map(|t| {
                    if t.starts_with(self.passage_prefix) {
                        t.clone()
                    } else {
                        format!("{}{}", self.passage_prefix, t)
                    }
                })
                .collect()
        };

        let encoded = self.encode_prefixed(prefixed)?;

        // Sort by token length so each mini-batch has minimal padding overhead.
        let mut order: Vec<usize> = (0..encoded.len()).collect();
        order.sort_by_key(|&i| encoded[i].len());

        let mut out: Vec<Option<Vec<f32>>> = vec![None; encoded.len()];
        for chunk_indices in order.chunks(ONNX_SUB_BATCH) {
            // Yield to interactive user queries before acquiring the ONNX session lock.
            while self.pending_queries.load(Ordering::SeqCst) > 0 {
                thread::sleep(Duration::from_millis(15));
            }
            let refs: Vec<&[u32]> = chunk_indices
                .iter()
                .map(|&idx| encoded[idx].as_slice())
                .collect();
            let vecs = self.run_batch(&refs)?;
            for (&orig_idx, vec) in chunk_indices.iter().zip(vecs.into_iter()) {
                out[orig_idx] = Some(vec);
            }
        }

        Ok(out.into_iter().map(|v| v.unwrap_or_default()).collect())
    }

    fn embed_query(&self, query: &str) -> Result<Vec<f32>, String> {
        let _prio = QueryPriorityGuard::acquire(&self.pending_queries);
        let prefixed = if self.query_prefix.is_empty() || query.starts_with(self.query_prefix) {
            query.to_string()
        } else {
            format!("{}{}", self.query_prefix, query)
        };
        let encoded = self.encode_prefixed(vec![prefixed])?;
        let refs: Vec<&[u32]> = encoded.iter().map(|v| v.as_slice()).collect();
        let mut vecs = self.run_batch(&refs)?;
        vecs.pop().ok_or_else(|| "查询向量生成为空".to_string())
    }
}

// =========================================================================
// 2. OpenAiCompatEmbedder (/v1/embeddings cloud API)
// =========================================================================

#[cfg(feature = "semantic-cloud")]
pub struct OpenAiCompatEmbedder {
    base_url: String,
    api_key: String,
    model: String,
    model_slug: String,
    batch_size: usize,
    dimensions: AtomicUsize,
    client: reqwest::blocking::Client,
}

#[derive(Deserialize)]
#[cfg(feature = "semantic-cloud")]
struct OpenAiEmbedResponse {
    data: Vec<OpenAiEmbedItem>,
}

#[derive(Deserialize)]
#[cfg(feature = "semantic-cloud")]
struct OpenAiEmbedItem {
    index: usize,
    embedding: Vec<f32>,
}

#[cfg(feature = "semantic-cloud")]
impl OpenAiCompatEmbedder {
    pub fn from_env() -> Option<Result<Self, String>> {
        let api_key = env::var("OBL_EMBEDDING_API_KEY").ok()?;
        let trimmed_key = api_key.trim();
        if trimmed_key.is_empty() {
            return None;
        }
        let base_url = env::var("OBL_EMBEDDING_BASE_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
        let model = env::var("OBL_EMBEDDING_MODEL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "text-embedding-3-small".to_string());
        let batch_size = env::var("OBL_EMBEDDING_BATCH_SIZE")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(32)
            .clamp(1, 256);

        Some(Self::new(base_url, trimmed_key.to_string(), model, batch_size))
    }

    pub fn new(
        base_url: String,
        api_key: String,
        model: String,
        batch_size: usize,
    ) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("初始化云端 Embedding HTTP 客户端失败：{}", e))?;
        let guessed_dims = match model.as_str() {
            "text-embedding-3-large" => 3072,
            "text-embedding-3-small" | "text-embedding-ada-002" => 1536,
            _ => 0,
        };
        let model_slug = slugify_model("openai-compat", &model);
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            model,
            model_slug,
            batch_size: batch_size.clamp(1, 256),
            dimensions: AtomicUsize::new(guessed_dims),
            client,
        })
    }

    fn call_batch(&self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let endpoint = format!("{}/embeddings", self.base_url);
        let resp = self
            .client
            .post(&endpoint)
            .bearer_auth(&self.api_key)
            .json(&serde_json::json!({
                "model": self.model,
                "input": inputs
            }))
            .send()
            .map_err(|e| format!("调用云端 Embedding 接口失败（{}）：{}", endpoint, e))?;

        let status = resp.status();
        if !status.is_success() {
            return Err(format!("云端 Embedding 接口返回错误 HTTP {}", status.as_u16()));
        }

        let mut parsed: OpenAiEmbedResponse = resp
            .json()
            .map_err(|e| format!("解析云端 Embedding 响应 JSON 失败：{}", e))?;

        if parsed.data.len() != inputs.len() {
            return Err(format!(
                "云端 Embedding 返回数量不匹配：期望 {}，实际 {}",
                inputs.len(),
                parsed.data.len()
            ));
        }
        parsed.data.sort_by_key(|item| item.index);
        let mut out = Vec::with_capacity(parsed.data.len());
        for mut item in parsed.data {
            if item.embedding.is_empty() {
                return Err("云端 Embedding 返回空向量".to_string());
            }
            self.dimensions
                .store(item.embedding.len(), Ordering::Relaxed);
            l2_normalize(&mut item.embedding);
            out.push(item.embedding);
        }
        Ok(out)
    }
}

#[cfg(feature = "semantic-cloud")]
impl Embedder for OpenAiCompatEmbedder {
    fn info(&self) -> EmbedderInfo {
        EmbedderInfo {
            provider: "openai-compat".to_string(),
            model: self.model.clone(),
            model_slug: self.model_slug.clone(),
            dimensions: self.dimensions.load(Ordering::Relaxed),
        }
    }

    fn min_score(&self) -> f32 {
        0.22
    }

    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let mut all = Vec::with_capacity(texts.len());
        for batch in texts.chunks(self.batch_size) {
            let vecs = self.call_batch(batch)?;
            all.extend(vecs);
        }
        Ok(all)
    }

    fn embed_query(&self, query: &str) -> Result<Vec<f32>, String> {
        let mut vecs = self.call_batch(&[query.to_string()])?;
        vecs.pop().ok_or_else(|| "云端查询向量返回为空".to_string())
    }
}

// =========================================================================
// 3. Semantic Chunking & Per-Book Binary Shards
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkMeta {
    pub chapter_id: String,
    pub chapter_title: String,
    pub block_id: String,
    pub side: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShardHeader {
    model: String,
    model_slug: String,
    content_sig: String,
    chunks: Vec<ChunkMeta>,
}

#[derive(Debug, Clone)]
pub struct BookShard {
    pub book_id: String,
    pub content_sig: String,
    pub dims: usize,
    pub chunks: Vec<ChunkMeta>,
    /// Flat row-major L2-normalized vectors: `chunks.len() * dims` floats.
    pub vectors: Vec<f32>,
}

impl BookShard {
    pub fn to_bytes(&self, model: &str, model_slug: &str) -> Result<Vec<u8>, String> {
        if self.vectors.len() != self.chunks.len() * self.dims {
            return Err("向量分片内部维度不一致".to_string());
        }
        let header = ShardHeader {
            model: model.to_string(),
            model_slug: model_slug.to_string(),
            content_sig: self.content_sig.clone(),
            chunks: self.chunks.clone(),
        };
        let header_json = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
        let total_size = 8 + 4 + 4 + 4 + header_json.len() + 4 + self.vectors.len() * 4;
        let mut buf = Vec::with_capacity(total_size);
        buf.extend_from_slice(SHARD_MAGIC);
        buf.extend_from_slice(&SHARD_VERSION.to_le_bytes());
        buf.extend_from_slice(&(self.dims as u32).to_le_bytes());
        buf.extend_from_slice(&(header_json.len() as u32).to_le_bytes());
        buf.extend_from_slice(&header_json);
        buf.extend_from_slice(&(self.chunks.len() as u32).to_le_bytes());
        for &val in &self.vectors {
            buf.extend_from_slice(&val.to_le_bytes());
        }
        Ok(buf)
    }

    pub fn from_bytes(
        book_id: &str,
        expected_model_slug: &str,
        expected_sig: &str,
        bytes: &[u8],
    ) -> Result<Self, String> {
        Self::parse_bytes(book_id, expected_model_slug, Some(expected_sig), bytes)
    }

    /// Parses a pre-built shard for read-only query mode, validating magic, version,
    /// model slug, header JSON, and vector length while tolerating file mtime drift
    /// after cross-device transfer.
    pub fn from_bytes_readonly(
        book_id: &str,
        expected_model_slug: &str,
        bytes: &[u8],
    ) -> Result<Self, String> {
        Self::parse_bytes(book_id, expected_model_slug, None, bytes)
    }

    fn parse_bytes(
        book_id: &str,
        expected_model_slug: &str,
        expected_sig: Option<&str>,
        bytes: &[u8],
    ) -> Result<Self, String> {
        if bytes.len() < 24 || &bytes[0..8] != SHARD_MAGIC {
            return Err("无效的向量分片魔数".to_string());
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        if version != SHARD_VERSION {
            return Err("向量分片版本不兼容".to_string());
        }
        let dims = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let header_len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
        if dims == 0 || 20 + header_len + 4 > bytes.len() {
            return Err("向量分片头部损坏".to_string());
        }
        let header: ShardHeader = serde_json::from_slice(&bytes[20..20 + header_len])
            .map_err(|_| "向量分片头部 JSON 无效".to_string())?;
        if header.model_slug != expected_model_slug {
            return Err("向量分片模型不匹配".to_string());
        }
        if let Some(sig) = expected_sig {
            if header.content_sig != sig {
                return Err("向量分片签名已变更".to_string());
            }
        }
        let count_offset = 20 + header_len;
        let count = u32::from_le_bytes(bytes[count_offset..count_offset + 4].try_into().unwrap())
            as usize;
        if count != header.chunks.len() {
            return Err("向量分片块数不匹配".to_string());
        }
        let vec_offset = count_offset + 4;
        let expected_vec_bytes = count
            .checked_mul(dims)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "向量分片大小溢出".to_string())?;
        if bytes.len() != vec_offset + expected_vec_bytes {
            return Err("向量分片向量体长度不匹配".to_string());
        }
        let mut vectors = Vec::with_capacity(count * dims);
        for chunk in bytes[vec_offset..].chunks_exact(4) {
            vectors.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        Ok(Self {
            book_id: book_id.to_string(),
            content_sig: header.content_sig,
            dims,
            chunks: header.chunks,
            vectors,
        })
    }
}

pub fn compute_book_content_sig(folder: &Path, edition: &str, local: bool) -> String {
    let data_dir = folder.join("数据");
    let mut records: Vec<(String, u64, u128)> = Vec::new();

    let mut scan_dir = |label: &str, dir: &Path| {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) == Some("json") && !is_symlink(&p) {
                    let fname = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    let mt = file_mtime_ns(&p).unwrap_or(0);
                    records.push((format!("{}/{}", label, fname), size, mt));
                }
            }
        }
    };

    scan_dir("原文", &data_dir.join("原文"));
    if local {
        for ed in version_chain(&data_dir, edition) {
            scan_dir(&ed, &crate::store::edition_dir(&data_dir,&ed));
        }
    } else {
        scan_dir(edition, &crate::store::edition_dir(&data_dir,edition));
    }
    records.sort();

    let mut hasher = Sha256::new();
    hasher.update(edition.as_bytes());
    hasher.update(b"\n");
    for (name, size, mt) in records {
        hasher.update(name.as_bytes());
        hasher.update(b":");
        hasher.update(size.to_le_bytes());
        hasher.update(b":");
        hasher.update(mt.to_le_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn estimate_book_bytes(folder: &Path) -> u64 {
    let orig = folder.join("数据").join("原文");
    fs::read_dir(&orig)
        .ok()
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| fs::metadata(e.path()).ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

fn clean_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for ch in s.chars() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

/// Splits an oversized single paragraph cleanly along sentence boundaries.
fn split_long_paragraph(text: &str, max_chars: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return vec![text.to_string()];
    }
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end_cap = (start + max_chars).min(chars.len());
        if end_cap == chars.len() {
            pieces.push(chars[start..end_cap].iter().collect());
            break;
        }
        // Look backwards for a clean sentence boundary in the last 40% of the window.
        let search_floor = start + (max_chars * 3 / 5);
        let mut cut = end_cap;
        for i in (search_floor..end_cap).rev() {
            if matches!(chars[i], '。' | '！' | '？' | '.' | '!' | '?' | ';' | '；' | '\n') {
                cut = i + 1;
                break;
            }
        }
        let seg: String = chars[start..cut].iter().collect();
        let trimmed = seg.trim().to_string();
        if !trimmed.is_empty() {
            pieces.push(trimmed);
        }
        start = cut;
    }
    pieces
}

/// Builds semantic chunks (320-480 chars) + 1 book overview chunk for a single book.
pub fn build_book_chunks(folder: &Path, book: &BookSummary) -> Vec<(ChunkMeta, String)> {
    build_book_chunks_with_scope(folder, book, None)
}

fn build_book_chunks_with_scope(folder: &Path, book: &BookSummary, allowed: Option<&HashSet<String>>) -> Vec<(ChunkMeta, String)> {
    let data_dir = folder.join("数据");
    let files = chapter_paths(folder);
    if files.is_empty() {
        return Vec::new();
    }

    let mut tr_cache: HashMap<PathBuf, BTreeMap<String, String>> = HashMap::new();
    let mut chapter_titles: Vec<String> = Vec::new();
    let mut start_first_block: Option<(String, String, String)> = None; // (cid, title, bid)
    let mut chunks: Vec<(ChunkMeta, String)> = Vec::new();

    for f in &files {
        let Some(fname) = f.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(cid) = f.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if allowed.is_some_and(|ids| !ids.contains(cid)) { continue; }
        let Ok(src) = load_json(f) else {
            continue;
        };
        let tr = if book.local {
            edition_text(&data_dir, &book.edition, fname, &mut tr_cache).unwrap_or_default()
        } else {
            let dst = crate::store::edition_dir(&data_dir,&book.edition).join(fname);
            if dst.is_file() && !is_symlink(&dst) {
                load_json_typed::<BTreeMap<String, String>>(&dst).unwrap_or_default()
            } else {
                BTreeMap::new()
            }
        };

        let raw = raw_blocks(&src);
        let ch_title: String = chapter_title(raw, &tr)
            .or_else(|| {
                src.as_object()
                    .and_then(|o| o.get("title"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            })
            .unwrap_or_else(|| cid.to_string())
            .chars()
            .take(110)
            .collect();
        chapter_titles.push(ch_title.clone());

        // Accumulate adjacent blocks into ~320-480 char semantic chunks.
        let mut cur_texts: Vec<String> = Vec::new();
        let mut cur_chars: usize = 0;
        let mut cur_first_block_id: Option<String> = None;
        let mut cur_content_block_id: Option<String> = None;
        let mut cur_tr_count: usize = 0;
        let mut cur_orig_count: usize = 0;
        let mut active_heading: Option<String> = None;

        let flush_chunk = |cur_texts: &mut Vec<String>,
                           cur_chars: &mut usize,
                           cur_first_block_id: &mut Option<String>,
                           cur_content_block_id: &mut Option<String>,
                           cur_tr_count: &mut usize,
                           cur_orig_count: &mut usize,
                           active_heading: &Option<String>,
                           out: &mut Vec<(ChunkMeta, String)>| {
            if cur_texts.is_empty() {
                return;
            }
            let Some(bid) = cur_content_block_id
                .take()
                .or_else(|| cur_first_block_id.take())
            else {
                cur_texts.clear();
                *cur_chars = 0;
                return;
            };
            *cur_first_block_id = None;
            let body = cur_texts.join("\n");
            let side = if *cur_tr_count >= *cur_orig_count && *cur_tr_count > 0 {
                "translation"
            } else {
                "original"
            };
            let embed_text = if let Some(h) = active_heading {
                if !body.starts_with(h.as_str()) {
                    format!("{} · {}\n{}", ch_title, h, body)
                } else {
                    format!("{}\n{}", ch_title, body)
                }
            } else if !body.starts_with(ch_title.as_str()) {
                format!("{}\n{}", ch_title, body)
            } else {
                body.clone()
            };
            let excerpt = truncate_chars(&clean_whitespace(&body), 220);
            out.push((
                ChunkMeta {
                    chapter_id: cid.to_string(),
                    chapter_title: ch_title.clone(),
                    block_id: bid,
                    side: side.to_string(),
                    excerpt,
                },
                embed_text,
            ));
            cur_texts.clear();
            *cur_chars = 0;
            *cur_tr_count = 0;
            *cur_orig_count = 0;
        };

        for b in raw {
            let Some(obj) = b.as_object() else {
                continue;
            };
            let Some(bid) = obj.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let kind = obj
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("paragraph");
            if kind == "figure" || kind == "gap" {
                continue;
            }
            let orig = obj.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
            let trans = tr.get(bid).map(|s| s.trim()).unwrap_or("");
            let (chosen, is_tr) = if !trans.is_empty() {
                (trans, true)
            } else if !orig.is_empty() {
                (orig, false)
            } else {
                continue;
            };

            if start_first_block.is_none() || (cid == book.start && start_first_block.as_ref().map(|x| x.0.as_str()) != Some(book.start.as_str())) {
                start_first_block = Some((cid.to_string(), ch_title.clone(), bid.to_string()));
            }

            let cleaned = clean_whitespace(chosen);
            if cleaned.is_empty() {
                continue;
            }

            if kind == "heading" {
                if cur_chars >= 180 {
                    flush_chunk(
                        &mut cur_texts,
                        &mut cur_chars,
                        &mut cur_first_block_id,
                        &mut cur_content_block_id,
                        &mut cur_tr_count,
                        &mut cur_orig_count,
                        &active_heading,
                        &mut chunks,
                    );
                }
                active_heading = Some(cleaned.clone());
            }

            for seg in split_long_paragraph(&cleaned, HARD_MAX_CHARS) {
                let seg_len = seg.chars().count();
                if cur_chars > 0
                    && cur_chars + seg_len > TARGET_MAX_CHARS
                    && cur_chars >= TARGET_MIN_CHARS
                {
                    flush_chunk(
                        &mut cur_texts,
                        &mut cur_chars,
                        &mut cur_first_block_id,
                        &mut cur_content_block_id,
                        &mut cur_tr_count,
                        &mut cur_orig_count,
                        &active_heading,
                        &mut chunks,
                    );
                }
                if cur_first_block_id.is_none() {
                    cur_first_block_id = Some(bid.to_string());
                }
                if kind != "heading" && cur_content_block_id.is_none() {
                    cur_content_block_id = Some(bid.to_string());
                }
                if is_tr {
                    cur_tr_count += 1;
                } else {
                    cur_orig_count += 1;
                }
                cur_texts.push(seg);
                cur_chars += seg_len;

                if cur_chars >= TARGET_MAX_CHARS {
                    flush_chunk(
                        &mut cur_texts,
                        &mut cur_chars,
                        &mut cur_first_block_id,
                        &mut cur_content_block_id,
                        &mut cur_tr_count,
                        &mut cur_orig_count,
                        &active_heading,
                        &mut chunks,
                    );
                }
            }
        }

        flush_chunk(
            &mut cur_texts,
            &mut cur_chars,
            &mut cur_first_block_id,
            &mut cur_content_block_id,
            &mut cur_tr_count,
            &mut cur_orig_count,
            &active_heading,
            &mut chunks,
        );
    }

    // Prepend 1 book-level overview semantic chunk so conceptual title/topic queries match naturally.
    if let Some((start_cid, start_title, start_bid)) = start_first_block {
        let toc_sample: String = chapter_titles
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("；");
        let tags_str = if book.public_tags.is_empty() {
            String::new()
        } else {
            format!("。分类标签：{}", book.public_tags.join("、"))
        };
        let author_str = if book.author.trim().is_empty() {
            String::new()
        } else {
            format!("。作者：{}", book.author.trim())
        };
        let overview_text = truncate_chars(
            &format!(
                "书名：{}{}{}。章节目录概览：{}",
                book.title, author_str, tags_str, toc_sample
            ),
            460,
        );
        let overview_meta = ChunkMeta {
            chapter_id: start_cid,
            chapter_title: start_title,
            block_id: start_bid,
            side: "overview".to_string(),
            excerpt: truncate_chars(&overview_text, 200),
        };
        chunks.insert(0, (overview_meta, overview_text));
    }

    chunks
}

// =========================================================================
// 4. VectorEngine: Background Incremental Indexer + Pure Vector Search
// =========================================================================

#[derive(Debug, Clone, Serialize)]
pub struct SearchIndexStatus {
    pub ready: bool,
    pub indexing: bool,
    pub readonly: bool,
    pub provider: String,
    pub model: String,
    pub dimensions: usize,
    pub indexed_books: usize,
    pub total_books: usize,
    pub indexed_chunks: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VectorSearchHit {
    pub score: f32,
    pub book_id: String,
    pub book_title: String,
    pub book_author: String,
    pub isbn: String,
    pub local: bool,
    pub tags: Vec<String>,
    pub chapter_id: String,
    pub chapter_title: String,
    pub block_id: String,
    pub side: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VectorSearchResponse {
    pub mode: String,
    pub query: String,
    pub tags: Vec<String>,
    pub matched_book_ids: Vec<String>,
    pub book_ids: Vec<String>,
    pub total_books: usize,
    pub total_hits: usize,
    pub hits: Vec<VectorSearchHit>,
    pub index_status: SearchIndexStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OfflineIndexReport {
    pub provider: String,
    pub model: String,
    pub model_slug: String,
    pub dimensions: usize,
    pub indexed_books: usize,
    pub skipped_books: usize,
    pub total_chunks: usize,
    pub total_bytes: u64,
    pub out_dir: PathBuf,
}

enum IndexJob {
    SyncAll(Vec<(PathBuf, BookSummary)>),
    IndexSingle(PathBuf, BookSummary),
}

struct WorkerQueue {
    jobs: Vec<IndexJob>,
    busy: bool,
}

#[allow(dead_code)]
enum EmbedderSlot {
    Disabled,
    Ready(Arc<dyn Embedder>),
    Lazy(Box<dyn Fn() -> Result<Arc<dyn Embedder>, String> + Send + Sync>),
}

pub struct VectorEngine {
    vectors_root: PathBuf,
    // Production engines permit published imported site books only. Explicitly
    // injected test/application embedders manage their own scope.
    public_site_root: Option<PathBuf>,
    enabled: bool,
    readonly: bool,
    expected_model_slug: Option<String>,
    embedder: RwLock<EmbedderSlot>,
    embedder_init_lock: Mutex<()>,
    shards: RwLock<HashMap<String, Arc<BookShard>>>,
    status: RwLock<SearchIndexStatus>,
    queue: Mutex<WorkerQueue>,
    queue_cv: Condvar,
    idle_cv: Condvar,
}

// Only chapters explicitly exposed by the currently published site book may be
// embedded. Do not trust queue snapshots, unlisted JSON files or symlinked data.
fn public_site_chapters(root: &Path, folder: &Path, book: &BookSummary) -> Option<HashSet<String>> {
    if book.local || book.direct_view || !book.public || is_symlink(folder) { return None; }
    let real_root = root.canonicalize().ok()?;
    let real_folder = folder.canonicalize().ok()?;
    if real_folder.parent() != Some(real_root.as_path()) { return None; }
    let stored = crate::store::load_site_book_stored(&real_folder).ok()?;
    if !stored.public || stored.id != book.id || stored.edition != book.edition
        || !crate::store::re_chapter_id().is_match(&stored.edition) {
        return None;
    }
    // Require the content directories themselves to be ordinary descendants.
    // An absent translation directory is fine; original-only books are readable.
    let current = crate::store::site_summary_from_stored(&real_folder, &stored);
    if current.title != book.title || current.author != book.author || current.public_tags != book.public_tags { return None; }
    let original = real_folder.join("数据/原文");
    let translated = crate::store::edition_dir(&real_folder.join("数据"),&stored.edition);
    if original.canonicalize().ok().as_ref() != Some(&original) ||
        (translated.exists() && translated.canonicalize().ok().as_ref() != Some(&translated)) {
        return None;
    }
    Some(stored.toc.into_iter().filter(|item| crate::store::re_chapter_id().is_match(&item.id))
        .map(|item| item.id).collect())
}

pub fn compute_scoped_content_sig(
    folder: &Path,
    book: &BookSummary,
    public_site_root: Option<&Path>,
) -> Option<String> {
    let base = compute_book_content_sig(folder, &book.edition, book.local);
    if let Some(root) = public_site_root {
        let mut ids: Vec<_> = public_site_chapters(root, folder, book)?.into_iter().collect();
        ids.sort();
        let mut digest = Sha256::new();
        digest.update(base.as_bytes());
        digest.update(book.title.as_bytes());
        digest.update(b"\0");
        digest.update(book.author.as_bytes());
        digest.update(b"\0");
        for tag in &book.public_tags {
            digest.update(tag.as_bytes());
            digest.update(b"\0");
        }
        for id in ids {
            digest.update(b"\0");
            digest.update(id.as_bytes());
        }
        Some(hex::encode(digest.finalize()))
    } else {
        Some(base)
    }
}

/// Instantiates the configured embedder for explicit offline shard pre-building (`index-vectors`).
pub fn create_offline_embedder(data_dir: &Path) -> Result<Arc<dyn Embedder>, String> {
    let _ = data_dir;
    let mode = env::var("OBL_SEMANTIC").unwrap_or_default();
    if mode.trim().eq_ignore_ascii_case("cloud") {
        #[cfg(feature = "semantic-cloud")]
        {
            let emb = OpenAiCompatEmbedder::from_env()
                .ok_or_else(|| "已指定 OBL_SEMANTIC=cloud，但未配置 OBL_EMBEDDING_API_KEY".to_string())??;
            return Ok(Arc::new(emb));
        }
        #[cfg(not(feature = "semantic-cloud"))]
        {
            return Err("当前二进制未启用 semantic-cloud 特性，请使用 --features semantic-cloud 重新编译".to_string());
        }
    }
    #[cfg(feature = "semantic-local")]
    {
        let cache_dir = default_model_cache_dir(data_dir);
        let emb = LocalOnnxEmbedder::load_or_download(&cache_dir)?;
        Ok(Arc::new(emb))
    }
    #[cfg(not(feature = "semantic-local"))]
    {
        #[cfg(feature = "semantic-cloud")]
        if let Some(res) = OpenAiCompatEmbedder::from_env() {
            return Ok(Arc::new(res?));
        }
        Err("当前二进制默认关闭语义向量依赖（default = []）；离线预建请使用 cargo build --features semantic-local 重新编译".to_string())
    }
}

/// Builds per-book `.bin` vector shards into `out_dir/<model_slug>/<book_id>.bin` for transfer
/// to low-spec / ARM64 devices running with `--query-only-vector`.
pub fn build_offline_shards(
    out_dir: &Path,
    embedder: Arc<dyn Embedder>,
    books: &[(PathBuf, BookSummary)],
    public_site_root: Option<&Path>,
) -> Result<OfflineIndexReport, String> {
    let info = embedder.info();
    let slug_dir = out_dir.join(&info.model_slug);
    fs::create_dir_all(&slug_dir)
        .map_err(|e| format!("创建向量分片输出目录失败（{}）：{}", slug_dir.display(), e))?;

    let mut indexed_books = 0usize;
    let mut skipped_books = 0usize;
    let mut total_chunks = 0usize;
    let mut total_bytes = 0u64;
    let mut dims = info.dimensions;

    let mut ordered: Vec<(u64, &PathBuf, &BookSummary)> = books
        .iter()
        .map(|(f, b)| (estimate_book_bytes(f), f, b))
        .collect();
    ordered.sort_by_key(|(sz, _, _)| *sz);

    for (_, folder, book) in ordered {
        let site_root_for_book = if !book.local { public_site_root } else { None };
        let permitted = match site_root_for_book {
            Some(root) => match public_site_chapters(root, folder, book) {
                Some(set) => Some(set),
                None => continue,
            },
            None => None,
        };
        let Some(sig) = compute_scoped_content_sig(folder, book, site_root_for_book) else {
            continue;
        };
        let spath = slug_dir.join(format!("{}.bin", book.id));
        if spath.is_file() && !is_symlink(&spath) {
            if let Ok(existing) = fs::read(&spath) {
                if let Ok(shard) =
                    BookShard::from_bytes(&book.id, &info.model_slug, &sig, &existing)
                {
                    skipped_books += 1;
                    total_chunks += shard.chunks.len();
                    total_bytes += existing.len() as u64;
                    if dims == 0 {
                        dims = shard.dims;
                    }
                    continue;
                }
            }
        }

        let pairs = build_book_chunks_with_scope(folder, book, permitted.as_ref());
        if pairs.is_empty() {
            continue;
        }
        let (metas, texts): (Vec<ChunkMeta>, Vec<String>) = pairs.into_iter().unzip();
        let mut flat_vecs: Vec<f32> = Vec::new();
        let mut book_dims = 0usize;
        for slice in texts.chunks(64) {
            let batch_vecs = embedder.embed_passages(slice)?;
            for v in batch_vecs {
                if book_dims == 0 {
                    book_dims = v.len();
                } else if v.len() != book_dims {
                    return Err("模型返回的向量维度前后不一致".to_string());
                }
                flat_vecs.extend_from_slice(&v);
            }
        }
        if book_dims == 0 {
            continue;
        }
        let shard = BookShard {
            book_id: book.id.clone(),
            content_sig: sig,
            dims: book_dims,
            chunks: metas,
            vectors: flat_vecs,
        };
        let bytes = shard.to_bytes(&info.model, &info.model_slug)?;
        atomic_write_bytes(&spath, &bytes)
            .map_err(|e| format!("写入向量分片失败（{}）：{}", spath.display(), e))?;
        indexed_books += 1;
        total_chunks += shard.chunks.len();
        total_bytes += bytes.len() as u64;
        if dims == 0 {
            dims = book_dims;
        }
    }

    Ok(OfflineIndexReport {
        provider: info.provider,
        model: info.model,
        model_slug: info.model_slug,
        dimensions: dims,
        indexed_books,
        skipped_books,
        total_chunks,
        total_bytes,
        out_dir: slug_dir,
    })
}

impl VectorEngine {
    /// Explicit programmatic injection: caller is responsible for the scope and consent.
    pub fn with_embedder(data_dir: PathBuf, embedder: Arc<dyn Embedder>) -> Arc<Self> {
        Self::with_embedder_options(data_dir, embedder, false)
    }

    /// Explicit programmatic injection with optional read-only query mode (no background indexing thread).
    pub fn with_embedder_options(
        data_dir: PathBuf,
        embedder: Arc<dyn Embedder>,
        readonly: bool,
    ) -> Arc<Self> {
        let info = embedder.info();
        let expected_model_slug = Some(info.model_slug.clone());
        let initial_status = SearchIndexStatus {
            ready: false,
            indexing: false,
            readonly,
            provider: info.provider,
            model: info.model,
            dimensions: info.dimensions,
            indexed_books: 0,
            total_books: 0,
            indexed_chunks: 0,
            last_error: None,
        };
        let engine = Arc::new(Self {
            vectors_root: data_dir.join("vectors"),
            public_site_root: None,
            enabled: true,
            readonly,
            expected_model_slug,
            embedder: RwLock::new(EmbedderSlot::Ready(embedder)),
            embedder_init_lock: Mutex::new(()),
            shards: RwLock::new(HashMap::new()),
            status: RwLock::new(initial_status),
            queue: Mutex::new(WorkerQueue {
                jobs: Vec::new(),
                busy: false,
            }),
            queue_cv: Condvar::new(),
            idle_cv: Condvar::new(),
        });
        if !readonly {
            Self::spawn_worker(Arc::clone(&engine));
        }
        engine
    }

    pub fn from_env_lazy(data_dir: PathBuf) -> Arc<Self> {
        Self::from_env_with_options(data_dir, false)
    }

    pub fn from_env_with_options(data_dir: PathBuf, readonly_flag: bool) -> Arc<Self> {
        let readonly = readonly_flag || env_flag_true("OBL_VECTOR_READONLY");
        // Runtime opt-in is independent of compile features. An existing API key
        // must never silently activate indexing or transmit book text.
        type Factory = Box<dyn Fn() -> Result<Arc<dyn Embedder>, String> + Send + Sync>;
        #[allow(unused_mut)]
        let mut config: Option<(String, String, String, usize, Factory)> = None;
        let mode = env::var("OBL_SEMANTIC").unwrap_or_default();
        match mode.trim() {
            #[cfg(feature = "semantic-local")]
            "local" => {
                let cache_dir = default_model_cache_dir(&data_dir);
                let preset = LocalModelPreset::from_env();
                config = Some((
                    "local-onnx".into(),
                    preset.display_name.into(),
                    preset.model_slug(),
                    preset.dims,
                    Box::new(move || {
                        Ok(Arc::new(LocalOnnxEmbedder::load_or_download_preset(
                            &cache_dir, preset,
                        )?))
                    }),
                ));
            }
            #[cfg(feature = "semantic-cloud")]
            "cloud" => {
                if env::var("OBL_EMBEDDING_API_KEY").ok().is_some_and(|v| !v.trim().is_empty()) {
                    let model = env::var("OBL_EMBEDDING_MODEL").ok().filter(|v| !v.trim().is_empty())
                        .unwrap_or_else(|| "text-embedding-3-small".into());
                    let slug = slugify_model("openai-compat", &model);
                    config = Some((
                        "openai-compat".into(), model, slug, 0,
                        Box::new(move || {
                            let emb = OpenAiCompatEmbedder::from_env()
                                .ok_or_else(|| "未配置云端 Embedding API key".to_string())??;
                            Ok(Arc::new(emb))
                        }),
                    ));
                }
            }
            _ => {}
        }
        let enabled = config.is_some();
        let (provider, model, expected_model_slug, dimensions, slot) = match config {
            Some((provider, model, slug, dimensions, factory)) => (
                provider, model, Some(slug), dimensions, EmbedderSlot::Lazy(factory)
            ),
            None => ("disabled".into(), String::new(), None, 0, EmbedderSlot::Disabled),
        };
        let engine = Arc::new(Self {
            // Never reuse shards made by older unrestricted builds.
            vectors_root: data_dir.join("vectors-public-v2"),
            public_site_root: Some(data_dir.join("books")),
            enabled,
            readonly,
            expected_model_slug,
            embedder: RwLock::new(slot),
            embedder_init_lock: Mutex::new(()),
            shards: RwLock::new(HashMap::new()),
            status: RwLock::new(SearchIndexStatus {
                ready: false,
                indexing: false,
                readonly,
                provider,
                model,
                dimensions,
                indexed_books: 0,
                total_books: 0,
                indexed_chunks: 0,
                last_error: None,
            }),
            queue: Mutex::new(WorkerQueue {
                jobs: Vec::new(),
                busy: false,
            }),
            queue_cv: Condvar::new(),
            idle_cv: Condvar::new(),
        });
        if enabled && !readonly {
            Self::spawn_worker(Arc::clone(&engine));
        }
        engine
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_readonly(&self) -> bool {
        self.readonly
    }

    fn book_allowed(&self, folder: &Path, book: &BookSummary) -> bool {
        if !self.enabled { return false; }
        self.public_site_root.as_ref().is_none_or(|root|
            public_site_chapters(root, folder, book).is_some())
    }

    fn current_sig(&self, folder: &Path, book: &BookSummary) -> Option<String> {
        if !self.book_allowed(folder, book) { return None; }
        compute_scoped_content_sig(folder, book, self.public_site_root.as_deref())
    }

    /// Loads pre-built `.bin` shards from disk without instantiating the embedder or running
    /// any passage inference. Tolerates cross-device file `mtime` drift while still enforcing
    /// live book visibility rules.
    pub fn load_prebuilt_shards(&self, books: &[(PathBuf, BookSummary)]) -> usize {
        if !self.enabled {
            return 0;
        }
        let Some(model_slug) = self.expected_model_slug.as_deref() else {
            return 0;
        };
        let allowed_books: Vec<&(PathBuf, BookSummary)> = books
            .iter()
            .filter(|(folder, book)| self.book_allowed(folder, book))
            .collect();
        let total = allowed_books.len();
        let mut loaded = 0usize;

        for (_, book) in &allowed_books {
            let already = self
                .shards
                .read()
                .ok()
                .map(|g| g.contains_key(&book.id))
                .unwrap_or(false);
            if already {
                loaded += 1;
                continue;
            }
            let spath = self.shard_path(model_slug, &book.id);
            if spath.is_file() && !is_symlink(&spath) {
                if let Ok(bytes) = fs::read(&spath) {
                    if let Ok(shard) =
                        BookShard::from_bytes_readonly(&book.id, model_slug, &bytes)
                    {
                        if let Ok(mut g) = self.shards.write() {
                            g.insert(book.id.clone(), Arc::new(shard));
                        }
                        loaded += 1;
                    }
                }
            }
        }

        self.refresh_status_counts(Some(total), false);
        loaded
    }

    fn ensure_embedder(&self) -> Result<Arc<dyn Embedder>, String> {
        {
            let guard = self.embedder.read().unwrap_or_else(|e| e.into_inner());
            if let EmbedderSlot::Ready(e) = &*guard {
                return Ok(Arc::clone(e));
            }
        }
        let _init_guard = self
            .embedder_init_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        {
            let guard = self.embedder.read().unwrap_or_else(|e| e.into_inner());
            if let EmbedderSlot::Ready(e) = &*guard {
                return Ok(Arc::clone(e));
            }
        }
        let built = {
            let guard = self.embedder.read().unwrap_or_else(|e| e.into_inner());
            match &*guard {
                EmbedderSlot::Ready(e) => return Ok(Arc::clone(e)),
                EmbedderSlot::Lazy(f) => f(),
                EmbedderSlot::Disabled => return Err("语义检索未启用".into()),
            }
        };
        match built {
            Ok(emb) => {
                let info = emb.info();
                {
                    let mut guard = self.embedder.write().unwrap_or_else(|e| e.into_inner());
                    *guard = EmbedderSlot::Ready(Arc::clone(&emb));
                }
                {
                    let mut st = self.status.write().unwrap_or_else(|e| e.into_inner());
                    st.provider = info.provider;
                    st.model = info.model;
                    if info.dimensions > 0 {
                        st.dimensions = info.dimensions;
                    }
                    st.last_error = None;
                }
                Ok(emb)
            }
            Err(err) => {
                if let Ok(mut st) = self.status.write() {
                    st.last_error = Some(err.clone());
                }
                Err(err)
            }
        }
    }

    fn spawn_worker(engine: Arc<Self>) {
        thread::Builder::new()
            .name("openbook-vector-indexer".to_string())
            .spawn(move || loop {
                let job = {
                    let mut q = engine.queue.lock().unwrap_or_else(|e| e.into_inner());
                    while q.jobs.is_empty() {
                        q.busy = false;
                        engine.idle_cv.notify_all();
                        q = engine.queue_cv.wait(q).unwrap_or_else(|e| e.into_inner());
                    }
                    q.busy = true;
                    q.jobs.remove(0)
                };
                match job {
                    IndexJob::SyncAll(books) => engine.process_sync_all(books),
                    IndexJob::IndexSingle(folder, book) => engine.process_single_book(folder, book),
                }
            })
            .expect("spawn vector indexer thread");
    }

    pub fn trigger_sync_all(&self, books: Vec<(PathBuf, BookSummary)>) {
        if !self.enabled { return; }
        if self.readonly {
            self.load_prebuilt_shards(&books);
            return;
        }
        let books: Vec<_> = books.into_iter().filter(|(folder, book)| self.book_allowed(folder, book)).collect();
        if books.is_empty() { return; }
        if let Ok(mut st) = self.status.write() {
            st.total_books = books.len();
            if !books.is_empty() {
                st.indexing = true;
            }
        }
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.jobs.push(IndexJob::SyncAll(books));
        q.busy = true;
        self.queue_cv.notify_one();
    }

    pub fn trigger_index_book(&self, folder: PathBuf, book: BookSummary) {
        if !self.book_allowed(&folder, &book) {
            if let Ok(mut shards) = self.shards.write() { shards.remove(&book.id); }
            return;
        }
        if self.readonly {
            return;
        }
        if let Ok(mut st) = self.status.write() {
            st.indexing = true;
        }
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.jobs.push(IndexJob::IndexSingle(folder, book));
        q.busy = true;
        self.queue_cv.notify_one();
    }

    /// Blocks until the background indexer finishes all queued jobs (useful in tests & warm-up).
    pub fn wait_idle(&self) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        while q.busy || !q.jobs.is_empty() {
            q = self.idle_cv.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn shard_path(&self, model_slug: &str, book_id: &str) -> PathBuf {
        self.vectors_root
            .join(model_slug)
            .join(format!("{}.bin", book_id))
    }

    fn refresh_status_counts(&self, total_books_hint: Option<usize>, indexing: bool) {
        let (indexed_books, indexed_chunks, dims) = {
            let guard = self.shards.read().unwrap_or_else(|e| e.into_inner());
            let books = guard.len();
            let chunks: usize = guard.values().map(|s| s.chunks.len()).sum();
            let d = guard.values().next().map(|s| s.dims).unwrap_or(0);
            (books, chunks, d)
        };
        if let Ok(mut st) = self.status.write() {
            if let Some(t) = total_books_hint {
                st.total_books = t;
            } else if indexed_books > st.total_books {
                st.total_books = indexed_books;
            }
            st.indexed_books = indexed_books;
            st.indexed_chunks = indexed_chunks;
            if dims > 0 {
                st.dimensions = dims;
            }
            st.indexing = indexing;
            st.ready = indexed_books > 0 && (!indexing || indexed_books >= st.total_books);
        }
    }

    fn process_sync_all(&self, books: Vec<(PathBuf, BookSummary)>) {
        let total = books.len();
        self.refresh_status_counts(Some(total), true);

        let emb = match self.ensure_embedder() {
            Ok(e) => e,
            Err(err) => {
                tracing::error!("Vector embedder initialization failed: {}", err);
                self.refresh_status_counts(Some(total), false);
                return;
            }
        };
        let info = emb.info();

        // Phase 1: Millisecond disk reload for all unchanged cached book shards.
        let mut pending: Vec<(u64, PathBuf, BookSummary, String)> = Vec::new();
        for (folder, book) in books {
            if !self.book_allowed(&folder, &book) { continue; }
            let Some(sig) = self.current_sig(&folder, &book) else { continue; };

            // Already up-to-date in memory?
            let in_mem_fresh = self
                .shards
                .read()
                .ok()
                .and_then(|g| g.get(&book.id).map(|s| s.content_sig == sig))
                .unwrap_or(false);
            if in_mem_fresh {
                continue;
            }

            let spath = self.shard_path(&info.model_slug, &book.id);
            if spath.is_file() {
                if let Ok(bytes) = fs::read(&spath) {
                    if let Ok(shard) =
                        BookShard::from_bytes(&book.id, &info.model_slug, &sig, &bytes)
                    {
                        if let Ok(mut g) = self.shards.write() {
                            g.insert(book.id.clone(), Arc::new(shard));
                        }
                        continue;
                    }
                }
            }

            let est_bytes = estimate_book_bytes(&folder);
            pending.push((est_bytes, folder, book, sig));
        }

        // Update immediately so cached books are visible right away!
        self.refresh_status_counts(Some(total), !pending.is_empty());

        // Phase 2: Sort unindexed books smallest-to-largest and index incrementally.
        pending.sort_by_key(|(sz, _, _, _)| *sz);
        for (_, folder, book, sig) in pending {
            if let Err(err) = self.index_and_persist_book(&emb, &folder, &book, &sig) {
                tracing::error!("Failed to vectorize book {}: {}", book.title, err);
                if let Ok(mut st) = self.status.write() {
                    st.last_error = Some(format!("《{}》向量化失败：{}", book.title, err));
                }
            }
            self.refresh_status_counts(Some(total), true);
        }

        self.refresh_status_counts(Some(total), false);
    }

    fn process_single_book(&self, folder: PathBuf, book: BookSummary) {
        if !self.book_allowed(&folder, &book) { return; }
        let emb = match self.ensure_embedder() {
            Ok(e) => e,
            Err(err) => {
                tracing::error!("Vector embedder initialization failed: {}", err);
                self.refresh_status_counts(None, false);
                return;
            }
        };
        let Some(sig) = self.current_sig(&folder, &book) else { return; };
        if let Err(err) = self.index_and_persist_book(&emb, &folder, &book, &sig) {
            tracing::error!("Failed to vectorize uploaded book {}: {}", book.title, err);
            if let Ok(mut st) = self.status.write() {
                st.last_error = Some(format!("《{}》向量化失败：{}", book.title, err));
            }
        }
        self.refresh_status_counts(None, false);
    }

    fn index_and_persist_book(
        &self,
        emb: &Arc<dyn Embedder>,
        folder: &Path,
        book: &BookSummary,
        sig: &str,
    ) -> Result<(), String> {
        if !self.book_allowed(folder, book) { return Ok(()); }
        let permitted = self.public_site_root.as_ref().and_then(|root| public_site_chapters(root, folder, book));
        if self.public_site_root.is_some() && permitted.is_none() { return Ok(()); }
        let pairs = build_book_chunks_with_scope(folder, book, permitted.as_ref());
        if pairs.is_empty() {
            return Ok(());
        }
        let (metas, texts): (Vec<ChunkMeta>, Vec<String>) = pairs.into_iter().unzip();

        let mut flat_vecs: Vec<f32> = Vec::new();
        let mut dims: usize = 0;

        // Process in manageable chunks of 64 so query priority checks happen frequently.
        for slice in texts.chunks(64) {
            if !self.book_allowed(folder, book) || self.public_site_root.as_ref().is_some_and(|root|
                public_site_chapters(root, folder, book) != permitted) { return Ok(()); }
            let batch_vecs = emb.embed_passages(slice)?;
            for v in batch_vecs {
                if dims == 0 {
                    dims = v.len();
                } else if v.len() != dims {
                    return Err("模型返回的向量维度前后不一致".to_string());
                }
                flat_vecs.extend_from_slice(&v);
            }
        }

        if dims == 0 {
            return Err("未生成有效向量".to_string());
        }

        if !self.book_allowed(folder, book) || self.public_site_root.as_ref().is_some_and(|root|
            public_site_chapters(root, folder, book) != permitted) { return Ok(()); }
        let info = emb.info();
        let shard = BookShard {
            book_id: book.id.clone(),
            content_sig: sig.to_string(),
            dims,
            chunks: metas,
            vectors: flat_vecs,
        };
        let bytes = shard.to_bytes(&info.model, &info.model_slug)?;
        let spath = self.shard_path(&info.model_slug, &book.id);
        atomic_write_bytes(&spath, &bytes)
            .map_err(|e| format!("写入向量分片失败：{}", e))?;

        if let Ok(mut g) = self.shards.write() {
            g.insert(book.id.clone(), Arc::new(shard));
        }
        if let Ok(mut st) = self.status.write() {
            if info.dimensions > 0 {
                st.dimensions = info.dimensions;
            } else {
                st.dimensions = dims;
            }
            st.last_error = None;
        }
        Ok(())
    }

    pub fn status(&self) -> SearchIndexStatus {
        self.status
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn public_status(&self) -> SearchIndexStatus {
        let mut status = self.status();
        status.model.clear();
        if status.last_error.is_some() { status.last_error = Some("语义检索暂不可用".into()); }
        status
    }

    /// Pure semantic vector cosine-similarity Top-K search with strict visibility & tag isolation.
    pub fn search(
        &self,
        visible_candidates: &[(PathBuf, BookSummary)],
        query: &str,
        required_tags: &[String],
        shelf_filter: Option<&str>,
        limit: Option<usize>,
        content_only: bool,
    ) -> Result<VectorSearchResponse, ApiError> {
        if !self.enabled {
            return Err(ApiError::new(http::StatusCode::SERVICE_UNAVAILABLE, "语义检索未启用，请使用精确搜索"));
        }
        let q_trimmed = query.trim().to_string();
        let norm_tags: Vec<String> = required_tags.iter().take(12)
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty()).collect();
        let top_k = limit
            .unwrap_or(DEFAULT_SEARCH_LIMIT)
            .clamp(1, MAX_SEARCH_LIMIT);

        // Strictly filter visible candidates by shelf & required tags BEFORE touching any vectors.
        let eligible: Vec<(&PathBuf, &BookSummary)> = visible_candidates
            .iter()
            .filter(|(folder, book)| self.book_allowed(folder, book))
            .map(|(folder, book)| (folder, book))
            .filter(|(_, book)| {
                if let Some(sh) = shelf_filter {
                    if sh == "local" && !book.local {
                        return false;
                    }
                    if sh == "site" && book.local {
                        return false;
                    }
                }
                if !norm_tags.is_empty() && !norm_tags.iter().all(|t| book.public_tags.contains(t)) {
                    return false;
                }
                true
            })
            .collect();

        let status_now = self.public_status();

        if q_trimmed.is_empty() {
            let ids: Vec<String> = eligible.iter().map(|(_, b)| b.id.clone()).collect();
            let count = ids.len();
            return Ok(VectorSearchResponse {
                mode: "semantic".to_string(),
                query: String::new(),
                tags: norm_tags,
                matched_book_ids: ids.clone(),
                book_ids: ids,
                total_books: count,
                total_hits: 0,
                hits: Vec::new(),
                index_status: status_now,
                message: None,
            });
        }

        if self.readonly && !eligible.is_empty() {
            let owned_eligible: Vec<(PathBuf, BookSummary)> = eligible
                .iter()
                .map(|(f, b)| ((*f).clone(), (*b).clone()))
                .collect();
            self.load_prebuilt_shards(&owned_eligible);
        }

        // Check how many eligible books currently have indexed shards.
        let ready_eligible_count = {
            let guard = self.shards.read().unwrap_or_else(|e| e.into_inner());
            eligible
                .iter()
                .filter(|(folder, b)| {
                    guard.get(&b.id).is_some_and(|shard| {
                        self.readonly
                            || self
                                .current_sig(folder, b)
                                .is_some_and(|sig| sig == shard.content_sig)
                    })
                })
                .count()
        };

        if ready_eligible_count == 0 {
            let msg = if self.readonly {
                if eligible.is_empty() {
                    "当前筛选条件下暂无可检索书籍".to_string()
                } else {
                    "只读语义模式未找到预建向量分片，请先用 index-vectors 预建并拷入分片目录"
                        .to_string()
                }
            } else if status_now.indexing {
                "向量索引构建中，请稍候".to_string()
            } else if let Some(err) = &status_now.last_error {
                format!("向量索引暂不可用：{}", err)
            } else if eligible.is_empty() {
                "当前筛选条件下暂无可检索书籍".to_string()
            } else {
                "向量索引构建中，请稍候".to_string()
            };
            return Ok(VectorSearchResponse {
                mode: "semantic".to_string(),
                query: q_trimmed,
                tags: norm_tags,
                matched_book_ids: Vec::new(),
                book_ids: Vec::new(),
                total_books: 0,
                total_hits: 0,
                hits: Vec::new(),
                index_status: self.public_status(),
                message: Some(msg),
            });
        }

        let emb = self.ensure_embedder().map_err(|_| ApiError::internal("语义检索暂不可用"))?;
        let q_vec = emb.embed_query(&q_trimmed).map_err(|_| ApiError::internal("语义检索暂不可用"))?;
        let min_score = emb.min_score();

        // Score chunks strictly within the eligible visible books under a fast read lock.
        let mut all_hits: Vec<VectorSearchHit> = Vec::new();

        {
            let guard = self.shards.read().unwrap_or_else(|e| e.into_inner());
            for (folder, book) in &eligible {
                let Some(shard) = guard.get(&book.id) else {
                    continue;
                };
                let allowed_chapters = if self.readonly {
                    self.public_site_root
                        .as_ref()
                        .and_then(|root| public_site_chapters(root, folder, book))
                } else {
                    None
                };
                if (!self.readonly
                    && self
                        .current_sig(folder, book)
                        .is_none_or(|sig| sig != shard.content_sig))
                    || shard.dims != q_vec.len()
                    || shard.chunks.is_empty()
                {
                    continue;
                }

                // Keep top MAX_HITS_PER_BOOK chunks for this book.
                let mut per_book: Vec<(usize, f32)> = Vec::new();
                for (idx, meta) in shard.chunks.iter().enumerate() {
                    if (content_only && meta.side == "overview")
                        || allowed_chapters.as_ref().is_some_and(|chapters| !chapters.contains(&meta.chapter_id))
                    {
                        continue;
                    }
                    let offset = idx * shard.dims;
                    let cvec = &shard.vectors[offset..offset + shard.dims];
                    let score = dot_product(&q_vec, cvec).clamp(0.0, 1.0);
                    if score < min_score {
                        continue;
                    }
                    per_book.push((idx, score));
                }

                per_book.sort_by(|a, b| b.1.total_cmp(&a.1));

                for (idx, score) in per_book.into_iter().take(MAX_HITS_PER_BOOK) {
                    let meta = &shard.chunks[idx];
                    all_hits.push(VectorSearchHit {
                        score,
                        book_id: book.id.clone(),
                        book_title: book.title.clone(),
                        book_author: book.author.clone(),
                        isbn: String::new(),
                        local: book.local,
                        tags: book.public_tags.clone(),
                        chapter_id: meta.chapter_id.clone(),
                        chapter_title: meta.chapter_title.clone(),
                        block_id: meta.block_id.clone(),
                        side: meta.side.clone(),
                        snippet: meta.excerpt.clone(),
                    });
                }
            }
        }

        all_hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Keep only hits within a sensible semantic relevance band relative to the top match
        // (while always keeping at least top hits above min_score) so unfocused noise does not flood results.
        if let Some(best_score) = all_hits.first().map(|h| h.score) {
            let dynamic_floor = (best_score - 0.08).max(min_score);
            all_hits.retain(|h| h.score >= dynamic_floor);
        }
        all_hits.truncate(top_k);

        // Derive matched_book_ids directly from returned Top-K hits in best-score descending order,
        // keeping summary counts, hit cards, and shelf cards 100% consistent.
        let mut matched_book_ids: Vec<String> = Vec::new();
        for hit in &all_hits {
            if !matched_book_ids.contains(&hit.book_id) {
                matched_book_ids.push(hit.book_id.clone());
            }
        }
        let total_books = matched_book_ids.len();
        let total_hits = all_hits.len();

        let status_after = self.public_status();
        let message = if status_after.indexing {
            Some(format!(
                "向量索引仍在后台构建中（已就绪 {}/{} 本），当前结果基于已就绪书籍",
                status_after.indexed_books, status_after.total_books
            ))
        } else {
            None
        };

        Ok(VectorSearchResponse {
            mode: "semantic".to_string(),
            query: q_trimmed,
            tags: norm_tags,
            matched_book_ids: matched_book_ids.clone(),
            book_ids: matched_book_ids,
            total_books,
            total_hits,
            hits: all_hits,
            index_status: status_after,
            message,
        })
    }
}

#[cfg(test)]
mod privacy_tests {
    use super::*;

    #[cfg(not(any(feature = "semantic-local", feature = "semantic-cloud")))]
    #[test]
    fn default_build_never_starts_semantic_indexer() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = VectorEngine::from_env_lazy(tmp.path().into());
        assert!(!engine.enabled());
        engine.trigger_sync_all(vec![]);
        engine.wait_idle();
        assert_eq!(engine.status().provider, "disabled");
        assert!(!engine.status().indexing);
        assert!(!tmp.path().join("vectors-public").exists());
        assert!(engine.search(&[], "test query", &[], None, None, false).is_err());
    }

    #[test]
    fn only_currently_published_listed_site_chapters_can_be_embedded() {
        let tmp = tempfile::tempdir().unwrap();
        let books = tmp.path().join("books");
        let folder = books.join("demo");
        fs::create_dir_all(folder.join("数据/原文")).unwrap();
        let metadata = serde_json::json!({
            "id":"demo","title":"Public","author":"","edition":"V1","public":true,
            "start":"C1","color":0,"count":1,"toc":[{"id":"C1","title":"Listed","order":1}],
            "tags":["HIDDEN_LEGACY_TAG"],"public_tags":["公开主题"]
        });
        fs::write(folder.join("book.json"), serde_json::to_vec(&metadata).unwrap()).unwrap();
        for (id, text) in [("C1", "allowed public text"), ("HIDDEN", "do not send hidden text")] {
            fs::write(folder.join(format!("数据/原文/{id}.json")),
                serde_json::to_vec(&serde_json::json!([{"id":"B1","kind":"paragraph","text":text}])).unwrap()).unwrap();
        }
        let stored = crate::store::load_site_book_stored(&folder).unwrap();
        let book = crate::store::site_summary_from_stored(&folder, &stored);
        let allowed = public_site_chapters(&books, &folder, &book).unwrap();
        assert_eq!(allowed, HashSet::from(["C1".into()]));
        let chunks = build_book_chunks_with_scope(&folder, &book, Some(&allowed));
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|(_, text)| !text.contains("do not send hidden text") && !text.contains("HIDDEN_LEGACY_TAG")));
        assert!(chunks.iter().any(|(_, text)| text.contains("公开主题")));
        let mut unpublished = metadata.clone();
        unpublished["public"] = serde_json::json!(false);
        fs::write(folder.join("book.json"), serde_json::to_vec(&unpublished).unwrap()).unwrap();
        assert!(public_site_chapters(&books, &folder, &book).is_none());
        assert!(public_site_chapters(&tmp.path().join("different"), &folder, &book).is_none());
    }
    #[test]
    fn local_model_presets_have_expected_config_and_isolated_slugs() {
        let e5 = LocalModelPreset::parse("");
        assert_eq!(e5.key, "multilingual-e5-small");
        assert_eq!(e5.dims, 384);
        assert_eq!(e5.pooling, PoolingKind::Mean);
        assert_eq!(e5.query_prefix, "query: ");
        assert_eq!(e5.passage_prefix, "passage: ");
        assert_eq!(
            e5.model_slug(),
            slugify_model("local-onnx", "intfloat-multilingual-e5-small-qint8")
        );

        let bge = LocalModelPreset::parse("bge-small-zh");
        assert_eq!(bge.key, "bge-small-zh");
        assert_eq!(bge.dims, 512);
        assert_eq!(bge.pooling, PoolingKind::Cls);
        assert_eq!(bge.pad_token_id, 0);
        assert!(!bge.query_prefix.is_empty());
        assert!(bge.passage_prefix.is_empty());
        assert_eq!(
            bge.model_slug(),
            slugify_model("local-onnx", "baai-bge-small-zh-v1-5-qint8")
        );
        assert_ne!(e5.model_slug(), bge.model_slug());

        // Aliases resolve cleanly; unknown falls back to default E5 preset.
        assert_eq!(LocalModelPreset::parse("BAAI/bge-small-zh-v1.5").key, "bge-small-zh");
        assert_eq!(LocalModelPreset::parse("unknown-preset").key, "multilingual-e5-small");
    }

    #[test]
    fn readonly_mode_loads_prebuilt_shards_tolerating_mtime_drift_without_embedding_passages() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingEmbedder {
            passage_calls: AtomicUsize,
            query_calls: AtomicUsize,
        }
        impl Embedder for CountingEmbedder {
            fn info(&self) -> EmbedderInfo {
                EmbedderInfo {
                    provider: "test".into(),
                    model: "counting-v1".into(),
                    model_slug: slugify_model("test", "counting-v1"),
                    dimensions: 4,
                }
            }
            fn min_score(&self) -> f32 {
                0.5
            }
            fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
                self.passage_calls.fetch_add(1, Ordering::SeqCst);
                Ok(texts
                    .iter()
                    .map(|t| {
                        if t.contains("量子") {
                            vec![1.0, 0.0, 0.0, 0.0]
                        } else {
                            vec![0.0, 1.0, 0.0, 0.0]
                        }
                    })
                    .collect())
            }
            fn embed_query(&self, query: &str) -> Result<Vec<f32>, String> {
                self.query_calls.fetch_add(1, Ordering::SeqCst);
                if query.contains("量子") {
                    Ok(vec![1.0, 0.0, 0.0, 0.0])
                } else {
                    Ok(vec![0.0, 1.0, 0.0, 0.0])
                }
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let books_root = tmp.path().join("books");
        let folder = books_root.join("physics-demo");
        fs::create_dir_all(folder.join("数据/原文")).unwrap();
        let metadata = serde_json::json!({
            "id": "physics-demo",
            "title": "量子导论",
            "author": "测试作者",
            "edition": "V1",
            "public": true,
            "start": "C1",
            "color": 0,
            "count": 1,
            "toc": [{"id": "C1", "title": "第一章", "order": 1}],
            "public_tags": ["物理"]
        });
        fs::write(folder.join("book.json"), serde_json::to_vec(&metadata).unwrap()).unwrap();
        let ch_path = folder.join("数据/原文/C1.json");
        fs::write(
            &ch_path,
            serde_json::to_vec(&serde_json::json!([
                {"id": "B1", "kind": "paragraph", "text": "量子力学描述微观粒子的波粒二象性与叠加态。"}
            ]))
            .unwrap(),
        )
        .unwrap();

        let stored = crate::store::load_site_book_stored(&folder).unwrap();
        let book = crate::store::site_summary_from_stored(&folder, &stored);

        // 1. Pre-build offline shard into data_dir/vectors
        let builder_emb = Arc::new(CountingEmbedder {
            passage_calls: AtomicUsize::new(0),
            query_calls: AtomicUsize::new(0),
        });
        let report = build_offline_shards(
            &tmp.path().join("vectors"),
            builder_emb.clone(),
            &[(folder.clone(), book.clone())],
            Some(&books_root),
        )
        .unwrap();
        assert_eq!(report.indexed_books, 1);
        assert!(report.total_chunks >= 2);
        assert_eq!(builder_emb.passage_calls.load(Ordering::SeqCst), 1);

        // 2. Simulate cross-device transfer changing chapter file mtime/size slightly
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut ch_bytes = fs::read(&ch_path).unwrap();
        ch_bytes.push(b'\n');
        fs::write(&ch_path, &ch_bytes).unwrap();

        // 3. Load in read-only engine: zero passage embeddings, single query embedding works!
        let ro_emb = Arc::new(CountingEmbedder {
            passage_calls: AtomicUsize::new(0),
            query_calls: AtomicUsize::new(0),
        });
        let ro_engine =
            VectorEngine::with_embedder_options(tmp.path().to_path_buf(), ro_emb.clone(), true);
        assert!(ro_engine.is_readonly());
        assert!(ro_engine.status().readonly);

        ro_engine.trigger_sync_all(vec![(folder.clone(), book.clone())]);
        ro_engine.trigger_index_book(folder.clone(), book.clone());
        assert_eq!(ro_emb.passage_calls.load(Ordering::SeqCst), 0);
        assert!(ro_engine.status().ready);
        assert!(!ro_engine.status().indexing);

        let candidates = [(folder, book)];
        let resp = ro_engine
            .search(&candidates, "量子叠加态", &[], None, None, false)
            .unwrap();
        assert_eq!(resp.matched_book_ids, vec!["physics-demo".to_string()]);
        assert!(resp.hits.iter().any(|hit| hit.side == "overview"));
        let passages = ro_engine
            .search(&candidates, "量子叠加态", &[], None, None, true)
            .unwrap();
        assert_eq!(passages.hits.len(), 1);
        assert_eq!(passages.hits[0].block_id, "B1");
        assert_ne!(passages.hits[0].side, "overview");
        assert_eq!(ro_emb.passage_calls.load(Ordering::SeqCst), 0);
        assert_eq!(ro_emb.query_calls.load(Ordering::SeqCst), 2);
    }
}
