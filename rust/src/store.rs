use crate::catalog::normalize_tags;
use crate::chapter::{
    BlockRow, ChapterBlockResponse, blocks_of, chapter_revision, validate_chapter,
};
use http::StatusCode;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

const URL_PATH_SEG: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::UNIX_EPOCH;
use tempfile::NamedTempFile;

pub const RESERVED_DATA_DIRS: &[&str] = &[
    "原文",
    "资源",
    "参考",
    "源文件",
    "对照",
    "工作",
    "术语库",
    "备份",
    "索引",
    "清洗",
    "交付",
];
pub const PICTURE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];
pub const COVER_EXTS: &[&str] = &["jpg", "png", "webp", "jpeg", "svg"];

pub const OFFLINE_MAX_FILE: u64 = 32 * 1024 * 1024;
pub const OFFLINE_MAX_BOOK: u64 = 160 * 1024 * 1024;
pub const OFFLINE_MAX_FILES: usize = 2500;

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub detail: String,
}

impl ApiError {
    pub fn new(status: StatusCode, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
        }
    }
    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, detail)
    }
    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, detail)
    }
    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, detail)
    }
    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, detail)
    }
    pub fn too_large(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, detail)
    }
    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, detail)
    }
}

pub fn re_chapter_id() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\w-]+$").unwrap())
}

pub fn re_site_key() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9-]{1,64}$").unwrap())
}

pub fn re_local_key() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^b[a-f0-9]{12}$").unwrap())
}

pub fn re_image_name() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-f0-9]{32}\.(?:png|jpe?g|webp|gif)$").unwrap())
}

fn re_numeric_edition() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^V(\d+)$").unwrap())
}

fn re_roman_marker() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[IVXLC]+$").unwrap())
}

fn re_numbered_heading() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d+\s+").unwrap())
}

pub fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

pub fn load_json(path: &Path) -> io::Result<Value> {
    let raw = fs::read_to_string(path)?;
    serde_json::from_str(strip_bom(&raw))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn load_json_typed<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<T> {
    let raw = fs::read_to_string(path)?;
    serde_json::from_str(strip_bom(&raw))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "路径缺少父目录"))?;
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    bytes.push(b'\n');
    atomic_write_bytes(path, &bytes)
}

pub fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn canonical_inside(path: &Path, root: &Path) -> Option<PathBuf> {
    if is_symlink(path) {
        return None;
    }
    let canon_root = fs::canonicalize(root).ok()?;
    let canon_path = fs::canonicalize(path).ok()?;
    if canon_path.starts_with(&canon_root) {
        Some(canon_path)
    } else {
        None
    }
}

pub fn file_mtime_ns(path: &Path) -> Option<u128> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TocItem {
    pub id: String,
    pub title: String,
    pub order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookSummary {
    pub id: String,
    pub title: String,
    pub author: String,
    #[serde(default)]
    pub isbn: String,
    pub edition: String,
    pub editions: Vec<String>,
    pub public: bool,
    pub start: String,
    pub color: u8,
    pub count: usize,
    pub cover: bool,
    pub local: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookMeta {
    pub id: String,
    pub title: String,
    pub author: String,
    #[serde(default)]
    pub isbn: String,
    pub edition: String,
    pub editions: Vec<String>,
    pub public: bool,
    pub start: String,
    pub color: u8,
    pub count: usize,
    pub cover: bool,
    pub local: bool,
    pub tags: Vec<String>,
    pub toc: Vec<TocItem>,
    pub chapters: Vec<TocItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSiteBook {
    pub id: String,
    pub title: String,
    pub author: String,
    #[serde(default)]
    pub isbn: String,
    pub edition: String,
    pub public: bool,
    pub start: String,
    pub color: u8,
    pub count: usize,
    pub toc: Vec<TocItem>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct CachedTocItem {
    pub stamp: (Option<u128>, Vec<(String, Option<u128>)>),
    pub item: TocItem,
}

pub type TocCache = RwLock<HashMap<PathBuf, CachedTocItem>>;
pub type ImageRegistry = RwLock<HashMap<(PathBuf, String), PathBuf>>;

pub fn project_info(folder: &Path) -> Map<String, Value> {
    let path = folder.join("数据").join("项目.json");
    if path.is_file() && !is_symlink(&path) {
        if let Ok(Value::Object(map)) = load_json(&path) {
            return map;
        }
    }
    Map::new()
}

pub fn tags_from_project_info(info: &Map<String, Value>) -> Vec<String> {
    let raw: Vec<String> = info
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    normalize_tags(&raw)
}

pub fn direct_id(folder: &Path) -> String {
    let info = project_info(folder);
    if let Some(saved) = info.get("reader_id").and_then(|v| v.as_str()) {
        if re_local_key().is_match(saved) {
            return saved.to_string();
        }
    }
    let name = folder
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let digest = Sha1::digest(name.as_bytes());
    let hex_str = hex::encode(digest);
    format!("b{}", &hex_str[..12])
}

pub fn cover_file(folder: &Path) -> Option<PathBuf> {
    let res_dir = folder.join("数据").join("资源");
    for ext in COVER_EXTS {
        let candidate = res_dir.join(format!("封面.{}", ext));
        if candidate.is_file() && !is_symlink(&candidate) {
            if canonical_inside(&candidate, &res_dir).is_some() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn chapter_paths(folder: &Path) -> Vec<PathBuf> {
    let orig = folder.join("数据").join("原文");
    let Ok(entries) = fs::read_dir(&orig) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && !is_symlink(p)
                && p.extension().and_then(|s| s.to_str()) == Some("json")
                && p.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|stem| re_chapter_id().is_match(stem))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files
}

pub fn direct_folders(root: &Path, app_root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let same_as_root = fs::canonicalize(root).ok() == fs::canonicalize(app_root).ok();
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                return false;
            };
            if same_as_root && matches!(name, "demo" | "data" | "web" | "core" | "src" | "target") {
                return false;
            }
            if name.starts_with('.') || name.starts_with('_') || !p.is_dir() || is_symlink(p) {
                return false;
            }
            if p.join("SKILL.md").is_file() {
                return false;
            }
            let src = p.join("数据").join("原文");
            src.is_dir() && !is_symlink(&src) && canonical_inside(&src, p).is_some()
        })
        .collect();
    dirs.sort();
    dirs
}

pub fn version_chain(data_dir: &Path, edition: &str) -> Vec<String> {
    let mut chain = vec![edition.to_string()];
    if let Some(caps) = re_numeric_edition().captures(edition) {
        if let Ok(num) = caps[1].parse::<u64>() {
            let inherit_marker = data_dir
                .join("参考")
                .join("版本继承")
                .join(format!("{}.json", edition));
            if num > 1 && !inherit_marker.is_file() {
                if let Ok(entries) = fs::read_dir(data_dir) {
                    let mut older: Vec<(u64, String)> = entries
                        .filter_map(|e| e.ok())
                        .filter_map(|e| {
                            let path = e.path();
                            if !path.is_dir() || is_symlink(&path) {
                                return None;
                            }
                            let name = path.file_name()?.to_str()?.to_string();
                            let c = re_numeric_edition().captures(&name)?;
                            let n = c[1].parse::<u64>().ok()?;
                            if n < num { Some((n, name)) } else { None }
                        })
                        .collect();
                    older.sort_by(|a, b| b.0.cmp(&a.0));
                    for (_, name) in older {
                        chain.push(name);
                    }
                }
            }
        }
    }
    chain
}

pub fn edition_text(
    data_dir: &Path,
    edition: &str,
    filename: &str,
    cache: &mut HashMap<PathBuf, BTreeMap<String, String>>,
) -> Result<BTreeMap<String, String>, String> {
    let mut merged: BTreeMap<String, String> = BTreeMap::new();
    for name in version_chain(data_dir, edition) {
        let path = data_dir.join(&name).join(filename);
        if !cache.contains_key(&path) {
            let map = if path.is_file() && !is_symlink(&path) {
                let val = load_json(&path)
                    .map_err(|e| format!("{}/{}：JSON 解析失败（{}）", name, filename, e))?;
                let Some(obj) = val.as_object() else {
                    return Err(format!("{}/{}：译文必须是段号到字符串的映射", name, filename));
                };
                let mut m = BTreeMap::new();
                for (k, v) in obj {
                    let Some(s) = v.as_str() else {
                        return Err(format!("{}/{}：译文必须是段号到字符串的映射", name, filename));
                    };
                    m.insert(k.clone(), s.to_string());
                }
                m
            } else {
                BTreeMap::new()
            };
            cache.insert(path.clone(), map);
        }
        if let Some(entries) = cache.get(&path) {
            for (bid, val) in entries {
                let needs_fill = merged
                    .get(bid)
                    .map(|existing| existing.trim().is_empty())
                    .unwrap_or(true);
                if needs_fill {
                    merged.insert(bid.clone(), val.clone());
                }
            }
        }
    }
    Ok(merged)
}

pub fn raw_blocks(value: &Value) -> &[Value] {
    if let Some(arr) = value.as_array() {
        arr
    } else if let Some(arr) = value.get("blocks").and_then(|v| v.as_array()) {
        arr
    } else {
        &[]
    }
}

pub fn chapter_title(blocks: &[Value], tr: &BTreeMap<String, String>) -> Option<String> {
    let headings: Vec<&Map<String, Value>> = blocks
        .iter()
        .filter_map(|b| b.as_object())
        .filter(|obj| {
            obj.get("kind").and_then(|v| v.as_str()) == Some("heading")
                && obj
                    .get("text")
                    .and_then(|v| v.as_str())
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
        })
        .collect();
    if headings.is_empty() {
        return None;
    }
    let label = |b: &Map<String, Value>| -> String {
        let id = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(t) = tr.get(id) {
            if !t.is_empty() {
                return t.clone();
            }
        }
        b.get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    if headings.len() >= 3 {
        let marker = headings[0];
        let part = headings[1];
        let chapter = headings[2];
        let marker_txt = marker
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let part_lvl = value_to_level_str(part.get("level"));
        let ch_lvl = value_to_level_str(chapter.get("level")).unwrap_or_else(|| "1".to_string());
        let ch_txt = chapter
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if re_roman_marker().is_match(marker_txt)
            && part_lvl.as_deref() == Some("2")
            && ch_lvl == "1"
            && re_numbered_heading().is_match(ch_txt)
        {
            return Some(label(chapter));
        }
    }
    Some(label(headings[0]))
}

fn value_to_level_str(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

pub fn legacy_rows(
    value: &Value,
    folder: &Path,
    image_registry: &ImageRegistry,
) -> Vec<BlockRow> {
    let mut rows = Vec::new();
    let res_root = folder.join("数据").join("资源");

    for block in raw_blocks(value) {
        let Some(obj) = block.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let text = obj
            .get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let level = obj.get("level").cloned();
        let mut kind = obj
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !crate::chapter::is_allowed_kind(&kind) {
            kind = if text.is_some() {
                "paragraph".to_string()
            } else {
                "gap".to_string()
            };
        }
        let mut image = None;
        let mut final_text = text;
        if kind == "figure" {
            let raw_asset = obj
                .get("asset")
                .or_else(|| obj.get("file"))
                .and_then(|v| v.as_str());
            if let Some(asset) = raw_asset {
                let candidate = folder.join(asset);
                if let Some(canon) = canonical_inside(&candidate, &res_root) {
                    if canon.is_file() {
                        if let Some(ext) = canon.extension().and_then(|s| s.to_str()) {
                            let ext_lower = ext.to_ascii_lowercase();
                            if PICTURE_EXTS.contains(&ext_lower.as_str()) {
                                let digest = Sha256::digest(canon.to_string_lossy().as_bytes());
                                let name =
                                    format!("{}.{}", &hex::encode(digest)[..32], ext_lower);
                                if let Ok(mut guard) = image_registry.write() {
                                    guard.insert((folder.to_path_buf(), name.clone()), canon);
                                }
                                image = Some(name);
                            }
                        }
                    }
                }
            }
            if final_text.is_none() {
                final_text = Some(String::new());
            }
        }
        rows.push(BlockRow {
            id: id.to_string(),
            kind,
            text: final_text,
            level,
            image,
        });
    }
    rows
}

pub fn local_summary(
    folder: &Path,
    edition: Option<&str>,
    direct: bool,
) -> Result<Option<BookSummary>, ApiError> {
    let files = chapter_paths(folder);
    if files.is_empty() {
        return Ok(None);
    }
    let data_dir = folder.join("数据");
    let stems: HashSet<String> = files
        .iter()
        .filter_map(|f| f.file_stem().and_then(|s| s.to_str()).map(String::from))
        .collect();

    let mut ranks: HashMap<String, (i64, usize, String)> = HashMap::new();
    if let Ok(entries) = fs::read_dir(&data_dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if RESERVED_DATA_DIRS.contains(&name)
                || name.starts_with('.')
                || name.starts_with('_')
                || !path.is_dir()
                || is_symlink(&path)
            {
                continue;
            }
            let count = fs::read_dir(&path)
                .ok()
                .map(|rd| {
                    rd.filter_map(|x| x.ok())
                        .map(|x| x.path())
                        .filter(|p| {
                            !is_symlink(p)
                                && p.extension().and_then(|s| s.to_str()) == Some("json")
                                && p.file_stem()
                                    .and_then(|s| s.to_str())
                                    .map(|st| stems.contains(st))
                                    .unwrap_or(false)
                        })
                        .count()
                })
                .unwrap_or(0);
            if count > 0 {
                let num = re_numeric_edition()
                    .captures(name)
                    .and_then(|c| c[1].parse::<i64>().ok())
                    .unwrap_or(-1);
                ranks.insert(name.to_string(), (num, count, name.to_string()));
            }
        }
    }

    if ranks.is_empty() {
        if direct {
            return Ok(None);
        }
        ranks.insert("V1".to_string(), (1, 0, "V1".to_string()));
    }

    let info = project_info(folder);
    if let Some(ed) = edition {
        if !ranks.contains_key(ed) {
            return Err(ApiError::bad_request("此译本不存在"));
        }
    }

    let mut editions: Vec<String> = ranks.keys().cloned().collect();
    editions.sort_by(|a, b| ranks[b].cmp(&ranks[a]));

    let default_ed = info.get("edition").and_then(|v| v.as_str());
    let selected = if let Some(ed) = edition {
        ed.to_string()
    } else if let Some(def) = default_ed.filter(|d| ranks.contains_key(*d)) {
        def.to_string()
    } else {
        editions[0].clone()
    };

    let key = direct_id(folder);
    let color = u64::from_str_radix(&key[1..], 16)
        .map(|v| (v % 4) as u8)
        .unwrap_or(0);
    let title = info
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            folder
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("未命名")
                .to_string()
        });
    let author = info
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let isbn = info
        .get("isbn")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let start = info
        .get("start")
        .and_then(|v| v.as_str())
        .filter(|s| stems.contains(*s))
        .map(String::from)
        .unwrap_or_else(|| {
            files[0]
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("C001")
                .to_string()
        });
    let tags = tags_from_project_info(&info);

    Ok(Some(BookSummary {
        id: key,
        title,
        author,
        isbn,
        edition: selected,
        editions,
        public: direct,
        start,
        color,
        count: files.len(),
        cover: cover_file(folder).is_some(),
        local: !direct,
        tags,
    }))
}

pub fn local_meta(
    folder: &Path,
    edition: Option<&str>,
    direct: bool,
    toc_cache: &TocCache,
) -> Result<BookMeta, ApiError> {
    let Some(mut info) = local_summary(folder, edition, direct)? else {
        return Err(ApiError::not_found("未找到书籍"));
    };
    let files = chapter_paths(folder);
    let data_dir = folder.join("数据");
    let base = data_dir.join(&info.edition);
    let chain = version_chain(&data_dir, &info.edition);

    let mut toc = Vec::with_capacity(files.len());
    let mut text_cache: HashMap<PathBuf, BTreeMap<String, String>> = HashMap::new();

    for f in &files {
        let Some(fname) = f.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let target = base.join(fname);
        if is_symlink(&target) {
            return Err(ApiError::not_found("章节链接无效"));
        }
        let stamp = (
            file_mtime_ns(f),
            chain
                .iter()
                .map(|v| {
                    let p = data_dir.join(v).join(fname);
                    (v.clone(), if p.is_file() { file_mtime_ns(&p) } else { None })
                })
                .collect::<Vec<_>>(),
        );
        let cached_item = toc_cache
            .read()
            .ok()
            .and_then(|g| g.get(&target).filter(|c| c.stamp == stamp).map(|c| c.item.clone()));

        let item = if let Some(hit) = cached_item {
            hit
        } else {
            let computed = match load_json(f) {
                Ok(src) => {
                    let tr = edition_text(&data_dir, &info.edition, fname, &mut text_cache)
                        .unwrap_or_default();
                    let t_opt = chapter_title(raw_blocks(&src), &tr).or_else(|| {
                        src.as_object()
                            .and_then(|o| o.get("title"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                    });
                    let title: String = t_opt
                        .unwrap_or_else(|| stem.to_string())
                        .chars()
                        .take(110)
                        .collect();
                    let order = src
                        .as_object()
                        .and_then(|o| o.get("order"))
                        .and_then(|v| v.as_i64());
                    TocItem {
                        id: stem.to_string(),
                        title,
                        order,
                    }
                }
                Err(_) => TocItem {
                    id: stem.to_string(),
                    title: stem.to_string(),
                    order: None,
                },
            };
            if let Ok(mut g) = toc_cache.write() {
                g.insert(
                    target,
                    CachedTocItem {
                        stamp,
                        item: computed.clone(),
                    },
                );
            }
            computed
        };
        toc.push(item);
    }

    if !toc.is_empty() && toc.iter().all(|x| x.order.is_some()) {
        let unique: HashSet<i64> = toc.iter().filter_map(|x| x.order).collect();
        if unique.len() == toc.len() {
            toc.sort_by_key(|x| x.order.unwrap_or(0));
            if project_info(folder)
                .get("start")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_none()
            {
                info.start = toc[0].id.clone();
            }
        }
    }

    let chapters = toc.clone();
    Ok(BookMeta {
        id: info.id,
        title: info.title,
        author: info.author,
        isbn: info.isbn,
        edition: info.edition,
        editions: info.editions,
        public: info.public,
        start: info.start,
        color: info.color,
        count: info.count,
        cover: info.cover,
        local: info.local,
        tags: info.tags,
        toc,
        chapters,
    })
}

pub fn load_site_book_stored(folder: &Path) -> Result<StoredSiteBook, ApiError> {
    let path = folder.join("book.json");
    if !path.is_file() || is_symlink(&path) {
        return Err(ApiError::not_found("未找到书籍"));
    }
    load_json_typed::<StoredSiteBook>(&path).map_err(|_| ApiError::not_found("书籍元数据无效"))
}

pub fn site_meta_from_stored(folder: &Path, stored: &StoredSiteBook) -> BookMeta {
    let tags = normalize_tags(&stored.tags);
    let cover = cover_file(folder).is_some();
    BookMeta {
        id: stored.id.clone(),
        title: stored.title.clone(),
        author: stored.author.clone(),
        isbn: stored.isbn.clone(),
        edition: stored.edition.clone(),
        editions: vec![stored.edition.clone()],
        public: stored.public,
        start: stored.start.clone(),
        color: stored.color,
        count: stored.count,
        cover,
        local: false,
        tags,
        toc: stored.toc.clone(),
        chapters: stored.toc.clone(),
    }
}

pub fn site_summary_from_stored(folder: &Path, stored: &StoredSiteBook) -> BookSummary {
    BookSummary {
        id: stored.id.clone(),
        title: stored.title.clone(),
        author: stored.author.clone(),
        isbn: stored.isbn.clone(),
        edition: stored.edition.clone(),
        editions: vec![stored.edition.clone()],
        public: stored.public,
        start: stored.start.clone(),
        color: stored.color,
        count: stored.count,
        cover: cover_file(folder).is_some(),
        local: false,
        tags: normalize_tags(&stored.tags),
    }
}

pub fn load_chapter_blocks(
    folder: &Path,
    meta: &BookMeta,
    cid: &str,
    direct: bool,
    image_registry: &ImageRegistry,
) -> Result<(Vec<BlockRow>, PathBuf, BTreeMap<String, String>), ApiError> {
    if !re_chapter_id().is_match(cid) || !meta.toc.iter().any(|c| c.id == cid) {
        return Err(ApiError::not_found("章节不存在"));
    }
    let fname = format!("{}.json", cid);
    let src = folder.join("数据").join("原文").join(&fname);
    let dst = folder.join("数据").join(&meta.edition).join(&fname);
    if !src.is_file() || is_symlink(&src) || is_symlink(&dst) {
        return Err(ApiError::not_found("章节文件不存在"));
    }
    let src_val = load_json(&src).map_err(|_| ApiError::not_found("章节原文无法解析"))?;
    let rows = if direct || meta.local {
        legacy_rows(&src_val, folder, image_registry)
    } else {
        serde_json::from_value::<Vec<BlockRow>>(src_val)
            .map_err(|_| ApiError::internal("站内章节格式异常"))?
    };

    let tr = if dst.is_file() {
        load_json_typed::<BTreeMap<String, String>>(&dst).unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    Ok((rows, dst, tr))
}

pub fn build_chapter_response(
    folder: &Path,
    meta: &BookMeta,
    cid: &str,
    direct: bool,
    image_registry: &ImageRegistry,
) -> Result<(Vec<ChapterBlockResponse>, String), ApiError> {
    let (rows, dst, tr_direct) = load_chapter_blocks(folder, meta, cid, direct, image_registry)?;
    let fname = format!("{}.json", cid);

    if meta.local {
        let data_dir = folder.join("数据");
        let mut cache: HashMap<PathBuf, BTreeMap<String, String>> = HashMap::new();
        cache.insert(dst, tr_direct);
        let mut versions: HashMap<String, BTreeMap<String, String>> = HashMap::new();
        for ed in &meta.editions {
            let merged = edition_text(&data_dir, ed, &fname, &mut cache)
                .map_err(ApiError::bad_request)?;
            versions.insert(ed.clone(), merged);
        }
        let active_tr = versions.get(&meta.edition).cloned().unwrap_or_default();
        let rev = chapter_revision(&active_tr);
        let out = rows
            .into_iter()
            .map(|row| {
                let translated = active_tr.get(&row.id).cloned().unwrap_or_default();
                let mut vmap = BTreeMap::new();
                for (ed, m) in &versions {
                    if let Some(val) = m.get(&row.id) {
                        vmap.insert(ed.clone(), val.clone());
                    }
                }
                ChapterBlockResponse {
                    id: row.id,
                    kind: row.kind,
                    text: row.text,
                    level: row.level,
                    image: row.image,
                    translated,
                    versions: Some(vmap),
                }
            })
            .collect();
        Ok((out, rev))
    } else {
        let rev = chapter_revision(&tr_direct);
        let out = rows
            .into_iter()
            .map(|row| {
                let translated = tr_direct.get(&row.id).cloned().unwrap_or_default();
                ChapterBlockResponse {
                    id: row.id,
                    kind: row.kind,
                    text: row.text,
                    level: row.level,
                    image: row.image,
                    translated,
                    versions: None,
                }
            })
            .collect();
        Ok((out, rev))
    }
}

/// Imports a source book folder into `<books_root>/<key>` as a site book (used for demo auto-import).
pub fn import_site_book(
    source: &Path,
    books_root: &Path,
    data_root: &Path,
    key: &str,
    title: &str,
    author: &str,
    edition: &str,
    start_hint: &str,
    color: u8,
    public: bool,
) -> Result<(), String> {
    if !re_site_key().is_match(key)
        || !re_chapter_id().is_match(edition)
        || RESERVED_DATA_DIRS.contains(&edition)
    {
        return Err("无效书号或译本名".to_string());
    }
    let final_dir = books_root.join(key);
    if final_dir.exists() {
        return Ok(());
    }
    let src_data = source.join("数据");
    let orig_dir = src_data.join("原文");
    let files = chapter_paths(source);
    if files.is_empty() || !orig_dir.is_dir() {
        return Err("没有原文章节".to_string());
    }
    let info = project_info(source);
    let tags = tags_from_project_info(&info);

    fs::create_dir_all(books_root).map_err(|e| e.to_string())?;
    fs::create_dir_all(data_root).map_err(|e| e.to_string())?;
    let tmp = tempfile::tempdir_in(data_root).map_err(|e| e.to_string())?;
    let folder = tmp.path().join(key);
    let image_dir = folder.join("数据").join("资源");

    if let Some(cov) = cover_file(source) {
        fs::create_dir_all(&image_dir).map_err(|e| e.to_string())?;
        if let Some(name) = cov.file_name() {
            fs::copy(&cov, image_dir.join(name)).map_err(|e| e.to_string())?;
        }
    }

    let mut toc = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut cache = HashMap::new();

    for f in &files {
        let fname = f.file_name().unwrap().to_str().unwrap();
        let stem = f.file_stem().unwrap().to_str().unwrap();
        let x = load_json(f).map_err(|e| format!("{}：{}", stem, e))?;
        let tr = edition_text(&src_data, edition, fname, &mut cache)?;
        let tr_val = Value::Object(
            tr.iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        );
        let (errors, _) = validate_chapter(&x, &tr_val, true);
        if let Some(first) = errors.into_iter().next() {
            return Err(format!("{}：{}", stem, first));
        }
        let mut dummy_err = Vec::new();
        let blocks = blocks_of(&x, &mut dummy_err).unwrap();
        if blocks.is_empty() {
            return Err(format!("{}：没有原文段落", stem));
        }
        let mut cleaned = Vec::new();
        let res_root = src_data.join("资源");
        for b in blocks {
            let obj = b.as_object().unwrap();
            let bid = obj.get("id").and_then(|v| v.as_str()).unwrap().to_string();
            if !seen_ids.insert(bid.clone()) {
                return Err(format!("{}：书内段号 {} 重复", stem, bid));
            }
            let kind = obj.get("kind").and_then(|v| v.as_str()).unwrap().to_string();
            let text = obj.get("text").and_then(|v| v.as_str()).map(String::from);
            let level = obj.get("level").cloned();
            let mut image = None;
            if kind == "figure" {
                if let Some(raw_asset) = obj
                    .get("asset")
                    .or_else(|| obj.get("file"))
                    .and_then(|v| v.as_str())
                {
                    let asset_path = source.join(raw_asset);
                    if let Some(canon) = canonical_inside(&asset_path, &res_root) {
                        if let Some(ext) = canon.extension().and_then(|s| s.to_str()) {
                            let ext_l = ext.to_ascii_lowercase();
                            if PICTURE_EXTS.contains(&ext_l.as_str()) && canon.is_file() {
                                let (hash, _) = stream_sha256_file(&canon, OFFLINE_MAX_FILE)
                                    .map_err(|e| e.detail)?;
                                let name = format!("{}.{}", &hash[..32], ext_l);
                                fs::create_dir_all(&image_dir).map_err(|e| e.to_string())?;
                                let dst_img = image_dir.join(&name);
                                if !dst_img.exists() {
                                    fs::copy(&canon, &dst_img).map_err(|e| e.to_string())?;
                                }
                                image = Some(name);
                            }
                        }
                    }
                }
            }
            cleaned.push(BlockRow {
                id: bid,
                kind,
                text,
                level,
                image,
            });
        }

        let label = chapter_title(blocks, &tr)
            .or_else(|| {
                x.as_object()
                    .and_then(|o| o.get("title"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            })
            .unwrap_or_else(|| {
                if toc.is_empty() {
                    "卷首".to_string()
                } else {
                    stem.to_string()
                }
            });
        let order = x
            .as_object()
            .and_then(|o| o.get("order"))
            .and_then(|v| v.as_i64());
        toc.push(TocItem {
            id: stem.to_string(),
            title: label.chars().take(110).collect(),
            order,
        });

        atomic_write_json(&folder.join("数据").join("原文").join(fname), &cleaned)
            .map_err(|e| e.to_string())?;
        atomic_write_json(&folder.join("数据").join(edition).join(fname), &tr)
            .map_err(|e| e.to_string())?;
    }

    if toc.iter().all(|r| r.order.is_some()) {
        toc.sort_by_key(|r| r.order.unwrap_or(0));
    }
    let start = if !start_hint.is_empty() && toc.iter().any(|t| t.id == start_hint) {
        start_hint.to_string()
    } else if let Some(s) = info
        .get("start")
        .and_then(|v| v.as_str())
        .filter(|s| toc.iter().any(|t| t.id == *s))
    {
        s.to_string()
    } else {
        toc[0].id.clone()
    };

    let isbn = info
        .get("isbn")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let stored = StoredSiteBook {
        id: key.to_string(),
        title: title.to_string(),
        author: author.to_string(),
        isbn,
        edition: edition.to_string(),
        public,
        start,
        color: color % 4,
        count: toc.len(),
        toc,
        tags,
        extra: Map::new(),
    };
    atomic_write_json(&folder.join("book.json"), &stored).map_err(|e| e.to_string())?;
    fs::rename(&folder, &final_dir).map_err(|e| format!("移动站内副本失败：{}", e))?;
    Ok(())
}

/// Streams a file in 64 KiB chunks to compute its SHA-256 hex digest and size without loading it into RAM.
pub fn stream_sha256_file(path: &Path, max_bytes: u64) -> Result<(String, u64), ApiError> {
    if is_symlink(path) || !path.is_file() {
        return Err(ApiError::conflict("书中图片暂不可用"));
    }
    let meta = fs::metadata(path).map_err(|_| ApiError::conflict("书中图片暂不可用"))?;
    if meta.len() > max_bytes {
        return Err(ApiError::too_large("图片超过离线保存大小限制"));
    }
    let mut file = File::open(path).map_err(|_| ApiError::conflict("书中图片暂不可用"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|_| ApiError::internal("读取文件失败"))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > max_bytes {
            return Err(ApiError::too_large("图片超过离线保存大小限制"));
        }
        hasher.update(&buf[..n]);
    }
    Ok((hex::encode(hasher.finalize()), total))
}

#[derive(Debug, Clone, Serialize)]
pub struct OfflineFileEntry {
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OfflineManifest {
    pub revision: String,
    pub book: BookSummary,
    pub files: BTreeMap<String, OfflineFileEntry>,
}

pub fn build_offline_manifest(
    folder: &Path,
    meta: &BookMeta,
    image_registry: &ImageRegistry,
) -> Result<OfflineManifest, ApiError> {
    let mut files: BTreeMap<String, OfflineFileEntry> = BTreeMap::new();
    let mut total: u64 = 0;
    let encoded_key = utf8_percent_encode(&meta.id, URL_PATH_SEG).to_string();
    let prefix = format!("/api/book/{}", encoded_key);

    fn add_bytes(
        files: &mut BTreeMap<String, OfflineFileEntry>,
        total: &mut u64,
        path: String,
        body: &[u8],
    ) -> Result<(), ApiError> {
        if files.contains_key(&path) {
            return Ok(());
        }
        let size = body.len() as u64;
        *total += size;
        if size > OFFLINE_MAX_FILE || *total > OFFLINE_MAX_BOOK || files.len() >= OFFLINE_MAX_FILES
        {
            return Err(ApiError::too_large("此书超过离线保存大小限制"));
        }
        let sha = hex::encode(Sha256::digest(body));
        files.insert(path, OfflineFileEntry { sha256: sha, bytes: size });
        Ok(())
    }

    let meta_bytes =
        serde_json::to_vec(meta).map_err(|_| ApiError::internal("序列化元数据失败"))?;
    add_bytes(&mut files, &mut total, prefix.clone(), &meta_bytes)?;

    for entry in &meta.toc {
        let (rows, _) = build_chapter_response(folder, meta, &entry.id, false, image_registry)?;
        let ch_bytes =
            serde_json::to_vec(&rows).map_err(|_| ApiError::internal("序列化章节失败"))?;
        let enc_cid = utf8_percent_encode(&entry.id, URL_PATH_SEG).to_string();
        add_bytes(
            &mut files,
            &mut total,
            format!("{}/chapter/{}", prefix, enc_cid),
            &ch_bytes,
        )?;

        for row in &rows {
            if row.kind == "figure" {
                if let Some(img_name) = &row.image {
                    if re_image_name().is_match(img_name) {
                        let img_url = format!("{}/image/{}", prefix, img_name);
                        if !files.contains_key(&img_url) {
                            let img_path = folder.join("数据").join("资源").join(img_name);
                            let (sha, size) = stream_sha256_file(&img_path, OFFLINE_MAX_FILE)?;
                            total += size;
                            if total > OFFLINE_MAX_BOOK || files.len() >= OFFLINE_MAX_FILES {
                                return Err(ApiError::too_large("此书超过离线保存大小限制"));
                            }
                            files.insert(img_url, OfflineFileEntry { sha256: sha, bytes: size });
                        }
                    }
                }
            }
        }
    }

    let cov = cover_file(folder);
    if let Some(cov_path) = &cov {
        let (sha, size) = stream_sha256_file(cov_path, OFFLINE_MAX_FILE)?;
        total += size;
        if total > OFFLINE_MAX_BOOK || files.len() >= OFFLINE_MAX_FILES {
            return Err(ApiError::too_large("此书超过离线保存大小限制"));
        }
        files.insert(
            format!("{}/cover", prefix),
            OfflineFileEntry { sha256: sha, bytes: size },
        );
    }

    let sorted_pairs: Vec<(&String, &OfflineFileEntry)> = files.iter().collect();
    let rev_bytes =
        serde_json::to_vec(&sorted_pairs).map_err(|_| ApiError::internal("计算离线版本失败"))?;
    let revision = hex::encode(Sha256::digest(&rev_bytes));

    let book_summary = BookSummary {
        id: meta.id.clone(),
        title: meta.title.clone(),
        author: meta.author.clone(),
        isbn: meta.isbn.clone(),
        edition: meta.edition.clone(),
        editions: meta.editions.clone(),
        public: meta.public,
        start: meta.start.clone(),
        color: meta.color,
        count: meta.count,
        cover: cov.is_some(),
        local: false,
        tags: meta.tags.clone(),
    };

    Ok(OfflineManifest {
        revision,
        book: book_summary,
        files,
    })
}
