use crate::ai::build_ssrf_safe_client;
use crate::store::{
    ApiError, OFFLINE_MAX_BOOK, OFFLINE_MAX_FILE, OFFLINE_MAX_FILES, re_chapter_id,
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::time::Duration;

pub const OFFICIAL_URL: &str =
    "https://raw.githubusercontent.com/Jangtsorngnan/openbook-public-library/main/catalog.json";
pub const MAX_CATALOG: usize = 4 * 1024 * 1024;
const MAX_BOOKS: usize = 10_000;
const MAX_MANIFEST: usize = 1024 * 1024;

pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn catalog_url(input: &str) -> Result<Url, ApiError> {
    let input = input.trim();
    if input.len() > 1024 || input.contains('\\') {
        return Err(ApiError::bad_request("书库地址无效"));
    }
    let mut url = Url::parse(input).map_err(|_| ApiError::bad_request("书库地址无效"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ApiError::bad_request(
            "请输入无查询参数、凭据或片段的公开 HTTPS 目录地址",
        ));
    }
    if matches!(url.host_str(), Some("github.com" | "gitee.com")) {
        let repo: Vec<_> = url.path().trim_matches('/').split('/').collect();
        if repo.len() == 2 && repo.iter().all(|part| simple_id(part)) {
            let name = repo[1].trim_end_matches(".git");
            if !simple_id(name) {
                return Err(ApiError::bad_request("书库仓库名无效"));
            }
            let address = if url.host_str() == Some("github.com") {
                format!("https://raw.githubusercontent.com/{}/{}/main/catalog.json",
                        repo[0].to_ascii_lowercase(), name.to_ascii_lowercase())
            } else {
                format!("https://gitee.com/{}/{}/raw/main/catalog.json", repo[0], name)
            };
            return Url::parse(&address)
                .map_err(|_| ApiError::bad_request("书库地址无效"));
        }
    }
    if url.path_segments().and_then(|mut parts| parts.next_back()) != Some("catalog.json") {
        return Err(ApiError::bad_request(
            "请输入以 catalog.json 结尾的 HTTPS 原始文件地址",
        ));
    }
    if url.host_str() == Some("raw.githubusercontent.com") {
        let raw: Vec<_> = url
            .path_segments()
            .into_iter()
            .flatten()
            .map(str::to_owned)
            .collect();
        if raw.len() >= 4 {
            let owner = raw[0].to_ascii_lowercase();
            let repo = raw[1].to_ascii_lowercase();
            // Keep the ref and any nested directory byte-for-byte.
            let tail = raw[2..].join("/");
            url.set_path(&format!("/{owner}/{repo}/{tail}"));
        }
    }
    Ok(url)
}

pub fn simple_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 120
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && value != "."
        && value != ".."
}

fn safe_part(part: &str) -> bool {
    if part.is_empty()
        || part.len() > 180
        || part.starts_with('.')
        || part.ends_with(['.', ' '])
        || part
            .chars()
            .any(|c| c.is_control() || "<>:\"\\|?*%#".contains(c))
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
}

pub(super) fn safe_root_revision(revision: &str) -> bool {
    revision.chars().count() <= 120 && safe_part(revision)
}

pub(super) fn safe_path(path: &str) -> bool {
    path.len() <= 600 && path.split('/').count() <= 12 && path.split('/').all(safe_part)
}

#[derive(Deserialize)]
pub struct Catalog {
    pub schema: u32,
    pub books: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
pub struct Entry {
    pub id: String,
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub title_original: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    cover: serde_json::Value,
    #[serde(default)]
    pub source_language: Option<String>,
    #[serde(default)]
    pub target_language: Option<String>,
    #[serde(default)]
    pub translation_languages: Vec<String>,
    pub bytes: u64,
    pub locator: Locator,
}

impl Entry {
    // Older directories omit the cover or use a boolean. A bad optional
    // preview must neither reject the book nor become a free-form URL.
    pub fn cover_path(&self) -> Option<&str> {
        let path = self.cover.as_str()?;
        let ext = path.strip_prefix("数据/资源/封面.")?;
        crate::store::COVER_EXTS.contains(&ext).then_some(path)
    }
}

#[derive(Deserialize, Serialize)]
pub struct Locator {
    kind: String,
    manifest: String,
    pub sha256: String,
}

pub fn parse_catalog(data: &[u8]) -> Result<Catalog, ApiError> {
    let catalog: Catalog =
        serde_json::from_slice(data).map_err(|_| ApiError::bad_request("书库目录格式无效"))?;
    if catalog.schema != 1 || catalog.books.len() > MAX_BOOKS {
        return Err(ApiError::bad_request("书库目录版本不受支持或书目过多"));
    }
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for book in &catalog.books {
        if !simple_id(&book.id)
            || !ids.insert(&book.id)
            || !safe_path(&book.path)
            || !paths.insert(book.path.to_lowercase())
            || book.title.trim().is_empty()
            || book.title.len() > 480
            || book.author.len() > 480
            || book.title_original.len() > 480
            || book.tags.len() > 80
            || book.tags.iter().any(|tag| tag.len() > 160)
            || book.translation_languages.len() > 50
            || !is_digest(&book.locator.sha256)
            || book.locator.kind != "repo-relative"
            || book.locator.manifest != format!("{}/manifest.json", book.path)
        {
            return Err(ApiError::bad_request("目录包含无效或重复的书目"));
        }
    }
    Ok(catalog)
}

#[derive(Deserialize, Serialize)]
pub struct Manifest {
    pub(super) schema: u32,
    pub(super) id: String,
    pub edition: String,
    pub chapters: Vec<String>,
    pub bytes: u64,
    pub files: Vec<ManifestFile>,
}

#[derive(Deserialize, Serialize)]
pub struct ManifestFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Manifest {
    pub fn validate(&self, book: &Entry) -> Result<(), ApiError> {
        if self.id != book.id || self.bytes != book.bytes {
            return Err(ApiError::bad_request("清单与目录不符"));
        }
        self.validate_files()
    }

    pub(super) fn validate_files(&self) -> Result<(), ApiError> {
        let invalid = || ApiError::bad_request("书籍清单与目录或文件规范不符");
        if self.schema != 1
            || !safe_part(&self.edition)
            || self.chapters.is_empty()
            || self.chapters.len() > OFFLINE_MAX_FILES
            || self.files.len() > OFFLINE_MAX_FILES
        {
            return Err(invalid());
        }
        let mut paths = HashSet::new();
        let mut total = 0;
        for file in &self.files {
            if !safe_path(&file.path)
                || !file.path.starts_with("数据/")
                || !paths.insert(file.path.to_lowercase())
                || !is_digest(&file.sha256)
            {
                return Err(invalid());
            }
            if file.bytes > OFFLINE_MAX_FILE {
                return Err(ApiError::too_large("单文件超过 32 MiB"));
            }
            total += file.bytes;
        }
        if total > OFFLINE_MAX_BOOK {
            return Err(ApiError::too_large("单书超过 160 MiB"));
        }
        let mut chapters = HashSet::new();
        if total != self.bytes
            || !self.chapters.iter().all(|id| {
                re_chapter_id().is_match(id)
                    && chapters.insert(id.to_lowercase())
                    && paths.contains(&format!("数据/原文/{}.json", id.to_lowercase()))
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub struct SourceHttp {
    client: Client,
    catalog: Url,
}

impl SourceHttp {
    #[cfg(test)]
    pub fn fixture(base: &Url, source: &str) -> Self {
        let source = Url::parse(source).unwrap();
        Self {
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            catalog: base.join(source.path()).unwrap(),
        }
    }

    pub async fn new(catalog: &str) -> Result<Self, ApiError> {
        let (client, catalog) = tokio::time::timeout(
            Duration::from_secs(10),
            build_ssrf_safe_client(catalog, false, Duration::from_secs(30)),
        )
        .await
        .map_err(|_| remote_error("解析书库地址超时"))??;
        Ok(Self { client, catalog })
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.catalog.clone();
        url.path_segments_mut()
            .expect("validated HTTPS URL")
            .pop()
            .extend(path.split('/'));
        url
    }

    async fn get(&self, url: Url, limit: usize) -> Result<Vec<u8>, ApiError> {
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| remote_error("连接书库失败"))?;
        if !response.status().is_success() {
            return Err(remote_error(format!(
                "书库请求失败（HTTP {}）",
                response.status().as_u16()
            )));
        }
        if response
            .content_length()
            .is_some_and(|length| length > limit as u64)
        {
            return Err(ApiError::too_large("书库文件超过大小上限"));
        }
        let mut data = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| remote_error("下载中断，请重试"))?
        {
            if chunk.len() > limit - data.len() {
                return Err(ApiError::too_large("书库文件超过大小上限"));
            }
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    }

    pub fn public_resource_limit(path: &str) -> Result<usize, ApiError> {
        if path == "catalog.json" { return Ok(MAX_CATALOG); }
        // Fixed public repository; reject traversal and any path outside the public book format.
        if !safe_path(path) { return Err(ApiError::not_found("公开文件不存在")); }
        if path.ends_with("/manifest.json") { return Ok(MAX_MANIFEST); }
        if path.contains("/数据/") {
            let ext = path.rsplit('.').next().unwrap_or("");
            if matches!(ext, "json" | "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "txt") {
                return Ok(if path.contains("/数据/资源/封面.") { 512 * 1024 } else { OFFLINE_MAX_FILE as usize });
            }
        }
        Err(ApiError::not_found("公开文件不存在"))
    }

    pub async fn public_resource(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        let limit = Self::public_resource_limit(path)?;
        let bytes = self.get(self.url(path), limit).await?;
        if path == "catalog.json" { parse_catalog(&bytes)?; }
        Ok(bytes)
    }

    /// Only the caller's fixed official catalog transport can request this sibling.
    pub(super) async fn public_root(&self) -> Result<Vec<u8>, ApiError> {
        self.get(self.url("sources.json"), super::ROOT_MAX).await
    }

    pub async fn catalog(&self) -> Result<Vec<u8>, ApiError> {
        self.get(self.catalog.clone(), MAX_CATALOG).await
    }

    pub async fn cover(&self, book: &Entry) -> Result<(&'static str, Vec<u8>), ApiError> {
        let path = book.cover_path().ok_or_else(|| ApiError::not_found("无封面"))?;
        let mime = crate::routes::mime_for_path(std::path::Path::new(path));
        let data = self.get(self.url(&format!("{}/{path}", book.path)), 512 * 1024).await?;
        Ok((mime, data))
    }

    pub async fn manifest(&self, book: &Entry) -> Result<Manifest, ApiError> {
        let bytes = self
            .get(self.url(&book.locator.manifest), MAX_MANIFEST)
            .await?;
        if digest(&bytes) != book.locator.sha256 {
            return Err(remote_error("清单校验失败，请刷新目录后重试"));
        }
        let manifest: Manifest = serde_json::from_slice(&bytes)
            .map_err(|_| ApiError::bad_request("书籍清单格式无效"))?;
        manifest.validate(book)?;
        Ok(manifest)
    }

    pub async fn file(&self, book: &Entry, file: &ManifestFile) -> Result<Vec<u8>, ApiError> {
        let bytes = self
            .get(
                self.url(&format!("{}/{}", book.path, file.path)),
                file.bytes as usize,
            )
            .await?;
        if bytes.len() as u64 != file.bytes || digest(&bytes) != file.sha256 {
            return Err(remote_error("书籍文件校验失败，请刷新目录后重试"));
        }
        Ok(bytes)
    }
}

fn remote_error(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, message)
}
