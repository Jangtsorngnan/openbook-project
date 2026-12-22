use crate::store::{
    ApiError, BookSummary, atomic_write_json, chapter_paths, chapter_title, edition_text,
    file_mtime_ns, is_symlink, load_json, load_json_typed, project_info, raw_blocks, version_chain,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub const PRESET_TAGS: [&str; 10] = [
    "历史",
    "哲学",
    "文学",
    "人类学",
    "社会学",
    "数学",
    "密码学",
    "人工智能",
    "金融学",
    "经济学",
];

pub const EXACT_MAX_HITS_PER_BOOK: usize = 3;
pub const EXACT_DEFAULT_LIMIT: usize = 30;
pub const EXACT_MAX_LIMIT: usize = 50;

pub fn preset_tags_vec() -> Vec<String> {
    PRESET_TAGS.iter().map(|s| (*s).to_string()).collect()
}

/// Filters and deduplicates tags, preserving canonical `PRESET_TAGS` order.
pub fn normalize_tags(raw: &[String]) -> Vec<String> {
    let set: HashSet<&str> = raw.iter().map(|s| s.trim()).collect();
    PRESET_TAGS
        .iter()
        .filter(|tag| set.contains(**tag))
        .map(|tag| (*tag).to_string())
        .collect()
}

/// Strictly validates that every provided tag is one of the 10 preset tags.
pub fn validate_and_normalize_tags(raw: &[String]) -> Result<Vec<String>, ApiError> {
    for tag in raw {
        let trimmed = tag.trim();
        if !PRESET_TAGS.contains(&trimmed) {
            return Err(ApiError::bad_request(format!(
                "包含不支持的预设标签：{}",
                trimmed
            )));
        }
    }
    Ok(normalize_tags(raw))
}

fn strip_isbn_prefix(raw: &str) -> &str {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("urn:isbn:") {
        let skip = s.len() - rest.len();
        return s[skip..].trim();
    }
    if lower.starts_with("isbn") {
        let after = &s[4..];
        let trimmed = after.trim_start();
        if let Some(rest) = trimmed.strip_prefix(':') {
            return rest.trim();
        }
        if let Some(rest) = trimmed.strip_prefix('：') {
            return rest.trim();
        }
        if after.starts_with(|c: char| c.is_whitespace() || c == '-') {
            return trimmed.trim_start_matches('-').trim();
        }
    }
    s
}

/// Normalizes an ISBN string by stripping optional `ISBN:`/`urn:isbn:` prefixes, hyphens,
/// and spaces, then converting ASCII letters to uppercase (`X` in ISBN-10).
pub fn normalize_isbn(raw: &str) -> String {
    let body = strip_isbn_prefix(raw);
    let mut out = String::with_capacity(body.len());
    for ch in body.chars() {
        if ch == '-' || ch == '–' || ch == '—' || ch.is_whitespace() {
            continue;
        }
        out.push(ch.to_ascii_uppercase());
    }
    out
}

/// Validates and cleans an optional user-provided ISBN string for storage.
/// Allows empty string, or <= 32 chars containing digits, hyphens, spaces, and optional trailing `X`/`x`.
pub fn validate_and_clean_isbn(raw: &str) -> Result<String, ApiError> {
    let stripped = strip_isbn_prefix(raw);
    if stripped.is_empty() {
        return Ok(String::new());
    }
    if stripped.chars().count() > 32 {
        return Err(ApiError::bad_request("ISBN 长度不能超过 32 个字符"));
    }
    let mut cleaned = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if ch.is_ascii_digit() || ch == '-' || ch == ' ' {
            cleaned.push(ch);
        } else if ch == 'x' || ch == 'X' {
            cleaned.push('X');
        } else {
            return Err(ApiError::bad_request(
                "ISBN 格式无效：仅允许数字、连字符 -、空格及末尾 X",
            ));
        }
    }
    let norm = normalize_isbn(&cleaned);
    if norm.is_empty() {
        return Ok(String::new());
    }
    // `X` is only valid as the final check character of an ISBN-10.
    if let Some(pos) = norm.find('X') {
        if pos != norm.len() - 1 {
            return Err(ApiError::bad_request(
                "ISBN 格式无效：字母 X 只能出现在末尾校验位",
            ));
        }
    }
    Ok(cleaned.trim().to_string())
}

/// Extracts a plausible ISBN string from an EPUB `<dc:identifier>` value.
pub fn extract_epub_isbn(raw: &str, marked_isbn: bool) -> Option<String> {
    let stripped = strip_isbn_prefix(raw);
    if stripped.is_empty() {
        return None;
    }
    let cleaned = validate_and_clean_isbn(stripped).ok()?;
    let norm = normalize_isbn(&cleaned);
    let looks_isbn13 = norm.len() == 13
        && (norm.starts_with("978") || norm.starts_with("979"))
        && norm.chars().all(|c| c.is_ascii_digit());
    let looks_isbn10 = norm.len() == 10
        && norm[..9].chars().all(|c| c.is_ascii_digit())
        && norm
            .chars()
            .last()
            .map(|c| c.is_ascii_digit() || c == 'X')
            .unwrap_or(false);
    if looks_isbn13 || looks_isbn10 || (marked_isbn && (norm.len() == 10 || norm.len() == 13)) {
        Some(cleaned)
    } else {
        None
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct MetadataUpdateRequest {
    pub author: Option<String>,
    pub isbn: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdatedMetadata {
    pub author: String,
    pub isbn: String,
    pub tags: Vec<String>,
}

pub fn save_local_book_tags(folder: &Path, tags: &[String]) -> Result<Vec<String>, ApiError> {
    let res = save_local_book_metadata(
        folder,
        &MetadataUpdateRequest {
            author: None,
            isbn: None,
            tags: Some(tags.to_vec()),
        },
    )?;
    Ok(res.tags)
}

pub fn save_site_book_tags(folder: &Path, tags: &[String]) -> Result<Vec<String>, ApiError> {
    let res = save_site_book_metadata(
        folder,
        &MetadataUpdateRequest {
            author: None,
            isbn: None,
            tags: Some(tags.to_vec()),
        },
    )?;
    Ok(res.tags)
}

pub fn save_local_book_metadata(
    folder: &Path,
    upd: &MetadataUpdateRequest,
) -> Result<UpdatedMetadata, ApiError> {
    let info_path = folder.join("数据").join("项目.json");
    if is_symlink(&info_path) {
        return Err(ApiError::forbidden("项目配置路径异常"));
    }
    let mut map = project_info(folder);
    if !map.contains_key("title") {
        let fallback_title = folder
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("未命名")
            .to_string();
        map.insert("title".to_string(), Value::String(fallback_title));
    }

    if let Some(raw_author) = &upd.author {
        let clean: String = raw_author.trim().chars().take(120).collect();
        if clean.is_empty() {
            map.remove("author");
        } else {
            map.insert("author".to_string(), Value::String(clean));
        }
    }
    if let Some(raw_isbn) = &upd.isbn {
        let clean = validate_and_clean_isbn(raw_isbn)?;
        if clean.is_empty() {
            map.remove("isbn");
        } else {
            map.insert("isbn".to_string(), Value::String(clean));
        }
    }
    if let Some(raw_tags) = &upd.tags {
        let normalized = validate_and_normalize_tags(raw_tags)?;
        map.insert(
            "tags".to_string(),
            Value::Array(normalized.into_iter().map(Value::String).collect()),
        );
    }

    atomic_write_json(&info_path, &map)
        .map_err(|e| ApiError::internal(format!("保存书目信息失败：{}", e)))?;

    let author = map
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let isbn = map
        .get("isbn")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let tags = map
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            normalize_tags(
                &arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();

    Ok(UpdatedMetadata { author, isbn, tags })
}

pub fn save_site_book_metadata(
    folder: &Path,
    upd: &MetadataUpdateRequest,
) -> Result<UpdatedMetadata, ApiError> {
    let book_json = folder.join("book.json");
    if !book_json.is_file() || is_symlink(&book_json) {
        return Err(ApiError::not_found("未找到书籍"));
    }
    let mut map = load_json_typed::<Map<String, Value>>(&book_json)
        .map_err(|_| ApiError::internal("书籍元数据读取失败"))?;

    if let Some(raw_author) = &upd.author {
        let clean: String = raw_author.trim().chars().take(120).collect();
        map.insert("author".to_string(), Value::String(clean));
    }
    if let Some(raw_isbn) = &upd.isbn {
        let clean = validate_and_clean_isbn(raw_isbn)?;
        map.insert("isbn".to_string(), Value::String(clean));
    }
    if let Some(raw_tags) = &upd.tags {
        let normalized = validate_and_normalize_tags(raw_tags)?;
        map.insert(
            "tags".to_string(),
            Value::Array(normalized.into_iter().map(Value::String).collect()),
        );
    }

    atomic_write_json(&book_json, &map)
        .map_err(|e| ApiError::internal(format!("保存书目信息失败：{}", e)))?;

    let author = map
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let isbn = map
        .get("isbn")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let tags = map
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            normalize_tags(
                &arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();

    Ok(UpdatedMetadata { author, isbn, tags })
}

// =========================================================================
// Exact Search Engine (Title / Author / ISBN / Content)
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactSearchField {
    All,
    Title,
    Author,
    Isbn,
    Content,
}

impl ExactSearchField {
    pub fn parse(raw: Option<&str>) -> Result<Self, ApiError> {
        match raw.unwrap_or("all").trim().to_ascii_lowercase().as_str() {
            "" | "all" => Ok(Self::All),
            "title" => Ok(Self::Title),
            "author" => Ok(Self::Author),
            "isbn" => Ok(Self::Isbn),
            "content" => Ok(Self::Content),
            other => Err(ApiError::bad_request(format!(
                "不支持的精确搜索范围：{}（可选 all/title/author/isbn/content）",
                other
            ))),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Title => "title",
            Self::Author => "author",
            Self::Isbn => "isbn",
            Self::Content => "content",
        }
    }
}

#[derive(Debug, Clone)]
struct ExactBlock {
    id: String,
    original: String,
    original_lower: String,
    translated: String,
    translated_lower: String,
}

#[derive(Debug, Clone)]
struct ExactChapter {
    id: String,
    title: String,
    title_lower: String,
    blocks: Vec<ExactBlock>,
}

#[derive(Debug, Clone)]
struct CachedExactBook {
    fingerprint: (usize, u128),
    chapters: Arc<Vec<ExactChapter>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExactMatchedBook {
    pub id: String,
    pub title: String,
    pub author: String,
    pub isbn: String,
    pub tags: Vec<String>,
    pub local: bool,
    pub match_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExactSearchHit {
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
pub struct ExactSearchResponse {
    pub mode: String,
    pub field: String,
    pub query: String,
    pub terms: Vec<String>,
    pub tags: Vec<String>,
    pub matched_book_ids: Vec<String>,
    pub book_ids: Vec<String>,
    pub matched_books: Vec<ExactMatchedBook>,
    pub hits: Vec<ExactSearchHit>,
    pub total_books: usize,
    pub total_hits: usize,
    pub truncated: bool,
}

pub struct ExactSearchEngine {
    cache: RwLock<HashMap<(PathBuf, String), CachedExactBook>>,
}

impl Default for ExactSearchEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ExactSearchEngine {
    pub fn new() -> Self {
        Self {
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn invalidate_book(&self, folder: &Path) {
        if let Ok(mut guard) = self.cache.write() {
            guard.retain(|(p, _), _| p != folder);
        }
    }

    /// Computes a fast staleness fingerprint: checks every file mtime for books <= 32 chapters,
    /// and directory + boundary file mtimes for large multi-hundred-chapter books to keep warm
    /// searches across 25 books under ~25ms on Windows NTFS.
    fn compute_fingerprint(folder: &Path, edition: &str, local: bool) -> (usize, u128) {
        let data_dir = folder.join("数据");
        let mut count = 0usize;
        let mut max_mtime = 0u128;

        let mut scan_dir = |dir: &Path| {
            if let Some(dmt) = file_mtime_ns(dir) {
                if dmt > max_mtime {
                    max_mtime = dmt;
                }
            }
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            let mut paths: Vec<PathBuf> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.extension().and_then(|s| s.to_str()) == Some("json") && !is_symlink(p)
                })
                .collect();
            count += paths.len();
            if paths.len() <= 32 {
                for p in &paths {
                    if let Some(mt) = file_mtime_ns(p) {
                        if mt > max_mtime {
                            max_mtime = mt;
                        }
                    }
                }
            } else {
                paths.sort();
                for p in [paths.first(), paths.last()].into_iter().flatten() {
                    if let Some(mt) = file_mtime_ns(p) {
                        if mt > max_mtime {
                            max_mtime = mt;
                        }
                    }
                }
            }
        };

        scan_dir(&data_dir.join("原文"));
        if local {
            for ed in version_chain(&data_dir, edition) {
                scan_dir(&data_dir.join(&ed));
            }
        } else {
            scan_dir(&data_dir.join(edition));
        }
        (count, max_mtime)
    }

    fn load_book_chapters(
        &self,
        folder: &Path,
        edition: &str,
        local: bool,
    ) -> Arc<Vec<ExactChapter>> {
        let key = (folder.to_path_buf(), edition.to_string());
        let fp = Self::compute_fingerprint(folder, edition, local);
        if let Ok(guard) = self.cache.read() {
            if let Some(hit) = guard.get(&key) {
                if hit.fingerprint == fp {
                    return Arc::clone(&hit.chapters);
                }
            }
        }

        let data_dir = folder.join("数据");
        let files = chapter_paths(folder);
        let mut tr_cache: HashMap<PathBuf, BTreeMap<String, String>> = HashMap::new();
        let mut chapters = Vec::with_capacity(files.len());

        for f in &files {
            let Some(fname) = f.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(src) = load_json(f) else {
                continue;
            };
            let tr = if local {
                edition_text(&data_dir, edition, fname, &mut tr_cache).unwrap_or_default()
            } else {
                let dst = data_dir.join(edition).join(fname);
                if dst.is_file() && !is_symlink(&dst) {
                    load_json_typed::<BTreeMap<String, String>>(&dst).unwrap_or_default()
                } else {
                    BTreeMap::new()
                }
            };
            let raw = raw_blocks(&src);
            let title: String = chapter_title(raw, &tr)
                .or_else(|| {
                    src.as_object()
                        .and_then(|o| o.get("title"))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                })
                .unwrap_or_else(|| stem.to_string())
                .chars()
                .take(110)
                .collect();

            let mut blocks = Vec::with_capacity(raw.len());
            for b in raw {
                let Some(obj) = b.as_object() else {
                    continue;
                };
                let Some(id) = obj.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let orig = obj
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let trans = tr.get(id).cloned().unwrap_or_default();
                if orig.is_empty() && trans.is_empty() {
                    continue;
                }
                blocks.push(ExactBlock {
                    id: id.to_string(),
                    original_lower: orig.to_lowercase(),
                    original: orig,
                    translated_lower: trans.to_lowercase(),
                    translated: trans,
                });
            }

            chapters.push(ExactChapter {
                id: stem.to_string(),
                title_lower: title.to_lowercase(),
                title,
                blocks,
            });
        }

        let arc = Arc::new(chapters);
        if let Ok(mut guard) = self.cache.write() {
            guard.insert(
                key,
                CachedExactBook {
                    fingerprint: fp,
                    chapters: Arc::clone(&arc),
                },
            );
        }
        arc
    }

    pub fn trigger_warm(self: &Arc<Self>, books: Vec<(PathBuf, BookSummary)>) {
        if books.is_empty() {
            return;
        }
        let engine = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("openbook-exact-warm".to_string())
            .spawn(move || {
                // Let startup vector shard reload finish first without disk I/O contention.
                std::thread::sleep(std::time::Duration::from_millis(2500));
                let refs: Vec<(&Path, &str, bool)> = books
                    .iter()
                    .map(|(p, b)| (p.as_path(), b.edition.as_str(), b.local))
                    .collect();
                engine.ensure_loaded_parallel(&refs);
            });
    }

    fn ensure_loaded_parallel(&self, targets: &[(&Path, &str, bool)]) {
        if targets.len() <= 1 {
            for (folder, edition, local) in targets {
                let _ = self.load_book_chapters(folder, edition, *local);
            }
            return;
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8)
            .min(targets.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if idx >= targets.len() {
                        break;
                    }
                    let (folder, edition, local) = targets[idx];
                    let _ = self.load_book_chapters(folder, edition, local);
                });
            }
        });
    }

    fn scan_book_content(
        &self,
        folder: &Path,
        book: &BookSummary,
        terms: &[String],
    ) -> (bool, Vec<ExactSearchHit>) {
        let chapters = self.load_book_chapters(folder, &book.edition, book.local);
        let mut book_hits: Vec<ExactSearchHit> = Vec::new();
        let mut content_matched = false;

        'chapters: for ch in chapters.iter() {
            if terms.iter().all(|t| ch.title_lower.contains(t.as_str())) {
                content_matched = true;
                if let Some(first_blk) = ch.blocks.first() {
                    if book_hits.len() < EXACT_MAX_HITS_PER_BOOK {
                        book_hits.push(ExactSearchHit {
                            book_id: book.id.clone(),
                            book_title: book.title.clone(),
                            book_author: book.author.clone(),
                            isbn: book.isbn.clone(),
                            local: book.local,
                            tags: book.tags.clone(),
                            chapter_id: ch.id.clone(),
                            chapter_title: ch.title.clone(),
                            block_id: first_blk.id.clone(),
                            side: "title".to_string(),
                            snippet: build_snippet(&ch.title, terms),
                        });
                    }
                }
            }

            for blk in &ch.blocks {
                let tr_match = !blk.translated_lower.is_empty()
                    && terms.iter().all(|t| blk.translated_lower.contains(t.as_str()));
                let orig_match = !tr_match
                    && !blk.original_lower.is_empty()
                    && terms.iter().all(|t| blk.original_lower.contains(t.as_str()));
                let cross_match = !tr_match
                    && !orig_match
                    && terms.len() > 1
                    && terms.iter().all(|t| {
                        blk.translated_lower.contains(t.as_str())
                            || blk.original_lower.contains(t.as_str())
                            || ch.title_lower.contains(t.as_str())
                    });

                if tr_match || orig_match || cross_match {
                    content_matched = true;
                    if book_hits.len() >= EXACT_MAX_HITS_PER_BOOK {
                        break 'chapters;
                    }
                    let (side, source_text) = if tr_match {
                        ("translation", blk.translated.as_str())
                    } else if orig_match {
                        ("original", blk.original.as_str())
                    } else if !blk.translated.is_empty() {
                        ("translation", blk.translated.as_str())
                    } else {
                        ("original", blk.original.as_str())
                    };
                    book_hits.push(ExactSearchHit {
                        book_id: book.id.clone(),
                        book_title: book.title.clone(),
                        book_author: book.author.clone(),
                        isbn: book.isbn.clone(),
                        local: book.local,
                        tags: book.tags.clone(),
                        chapter_id: ch.id.clone(),
                        chapter_title: ch.title.clone(),
                        block_id: blk.id.clone(),
                        side: side.to_string(),
                        snippet: build_snippet(source_text, terms),
                    });
                }
            }
        }

        (content_matched, book_hits)
    }

    pub fn search(
        &self,
        visible_candidates: &[(PathBuf, BookSummary)],
        query: &str,
        field: ExactSearchField,
        required_tags: &[String],
        shelf_filter: Option<&str>,
        limit: Option<usize>,
    ) -> ExactSearchResponse {
        let q_trimmed = query.trim().to_string();
        let terms: Vec<String> = q_trimmed
            .split_whitespace()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let norm_tags = normalize_tags(required_tags);
        let max_hits = limit
            .unwrap_or(EXACT_DEFAULT_LIMIT)
            .clamp(1, EXACT_MAX_LIMIT);

        let eligible: Vec<&(PathBuf, BookSummary)> = visible_candidates
            .iter()
            .filter(|(_, book)| {
                if let Some(sh) = shelf_filter {
                    if sh == "local" && !book.local {
                        return false;
                    }
                    if sh == "site" && book.local {
                        return false;
                    }
                }
                norm_tags.is_empty() || norm_tags.iter().all(|t| book.tags.contains(t))
            })
            .collect();

        if terms.is_empty() {
            let matched_books: Vec<ExactMatchedBook> = eligible
                .iter()
                .map(|(_, book)| ExactMatchedBook {
                    id: book.id.clone(),
                    title: book.title.clone(),
                    author: book.author.clone(),
                    isbn: book.isbn.clone(),
                    tags: book.tags.clone(),
                    local: book.local,
                    match_fields: Vec::new(),
                })
                .collect();
            let matched_book_ids: Vec<String> = matched_books.iter().map(|b| b.id.clone()).collect();
            let total_books = matched_book_ids.len();
            return ExactSearchResponse {
                mode: "exact".to_string(),
                field: field.as_str().to_string(),
                query: q_trimmed,
                terms,
                tags: norm_tags,
                matched_book_ids: matched_book_ids.clone(),
                book_ids: matched_book_ids,
                matched_books,
                hits: Vec::new(),
                total_books,
                total_hits: 0,
                truncated: false,
            };
        }

        let q_isbn = normalize_isbn(&q_trimmed);
        let q_isbn_valid = !q_isbn.is_empty()
            && q_isbn.chars().all(|c| c.is_ascii_digit() || c == 'X');
        let scan_content = matches!(field, ExactSearchField::All | ExactSearchField::Content);

        let evaluate_one = |folder: &Path, book: &BookSummary| -> Option<(u8, ExactMatchedBook, Vec<ExactSearchHit>)> {
            let mut match_fields: Vec<String> = Vec::new();
            let mut rank_weight: u8 = 0;

            if matches!(field, ExactSearchField::All | ExactSearchField::Title) {
                let title_lower = book.title.to_lowercase();
                if terms.iter().all(|t| title_lower.contains(t.as_str())) {
                    match_fields.push("书名".to_string());
                    rank_weight |= 4;
                }
            }

            if matches!(field, ExactSearchField::All | ExactSearchField::Author)
                && !book.author.trim().is_empty()
            {
                let author_lower = book.author.to_lowercase();
                if terms.iter().all(|t| author_lower.contains(t.as_str())) {
                    match_fields.push("作者".to_string());
                    rank_weight |= 2;
                }
            }

            if matches!(field, ExactSearchField::All | ExactSearchField::Isbn)
                && q_isbn_valid
                && !book.isbn.trim().is_empty()
            {
                let book_isbn = normalize_isbn(&book.isbn);
                let matched_isbn = !book_isbn.is_empty()
                    && (book_isbn == q_isbn
                        || (q_isbn.len() >= 4 && book_isbn.contains(&q_isbn)));
                if matched_isbn {
                    match_fields.push("ISBN".to_string());
                    rank_weight |= 8;
                }
            }

            let mut book_hits = Vec::new();
            if scan_content {
                let (content_matched, found_hits) = self.scan_book_content(folder, book, &terms);
                if content_matched {
                    match_fields.push("正文".to_string());
                    rank_weight |= 1;
                    book_hits = found_hits;
                }
            }

            if match_fields.is_empty() {
                None
            } else {
                Some((
                    rank_weight,
                    ExactMatchedBook {
                        id: book.id.clone(),
                        title: book.title.clone(),
                        author: book.author.clone(),
                        isbn: book.isbn.clone(),
                        tags: book.tags.clone(),
                        local: book.local,
                        match_fields,
                    },
                    book_hits,
                ))
            }
        };

        let mut results: Vec<Option<(u8, ExactMatchedBook, Vec<ExactSearchHit>)>> =
            (0..eligible.len()).map(|_| None).collect();

        if scan_content && eligible.len() > 1 {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .min(8)
                .min(eligible.len());
            let next = std::sync::atomic::AtomicUsize::new(0);
            let out_mutex = std::sync::Mutex::new(&mut results);
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if idx >= eligible.len() {
                            break;
                        }
                        let (folder, book) = eligible[idx];
                        let item = evaluate_one(folder, book);
                        if let Ok(mut guard) = out_mutex.lock() {
                            guard[idx] = item;
                        }
                    });
                }
            });
        } else {
            for (idx, (folder, book)) in eligible.iter().enumerate() {
                results[idx] = evaluate_one(folder, book);
            }
        }

        let mut ranked_entries: Vec<(u8, ExactMatchedBook, Vec<ExactSearchHit>)> =
            results.into_iter().flatten().collect();

        // Prioritize direct metadata matches (ISBN > Title > Author > Content) while keeping stable order.
        ranked_entries.sort_by(|a, b| b.0.cmp(&a.0));

        let mut matched_books = Vec::with_capacity(ranked_entries.len());
        let mut hits: Vec<ExactSearchHit> = Vec::new();
        let mut truncated = false;

        for (_, mb, book_hits) in ranked_entries {
            matched_books.push(mb);
            for h in book_hits {
                if hits.len() < max_hits {
                    hits.push(h);
                } else {
                    truncated = true;
                }
            }
        }

        let matched_book_ids: Vec<String> = matched_books.iter().map(|b| b.id.clone()).collect();
        let total_books = matched_book_ids.len();
        let total_hits = hits.len();

        ExactSearchResponse {
            mode: "exact".to_string(),
            field: field.as_str().to_string(),
            query: q_trimmed,
            terms,
            tags: norm_tags,
            matched_book_ids: matched_book_ids.clone(),
            book_ids: matched_book_ids,
            matched_books,
            hits,
            total_books,
            total_hits,
            truncated,
        }
    }
}

/// Safely extracts a context snippet around the earliest matching term on Unicode char boundaries.
pub fn build_snippet(text: &str, terms: &[String]) -> String {
    let cleaned: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.is_empty() {
        return String::new();
    }

    let lower_chars: Vec<String> = chars.iter().map(|c| c.to_lowercase().to_string()).collect();
    let mut byte_to_char: Vec<(usize, usize)> = Vec::with_capacity(chars.len());
    let mut lower_full = String::new();
    for (ci, lc) in lower_chars.iter().enumerate() {
        byte_to_char.push((lower_full.len(), ci));
        lower_full.push_str(lc);
    }

    let mut first_char_pos: Option<usize> = None;
    for term in terms {
        if let Some(bpos) = lower_full.find(term.as_str()) {
            let ci = match byte_to_char.binary_search_by_key(&bpos, |&(b, _)| b) {
                Ok(idx) => byte_to_char[idx].1,
                Err(idx) => byte_to_char
                    .get(idx.saturating_sub(1))
                    .map(|x| x.1)
                    .unwrap_or(0),
            };
            first_char_pos = Some(match first_char_pos {
                Some(prev) => prev.min(ci),
                None => ci,
            });
        }
    }

    let anchor = first_char_pos.unwrap_or(0);
    let start = anchor.saturating_sub(32);
    let end = (anchor + 96).min(chars.len());

    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for &c in &chars[start..end] {
        out.push(c);
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}
