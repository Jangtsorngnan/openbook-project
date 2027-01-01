#[cfg(feature = "mobile-ipc")]
pub(crate) mod package;
mod protocol;
#[cfg(test)]
mod tests;

use crate::AppState;
use crate::routes::{api_error_response, is_personal_request};
use crate::store::{
    ApiError, BookMeta, BookSummary, atomic_write_bytes, atomic_write_json, canonical_inside,
    chapter_paths, is_symlink, legacy_rows, load_json, load_json_typed, local_meta, local_summary,
    raw_blocks,
};
use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use protocol::{
    Catalog, Entry, Manifest, OFFICIAL_URL, SourceHttp, catalog_url, digest, parse_catalog,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_SOURCES: usize = 32;
const MAX_COPIES: usize = 300;
const MAX_INSTALLED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const PAGE_SIZE: usize = 40;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum SourceKind {
    Official,
    Community,
    Custom,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum SourceStatus {
    #[default]
    Active,
    Disabled,
}

#[derive(Clone, Deserialize, Serialize)]
struct Source {
    id: String,
    name: String,
    url: String,
    kind: SourceKind,
    #[serde(default)]
    category: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    status: SourceStatus,
    #[serde(skip)]
    stale: bool,
}

impl Source {
    fn builtin() -> Result<Self, ApiError> {
        Self::new("公版书库", OFFICIAL_URL, SourceKind::Official)
    }

    fn new(name: &str, url: &str, kind: SourceKind) -> Result<Self, ApiError> {
        let name = name.trim();
        let url = catalog_url(url)?.to_string();
        if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
            return Err(ApiError::bad_request("请输入有效的书库名称"));
        }
        Ok(Self {
            id: digest(url.as_bytes()),
            name: name.into(),
            url,
            kind,
            category: String::new(),
            description: String::new(),
            status: SourceStatus::Active,
            stale: false,
        })
    }

    fn directory_value(&self, builtin_id: &str) -> Value {
        let mut value = json!({"id":self.id,"name":self.name,"url":self.url,"kind":self.kind,
            "category":self.category,"description":self.description,"status":self.status});
        if self.stale { value["stale"] = json!(true); }
        if self.id == builtin_id {
            value["transport_url"] = json!("/api/public-library/catalog.json");
        }
        value
    }
}

#[derive(Deserialize)]
pub struct SourceInput {
    name: String,
    url: String,
}

#[derive(Deserialize)]
struct ConfiguredSource {
    #[serde(flatten)]
    input: SourceInput,
    kind: SourceKind,
    #[serde(default)]
    category: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    status: SourceStatus,
}

impl ConfiguredSource {
    fn into_source(self) -> Result<Source, ApiError> {
        if self.kind == SourceKind::Custom {
            return Err(ApiError::bad_request("配置的书库须为 official 或 community"));
        }
        let mut source = Source::new(&self.input.name, &self.input.url, self.kind)?;
        let category = self.category.trim();
        let description = self.description.trim();
        if category.chars().count() > 40 || description.chars().count() > 160
            || category.chars().any(char::is_control) || description.chars().any(char::is_control) {
            return Err(ApiError::bad_request("书库分类或简介无效"));
        }
        source.category = category.to_owned();
        source.description = description.to_owned();
        source.status = self.status;
        Ok(source)
    }
}

const ROOT_MAX: usize = 64 * 1024;
const ROOT_TTL_MS: u64 = 5 * 60 * 1000;
const ROOT_RETRY: Duration = Duration::from_secs(60);

#[derive(Deserialize, Serialize)]
struct PublicRootCache {
    fetched_at: u64,
    root: Value,
}

fn root_attempts() -> &'static std::sync::Mutex<HashMap<PathBuf, Instant>> {
    static ATTEMPTS: OnceLock<std::sync::Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
    ATTEMPTS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
        .min(u64::MAX as u128) as u64
}

fn parse_root(value: &Value) -> Result<Vec<Source>, ApiError> {
    let bad = || ApiError::bad_request("官方书库登记根格式无效");
    if value.get("schema").and_then(Value::as_u64) != Some(1)
        || !value.get("revision").and_then(Value::as_str).is_some_and(protocol::safe_root_revision) {
        return Err(bad());
    }
    let rows = value.get("sources").and_then(Value::as_array).ok_or_else(bad)?;
    if rows.len() >= MAX_SOURCES { return Err(bad()); }
    let builtin = Source::builtin()?.id;
    let mut seen = BTreeSet::new();
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.get("id").and_then(Value::as_str).ok_or_else(bad)?;
        let url = row.get("url").and_then(Value::as_str).ok_or_else(bad)?;
        for (field, limit) in [("name",120), ("category",40), ("description",160)] {
            let text = row.get(field).and_then(Value::as_str).ok_or_else(bad)?;
            if text.chars().count() > limit || text.chars().any(char::is_control)
                || (field == "name" && (text.trim().is_empty() || text.trim().len() > 120)) {
                return Err(bad());
            }
        }
        if row.get("status").and_then(Value::as_str).is_none() { return Err(bad()); }
        let input: ConfiguredSource = serde_json::from_value(row.clone()).map_err(|_| bad())?;
        let source = input.into_source()?;
        if source.id != id || source.url != url || source.id == builtin || !seen.insert(source.id.clone()) {
            return Err(bad());
        }
        entries.push(source);
    }
    Ok(entries)
}

fn root_header(response: &mut Response, mode: &str, timestamp: Option<u64>) {
    response.headers_mut().insert("x-openbook-registry", axum::http::HeaderValue::from_str(mode).expect("fixed registry mode"));
    if let Some(timestamp) = timestamp {
        if let Ok(value) = axum::http::HeaderValue::from_str(&timestamp.to_string()) {
            response.headers_mut().insert("x-openbook-registry-time", value);
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Copy {
    source_id: String,
    source_name: String,
    title: String,
    generation: String,
    revision: String,
    edition: String,
    receipt: String,
    bytes: u64,
}

#[derive(Default, Deserialize, Serialize)]
struct Registry {
    custom: Vec<Source>,
    hidden: BTreeSet<String>,
    copies: BTreeMap<String, Copy>,
}

pub struct Library {
    root: PathBuf,
    operations: tokio::sync::Mutex<()>,
    pub(crate) files: RwLock<()>,
    #[cfg(test)]
    fixture: Option<reqwest::Url>,
}

fn disk_error(_: io::Error) -> ApiError {
    ApiError::internal("书库缓存读写失败，请检查本机存储")
}

fn read_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, ApiError> {
    match fs::read(path) {
        Ok(data) => {
            serde_json::from_slice(&data).map_err(|_| ApiError::internal("书库设置文件格式无效"))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(disk_error(error)),
    }
}

fn reader_id(source: &Source, book: &Entry) -> String {
    format!(
        "r{}",
        digest(format!("{}:{}", source.id, book.id).as_bytes())
    )
}

impl Library {
    pub fn new(data: &Path) -> Self {
        Self {
            root: data.join("library-downloads"),
            operations: tokio::sync::Mutex::new(()),
            files: RwLock::new(()),
            #[cfg(test)]
            fixture: None,
        }
    }

    fn registry(&self) -> Result<Registry, ApiError> {
        read_default(&self.root.join("index.json"))
    }

    fn save(&self, registry: &Registry) -> Result<(), ApiError> {
        atomic_write_json(&self.root.join("index.json"), registry).map_err(disk_error)
    }

    fn configured_path(&self) -> PathBuf {
        self.root.with_file_name("library-sources.json")
    }

    fn configured_rows(&self) -> Result<Vec<Value>, ApiError> {
        let path = self.configured_path();
        if fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
            return Err(ApiError::too_large("登记来源配置过大"));
        }
        let rows: Vec<Value> = read_default(&path)?;
        if rows.len() >= MAX_SOURCES {
            return Err(ApiError::too_large("书库来源数量超限"));
        }
        Ok(rows)
    }

    fn configured(&self) -> Result<Vec<Source>, ApiError> {
        let official_id = Source::builtin()?.id;
        let mut sources = Vec::<Source>::new();
        for row in self.configured_rows()? {
            let entry: ConfiguredSource = serde_json::from_value(row)
                .map_err(|_| ApiError::bad_request("登记来源格式无效"))?;
            let source = entry.into_source()?;
            // A legacy duplicate of the builtin cannot replace its transport.
            if source.id != official_id && !sources.iter().any(|entry| entry.id == source.id) {
                sources.push(source);
            }
        }
        Ok(sources)
    }

    fn has_config(&self) -> Result<bool, ApiError> {
        match fs::symlink_metadata(self.configured_path()) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(disk_error(e)),
        }
    }

    fn root_cache_path(&self) -> PathBuf {
        self.root.with_file_name("public-source-root-cache.json")
    }

    fn root_cache(&self) -> Option<PublicRootCache> {
        let path = self.root_cache_path();
        if path.ancestors().any(is_symlink) || fs::metadata(&path).ok()?.len() > (ROOT_MAX + 2048) as u64 { return None; }
        let mut bytes = Vec::new();
        fs::File::open(path).ok()?.take((ROOT_MAX + 2049) as u64).read_to_end(&mut bytes).ok()?;
        if bytes.len() > ROOT_MAX + 2048 { return None; }
        let cache: PublicRootCache = serde_json::from_slice(&bytes).ok()?;
        if cache.fetched_at > now_ms() || serde_json::to_vec(&cache.root).ok()?.len() > ROOT_MAX || parse_root(&cache.root).is_err() { return None; }
        Some(cache)
    }

    fn public_registration(&self) -> Result<(Vec<Source>, &'static str, Option<u64>), ApiError> {
        if self.has_config()? {
            return Ok((self.configured()?, "configured", None));
        }
        if let Some(cache) = self.root_cache() {
            let fresh = now_ms().saturating_sub(cache.fetched_at) < ROOT_TTL_MS;
            let mut rows = parse_root(&cache.root)?;
            for source in &mut rows { source.stale = !fresh; }
            return Ok((rows, if fresh { "git" } else { "cache" }, Some(cache.fetched_at)));
        }
        Ok((Vec::new(), "builtin", None))
    }

    async fn refresh_root(&self) {
        if !matches!(self.has_config(), Ok(false))
            || self.root_cache().is_some_and(|cache| now_ms().saturating_sub(cache.fetched_at) < ROOT_TTL_MS) {
            return;
        }
        // One bounded SSRF-safe acquisition at a time, without retaining DNS pins.
        // Persist the verified public directory in this deployment only. Rate-limit
        // failed lookups as well as successful requests; no user data is cached.
        static INFLIGHT: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        let Ok(_flight) = INFLIGHT.get_or_init(|| tokio::sync::Mutex::new(())).try_lock() else { return; };
        {
            let mut attempts = root_attempts().lock().unwrap_or_else(|err| err.into_inner());
            attempts.retain(|_, at| at.elapsed() < ROOT_RETRY);
            if attempts.contains_key(&self.root) || attempts.len() >= 64 { return; }
            attempts.insert(self.root.clone(), Instant::now());
        }
        #[cfg(test)]
        if self.fixture.is_none() { return; }
        let result = tokio::time::timeout(Duration::from_secs(5), async {
            let source = Source::builtin()?;
            self.http(&source).await?.public_root().await
        }).await;
        let Ok(Ok(bytes)) = result else { return; };
        let Ok(root) = serde_json::from_slice::<Value>(&bytes) else { return; };
        if parse_root(&root).is_err() || !matches!(self.has_config(), Ok(false)) { return; }
        let path = self.root_cache_path();
        if path.ancestors().any(is_symlink) { return; }
        if let Ok(data) = serde_json::to_vec(&PublicRootCache { fetched_at: now_ms(), root }) {
            if data.len() <= ROOT_MAX + 2048 { let _ = atomic_write_bytes(&path, &data); }
        }
    }

    fn sources(&self, registry: &Registry) -> Result<Vec<Source>, ApiError> {
        let official = Source::builtin()?;
        let official_id = official.id.clone();
        let mut sources = vec![official];
        let (configured, _, _) = self.public_registration()?;
        // Remote/maintainer registration and personal subscriptions each have
        // their own admission limit. A newer public root must never make a
        // previously saved private source or downloaded copy inaccessible.
        for source in configured {
            if source.status == SourceStatus::Active && !sources.iter().any(|entry| entry.id == source.id)
                && !(source.stale && registry.custom.iter().any(|entry| entry.id == source.id)) {
                sources.push(source);
            }
        }
        for source in &registry.custom {
            if !sources.iter().any(|entry| entry.id == source.id) {
                let mut local_source = source.clone();
                local_source.kind = SourceKind::Custom;
                local_source.status = SourceStatus::Active;
                local_source.stale = false;
                sources.push(local_source);
            }
        }
        // Older registries allowed hiding the default catalog. It is always
        // discoverable now; only optional sources may remain hidden.
        sources.retain(|source| source.id == official_id || !registry.hidden.contains(&source.id));
        Ok(sources)
    }

    fn source(&self, registry: &Registry, id: &str) -> Result<Source, ApiError> {
        self.sources(registry)?
            .into_iter()
            .find(|source| source.id == id)
            .ok_or_else(|| ApiError::not_found("书库来源已移除"))
    }

    fn catalog_path(&self, source: &Source) -> PathBuf {
        self.root.join("catalogs").join(&source.id)
    }

    fn catalog(&self, source: &Source) -> Result<Option<Catalog>, ApiError> {
        match fs::read(self.catalog_path(source)) {
            Ok(bytes) => parse_catalog(&bytes).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(disk_error(error)),
        }
    }

    fn copies_root(&self) -> PathBuf {
        self.root.join("copies")
    }

    /// Called under the process data lock, or while holding the library operation lock.
    pub fn recover(&self) -> Result<(), ApiError> {
        let registry = self.registry()?;
        let live: BTreeSet<_> = registry
            .copies
            .values()
            .map(|copy| copy.generation.as_str())
            .collect();
        let root = self.copies_root();
        if root.ancestors().any(is_symlink) {
            return Err(ApiError::forbidden("书库缓存目录不能是符号链接"));
        }
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(disk_error(error)),
        };
        for entry in entries {
            let entry = entry.map_err(disk_error)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if live.contains(name) || !entry.file_type().map_err(disk_error)?.is_dir() {
                continue;
            }
            let path = entry.path();
            let abandoned_stage = name.strip_prefix(".stage-").is_some_and(valid_temp_suffix);
            let verified_old_copy = name
                .strip_prefix(".copy-")
                .and_then(|rest| rest.split_once('-'))
                .is_some_and(|(receipt, suffix)| {
                    protocol::is_digest(receipt)
                        && valid_temp_suffix(suffix)
                        && unchanged_copy(&path, receipt).is_ok()
                });
            if abandoned_stage || verified_old_copy {
                fs::remove_dir_all(path).map_err(disk_error)?;
            }
        }
        Ok(())
    }

    fn snapshot(&self, record: &Copy) -> Option<PathBuf> {
        if !record.generation.starts_with(".copy-") || !protocol::simple_id(&record.generation) {
            return None;
        }
        let root = self.copies_root();
        canonical_inside(&root.join(&record.generation), &root)
    }

    fn copy_summary(&self, key: &str, record: &Copy) -> Option<(PathBuf, BookSummary)> {
        let folder = self.snapshot(record)?.join("book");
        let mut summary = local_summary(&folder, Some(&record.edition), false).ok()??;
        summary.id = key.into();
        if summary.title == "book" {
            summary.title = record.title.clone();
        }
        Some((folder, summary))
    }

    pub fn copy_sources(&self) -> BTreeMap<String, String> {
        self.registry()
            .map(|registry| {
                registry
                    .copies
                    .into_iter()
                    .map(|(id, copy)| (id, copy.source_name))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn summaries(&self) -> Vec<(PathBuf, BookSummary)> {
        let Ok(registry) = self.registry() else {
            return Vec::new();
        };
        registry
            .copies
            .iter()
            .filter_map(|(key, record)| self.copy_summary(key, record))
            .collect()
    }

    pub fn book(
        &self,
        state: &AppState,
        key: &str,
        edition: Option<&str>,
    ) -> Result<(PathBuf, BookMeta), ApiError> {
        let registry = self.registry()?;
        let record = registry
            .copies
            .get(key)
            .ok_or_else(|| ApiError::not_found("书籍副本不存在"))?;
        let folder = self
            .snapshot(record)
            .ok_or_else(|| ApiError::not_found("书籍副本不存在"))?
            .join("book");
        let mut meta = local_meta(
            &folder,
            edition.filter(|s| !s.is_empty()).or(Some(&record.edition)),
            false,
            &state.toc_cache,
        )?;
        meta.id = key.into();
        if meta.title == "book" {
            meta.title = record.title.clone();
        }
        Ok((folder, meta))
    }

    pub fn is_copy_key(key: &str) -> bool {
        key.len() == 65 && key.starts_with('r') && key[1..].bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn busy(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, ApiError> {
        self.operations
            .try_lock()
            .map_err(|_| ApiError::conflict("正在处理书库操作，请稍后重试"))
    }

    async fn http(&self, source: &Source) -> Result<SourceHttp, ApiError> {
        #[cfg(test)]
        if let Some(base) = &self.fixture {
            return Ok(SourceHttp::fixture(base, &source.url));
        }
        SourceHttp::new(&source.url).await
    }

    async fn refresh(&self, source: &Source) -> Result<(), ApiError> {
        let bytes = self.http(source).await?.catalog().await?;
        parse_catalog(&bytes)?;
        atomic_write_bytes(&self.catalog_path(source), &bytes).map_err(disk_error)
    }

    async fn download(
        &self,
        source: &Source,
        entry: &Entry,
        registry: &mut Registry,
    ) -> Result<String, ApiError> {
        let key = reader_id(source, entry);
        let previous = registry.copies.get(&key).cloned();
        let old_snapshot = previous.as_ref().and_then(|copy| self.snapshot(copy));
        let old_manifest = old_snapshot
            .as_deref()
            .zip(previous.as_ref())
            .map(|(path, copy)| unchanged_copy(path, &copy.receipt))
            .transpose()?;
        if previous
            .as_ref()
            .is_some_and(|copy| copy.revision == entry.locator.sha256)
            && old_snapshot.is_some()
        {
            return Ok(key);
        }
        if (previous.is_none() && registry.copies.len() >= MAX_COPIES)
            || entry.bytes
                > MAX_INSTALLED_BYTES.saturating_sub(
                    registry
                        .copies
                        .iter()
                        .filter(|(id, _)| **id != key)
                        .map(|(_, copy)| copy.bytes)
                        .sum::<u64>(),
                )
        {
            return Err(ApiError::too_large(
                "下载副本已达到容量上限，请先移除不用的书籍",
            ));
        }

        let remote = self.http(source).await?;
        let manifest = remote.manifest(entry).await?;
        let root = self.copies_root();
        if root.ancestors().any(is_symlink) {
            return Err(ApiError::forbidden("书库缓存目录不能是符号链接"));
        }
        fs::create_dir_all(&root).map_err(disk_error)?;
        let stage = tempfile::Builder::new()
            .prefix(".stage-")
            .tempdir_in(&root)
            .map_err(disk_error)?;
        let book = stage.path().join("book");
        let old_files: HashMap<_, _> = old_manifest
            .as_ref()
            .into_iter()
            .flat_map(|manifest| &manifest.files)
            .map(|file| (file.path.as_str(), file))
            .collect();
        for file in &manifest.files {
            let dest = book.join(&file.path);
            fs::create_dir_all(dest.parent().expect("validated relative path"))
                .map_err(disk_error)?;
            let bytes = if let Some(snapshot) = old_snapshot.as_ref().filter(|_| {
                old_files
                    .get(file.path.as_str())
                    .is_some_and(|old| old.sha256 == file.sha256 && old.bytes == file.bytes)
            }) {
                let bytes = fs::read(snapshot.join("book").join(&file.path)).map_err(disk_error)?;
                if bytes.len() as u64 != file.bytes || digest(&bytes) != file.sha256 {
                    return Err(modified_copy());
                }
                bytes
            } else {
                remote.file(entry, file).await?
            };
            let mut output = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dest)
                .map_err(disk_error)?;
            output.write_all(&bytes).map_err(disk_error)?;
            output.sync_all().map_err(disk_error)?;
        }
        validate_book(&book, &manifest)?;
        let receipt =
            serde_json::to_vec(&manifest).map_err(|_| ApiError::internal("无法保存书籍清单"))?;
        atomic_write_bytes(&stage.path().join("manifest.json"), &receipt).map_err(disk_error)?;
        let receipt = digest(&receipt);
        let suffix = stage
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(".stage-"))
            .expect("temporary directory name");
        let generation = format!(".copy-{receipt}-{suffix}");
        let target = root.join(&generation);

        let _guard = self
            .files
            .write()
            .map_err(|_| ApiError::internal("书库缓存暂不可用"))?;
        if let Some((old, copy)) = old_snapshot.as_deref().zip(previous.as_ref()) {
            unchanged_copy(old, &copy.receipt)?;
        }
        fs::rename(stage.path(), &target).map_err(disk_error)?;
        registry.copies.insert(
            key.clone(),
            Copy {
                source_id: source.id.clone(),
                source_name: source.name.clone(),
                title: entry.title.clone(),
                generation,
                revision: entry.locator.sha256.clone(),
                edition: manifest.edition,
                receipt,
                bytes: manifest.bytes,
            },
        );
        if let Err(error) = self.save(registry) {
            let _ = fs::remove_dir_all(&target);
            return Err(error);
        }
        if let Some(old) = old_snapshot {
            if let Err(error) = fs::remove_dir_all(old) {
                tracing::warn!("清理旧书籍副本失败: {error}");
            }
        }
        Ok(key)
    }

    fn remove_copy(&self, registry: &mut Registry, key: &str) -> Result<(), ApiError> {
        let _guard = self
            .files
            .write()
            .map_err(|_| ApiError::internal("书库缓存暂不可用"))?;
        let record = registry.copies.remove(key);
        let snapshot = record.as_ref().and_then(|record| self.snapshot(record));
        if let Some((path, copy)) = snapshot.as_deref().zip(record.as_ref()) {
            unchanged_copy(path, &copy.receipt)?;
        }
        self.save(registry)?;
        if let Some(path) = snapshot {
            fs::remove_dir_all(path).map_err(disk_error)?;
        }
        Ok(())
    }
}

fn valid_temp_suffix(value: &str) -> bool {
    value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn modified_copy() -> ApiError {
    ApiError::conflict("下载目录含手动修改。请先将其中的书稿另存到本机书库")
}

fn unchanged_copy(snapshot: &Path, expected_receipt: &str) -> Result<Manifest, ApiError> {
    fn verify(
        dir: &Path,
        book: &Path,
        files: &mut HashMap<PathBuf, (u64, &str)>,
    ) -> Result<(), ApiError> {
        for entry in fs::read_dir(dir).map_err(disk_error)? {
            let entry = entry.map_err(disk_error)?;
            let path = entry.path();
            let kind = entry.file_type().map_err(disk_error)?;
            if kind.is_dir() {
                verify(&path, book, files)?;
            } else {
                let (len, hash) = files
                    .remove(path.strip_prefix(book).map_err(|_| modified_copy())?)
                    .filter(|_| kind.is_file())
                    .ok_or_else(modified_copy)?;
                if entry.metadata().map_err(disk_error)?.len() != len
                    || digest(&fs::read(path).map_err(disk_error)?) != hash
                {
                    return Err(modified_copy());
                }
            }
        }
        Ok(())
    }

    let manifest_path = snapshot.join("manifest.json");
    let book = snapshot.join("book");
    if is_symlink(&manifest_path)
        || is_symlink(&book)
        || fs::read_dir(snapshot).map_err(disk_error)?.count() != 2
    {
        return Err(modified_copy());
    }
    let bytes = fs::read(&manifest_path).map_err(disk_error)?;
    if digest(&bytes) != expected_receipt {
        return Err(modified_copy());
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| modified_copy())?;
    let mut files: HashMap<_, _> = manifest
        .files
        .iter()
        .map(|file| {
            (
                PathBuf::from(&file.path),
                (file.bytes, file.sha256.as_str()),
            )
        })
        .collect();
    verify(&book, &book, &mut files)?;
    if !files.is_empty() {
        return Err(modified_copy());
    }
    Ok(manifest)
}

fn validate_book(book: &Path, manifest: &Manifest) -> Result<(), ApiError> {
    let invalid = || ApiError::bad_request("下载的书稿未通过阅读格式检查");
    let summary = local_summary(book, Some(&manifest.edition), false)?.ok_or_else(invalid)?;
    if summary.edition != manifest.edition || summary.count != manifest.chapters.len() {
        return Err(invalid());
    }
    let chapters: BTreeSet<_> = manifest.chapters.iter().map(String::as_str).collect();
    let images = RwLock::default();
    for path in chapter_paths(book) {
        let original = load_json(&path).map_err(|_| invalid())?;
        if !path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|id| chapters.contains(id))
            || raw_blocks(&original).iter().any(|block| {
                block
                    .get("level")
                    .is_some_and(|level| !level.is_null() && !level.is_number())
            })
            || !legacy_rows(&original, book, &images).iter().any(|row| {
                row.kind != "gap"
                    && (row.image.is_some()
                        || row
                            .text
                            .as_deref()
                            .is_some_and(|text| !text.trim().is_empty()))
            })
        {
            return Err(invalid());
        }
    }
    for file in &manifest.files {
        let path = Path::new(&file.path);
        if path.extension().is_some_and(|ext| ext == "json") {
            let full_path = book.join(path);
            if path
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .is_some_and(|edition| summary.editions.iter().any(|item| item == edition))
                && path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .is_some_and(|id| chapters.contains(id))
            {
                load_json_typed::<BTreeMap<String, String>>(&full_path).map_err(|_| invalid())?;
            } else {
                load_json(&full_path).map_err(|_| invalid())?;
            }
        }
    }
    Ok(())
}

fn enabled<'a>(
    state: &'a AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> Result<&'a Library, ApiError> {
    state
        .library
        .as_ref()
        .filter(|_| is_personal_request(peer, headers))
        .ok_or_else(|| ApiError::not_found("此部署未启用本机书库下载"))
}

fn reply(result: Result<Value, ApiError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => api_error_response(error),
    }
}

// Only maintainer-configured, intentionally public sources. Never consult the
// local registry, private workspace, downloaded books, or user credentials.
pub(crate) async fn public_directory(data_dir: &Path, local: Option<&Library>) -> Response {
    let fallback = Library::new(data_dir);
    let library = local.unwrap_or(&fallback);
    library.refresh_root().await;
    let result: Result<_, ApiError> = (|| {
        let builtin = Source::builtin()?;
        let builtin_id = builtin.id.clone();
        let (entries, mode, timestamp) = library.public_registration()?;
        let rows = std::iter::once(builtin).chain(entries.into_iter().filter(|s| s.status == SourceStatus::Active))
            .map(|source| source.directory_value(&builtin_id)).collect::<Vec<_>>();
        Ok((rows, mode, timestamp))
    })();
    match result {
        Ok((rows, mode, timestamp)) => {
            let mut response = Json(rows).into_response();
            root_header(&mut response, mode, timestamp);
            response
        }
        Err(error) => api_error_response(error),
    }
}

// Only authenticated maintainers may change an already-reviewed registration.
// The public listing is regenerated from the same persisted configuration;
// local copies and subscriptions are deliberately untouched.
fn public_source_admin(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    if state.auth.is_admin(headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok())) {
        Ok(())
    } else {
        Err(ApiError::forbidden("仅管理员可管理已登记的公开书库"))
    }
}

pub async fn manage_public_sources(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    reply((|| {
        public_source_admin(&state, &headers)?;
        let library = Library::new(&state.data_dir);
        let id = Source::builtin()?.id;
        Ok(json!({"sources":library.configured()?.iter().map(|s| s.directory_value(&id)).collect::<Vec<_>>() }))
    })())
}

#[derive(Deserialize)]
pub struct PublicSourceStatusInput {
    id: String,
    status: SourceStatus,
}

pub async fn set_public_source_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<PublicSourceStatusInput>,
) -> Response {
    reply((|| {
        public_source_admin(&state, &headers)?;
        let id = Source::builtin()?.id;
        if input.id == id {
            return Err(ApiError::bad_request("默认公版书库不可停用"));
        }
        let _guard = state.write_lock.lock().unwrap_or_else(|err| err.into_inner());
        let library = Library::new(&state.data_dir);
        let mut rows = library.configured_rows()?;
        let mut matched = false;
        // Validate every entry before writing; preserve any additional JSON
        // fields and alter all canonical duplicates consistently.
        for row in &mut rows {
            let entry: ConfiguredSource = serde_json::from_value(row.clone())
                .map_err(|_| ApiError::bad_request("登记来源格式无效"))?;
            let source = entry.into_source()?;
            if source.id == input.id {
                row["status"] = json!(input.status);
                matched = true;
            }
        }
        if !matched {
            return Err(ApiError::not_found("尚未登记此公开书库"));
        }
        atomic_write_json(&library.configured_path(), &rows).map_err(disk_error)?;
        Ok(json!({"ok":true,"id":input.id,"status":input.status}))
    })())
}

/// Fixed official origin only. Public file transport cannot access the workspace or custom hosts.
pub async fn public_file(AxumPath(path): AxumPath<String>) -> Response {
    let result = async {
        SourceHttp::public_resource_limit(&path)?;
        let source = Source::builtin()?;
        let http = SourceHttp::new(&source.url).await?;
        let bytes = http.public_resource(&path).await?;
        let mut response = (axum::http::StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, crate::routes::mime_for_path(Path::new(&path)))],
            bytes).into_response();
        if path.ends_with(".svg") {
            response.headers_mut().insert(axum::http::header::CONTENT_SECURITY_POLICY,
                axum::http::HeaderValue::from_static(crate::routes::SANDBOX_SVG_CSP));
        }
        Ok::<_, ApiError>(response)
    }.await;
    match result { Ok(response) => response, Err(error) => api_error_response(error) }
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let library = match enabled(&state, peer, &headers) {
        Ok(library) => library, Err(error) => return api_error_response(error),
    };
    library.refresh_root().await;
    let mut response = reply((|| {
        let registry = library.registry()?;
        let official_id = Source::builtin()?.id;
        let sources = library
            .sources(&registry)?
            .into_iter()
            .map(|source| {
                let mut value = source.directory_value(&official_id);
                value["cached"] = json!(library.catalog_path(&source).is_file());
                value["removable"] = json!(source.id != official_id);
                value
            })
            .collect::<Vec<_>>();
        let copies = registry.copies.iter().map(|(id, copy)| json!({
            "id":id,"title":copy.title,"source_id":copy.source_id,"source_name":copy.source_name,
            "bytes":copy.bytes,"available":library.snapshot(copy).is_some()
        })).collect::<Vec<_>>();
        Ok(json!({"sources":sources,"copies":copies}))
    })());
    if let Ok((_, mode, timestamp)) = library.public_registration() { root_header(&mut response, mode, timestamp); }
    response
}

pub async fn add_source(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(input): Json<SourceInput>,
) -> Response {
    reply((|| {
        let library = enabled(&state, peer, &headers)?;
        let _operation = library.busy()?;
        let mut registry = library.registry()?;
        let source = Source::new(&input.name, &input.url, SourceKind::Custom)?;
        registry.hidden.remove(&source.id);
        // Persist the user's explicit subscription even while this source is
        // offered by the public registry; a later official pause is independent.
        if source.id != Source::builtin()?.id
            && !registry.custom.iter().any(|entry| entry.id == source.id)
        {
            if registry.custom.len() >= MAX_SOURCES - 1 {
                return Err(ApiError::too_large("个人订阅数量超限"));
            }
            registry.custom.push(source.clone());
        }
        library.save(&registry)?;
        Ok(json!({"id":source.id}))
    })())
}

pub async fn remove_source(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(source_id): AxumPath<String>,
) -> Response {
    reply((|| {
        let library = enabled(&state, peer, &headers)?;
        let _operation = library.busy()?;
        let mut registry = library.registry()?;
        let source = library.source(&registry, &source_id)?;
        if source.id == Source::builtin()?.id {
            return Err(ApiError::bad_request("默认公版书库不可移除，可单独清理目录缓存"));
        }
        let was_saved = registry.custom.iter().any(|item| item.id == source.id);
        registry.custom.retain(|item| item.id != source.id);
        if !was_saved
            || library
                .sources(&registry)?
                .iter()
                .any(|item| item.id == source.id)
        {
            registry.hidden.insert(source.id.clone());
        }
        clear_file(library.catalog_path(&source))?;
        library.save(&registry)?;
        Ok(json!({"ok":true}))
    })())
}

#[derive(Deserialize)]
pub struct CatalogQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    field: String,
    #[serde(default)]
    language: String,
    #[serde(default)]
    page: usize,
}

pub async fn catalog(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(source_id): AxumPath<String>,
    Query(query): Query<CatalogQuery>,
) -> Response {
    reply((|| {
        let library = enabled(&state, peer, &headers)?;
        let registry = library.registry()?;
        let source = library.source(&registry, &source_id)?;
        let Some(catalog) = library.catalog(&source)? else {
            return Ok(json!({"cached":false,"books":[],"total":0}));
        };
        let query_text = query.q.to_lowercase();
        let mut languages = BTreeSet::new();
        let found: Vec<_> = catalog
            .books
            .iter()
            .filter(|book| {
                let mut matches_language = query.language.is_empty();
                let translations = if book.translation_languages.is_empty() {
                    book.target_language.as_slice()
                } else {
                    &book.translation_languages
                };
                for raw in book.source_language.iter().chain(translations) {
                    if let Some(code) = crate::store::normalize_language(Some(&json!(raw))) {
                        matches_language |= query.language == code;
                        languages.insert(code);
                    }
                }
                matches_language && query_text.split_whitespace().all(|word| {
                    let matches = |key: &str, value: &str| {
                        (query.field.is_empty() || query.field == "all" || query.field == key)
                            && value.to_lowercase().contains(word)
                    };
                    matches("title", &book.title) || matches("title", &book.title_original)
                        || matches("author", &book.author) || matches("source", &source.name)
                        || book.tags.iter().any(|tag| matches("tags", tag))
                })
            })
            .collect();
        let books: Vec<_> = found
            .iter()
            .skip(query.page.saturating_mul(PAGE_SIZE))
            .take(PAGE_SIZE)
            .map(|book| {
                let id = reader_id(&source, book);
                let copy = registry
                    .copies
                    .get(&id)
                    .filter(|copy| library.snapshot(copy).is_some());
                let translations = if book.translation_languages.is_empty() {
                    book.target_language.iter().collect::<Vec<_>>()
                } else {
                    book.translation_languages.iter().collect()
                };
                json!({"id":id,"book_id":book.id,"title":book.title,"author":book.author,
                "source_language":book.source_language,"translation_languages":translations,
                "cover":book.cover_path().is_some(),"bytes":book.bytes,"downloaded":copy.is_some(),
                "update":copy.is_some_and(|copy| copy.revision != book.locator.sha256),
                "available":!source.stale && book.bytes <= crate::store::OFFLINE_MAX_BOOK,
                "stale":source.stale,
                "revision":book.locator.sha256})
            })
            .collect();
        Ok(json!({"cached":true,"books":books,"total":found.len(),"page_size":PAGE_SIZE,"languages":languages}))
    })())
}

pub async fn cover(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((source_id, book_id)): AxumPath<(String, String)>,
) -> Response {
    let result = async {
        let library = enabled(&state, peer, &headers)?;
        let source = library.source(&library.registry()?, &source_id)?;
        if source.stale { return Err(ApiError::conflict("登记来源已过期，请刷新登记或主动订阅")); }
        let book = library.catalog(&source)?
            .and_then(|catalog| catalog.books.into_iter().find(|b| b.id == book_id))
            .filter(|b| b.cover_path().is_some())
            .ok_or_else(|| ApiError::not_found("无封面"))?;
        library.http(&source).await?.cover(&book).await
    }.await;
    match result {
        Ok((mime, data)) => ([
            ("content-type", mime),
            ("content-security-policy", crate::routes::SANDBOX_SVG_CSP),
        ], data).into_response(),
        Err(error) => api_error_response(error),
    }
}

pub async fn refresh(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(source_id): AxumPath<String>,
) -> Response {
    reply(
        async {
            let library = enabled(&state, peer, &headers)?;
            let _operation = library.busy()?;
            library.refresh_root().await;
            let source = library.source(&library.registry()?, &source_id)?;
            if source.stale { return Err(ApiError::conflict("登记来源已过期，请刷新登记或主动订阅")); }
            library.refresh(&source).await?;
            Ok(json!({"ok":true}))
        }
        .await,
    )
}

fn clear_file(path: PathBuf) -> Result<(), ApiError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(disk_error(error)),
    }
}

pub async fn clear_catalogs(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    reply((|| {
        let library = enabled(&state, peer, &headers)?;
        let _operation = library.busy()?;
        let root = library.root.join("catalogs");
        if root.ancestors().any(is_symlink) {
            return Err(ApiError::forbidden("书库缓存目录不能是符号链接"));
        }
        match fs::read_dir(&root) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(disk_error)?;
                    if entry.file_name().to_str().is_some_and(protocol::is_digest)
                        && entry.file_type().map_err(disk_error)?.is_file()
                    {
                        clear_file(entry.path())?;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(disk_error(error)),
        }
        library.recover()?;
        Ok(json!({"ok":true}))
    })())
}

pub async fn clear_catalog(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(source_id): AxumPath<String>,
) -> Response {
    reply((|| {
        let library = enabled(&state, peer, &headers)?;
        let _operation = library.busy()?;
        let source = library.source(&library.registry()?, &source_id)?;
        clear_file(library.catalog_path(&source))?;
        Ok(json!({"ok":true}))
    })())
}

#[derive(Deserialize)]
pub struct DownloadInput {
    revision: String,
}

pub async fn download(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((source_id, book_id)): AxumPath<(String, String)>,
    Json(input): Json<DownloadInput>,
) -> Response {
    reply(
        async {
            let library = enabled(&state, peer, &headers)?;
            let _operation = library.busy()?;
            library.refresh_root().await;
            let mut registry = library.registry()?;
            let source = library.source(&registry, &source_id)?;
            if source.stale { return Err(ApiError::conflict("登记来源已过期，请刷新登记或主动订阅")); }
            let catalog = library
                .catalog(&source)?
                .ok_or_else(|| ApiError::not_found("请先获取目录"))?;
            let book = catalog
                .books
                .iter()
                .find(|book| book.id == book_id && book.locator.sha256 == input.revision)
                .ok_or_else(|| ApiError::conflict("书目已变更，请重新查看目录"))?;
            let id = tokio::time::timeout(
                Duration::from_secs(300),
                library.download(&source, book, &mut registry),
            )
            .await
            .map_err(|_| {
                ApiError::new(axum::http::StatusCode::GATEWAY_TIMEOUT, "下载超时，请重试")
            })??;
            Ok(json!({"id":id}))
        }
        .await,
    )
}

pub async fn remove_copy(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(book_id): AxumPath<String>,
) -> Response {
    reply((|| {
        let library = enabled(&state, peer, &headers)?;
        let _operation = library.busy()?;
        if !Library::is_copy_key(&book_id) {
            return Err(ApiError::bad_request("仅可移除通过书库来源下载的副本"));
        }
        library.remove_copy(&mut library.registry()?, &book_id)?;
        Ok(json!({"ok":true}))
    })())
}
