use crate::catalog::normalize_tags;
use crate::chapter::{
    BlockRow, ChapterBlockResponse, blocks_of, chapter_revision, validate_chapter,
};
use http::StatusCode;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

const URL_PATH_SEG: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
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
    "译文",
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
pub const COVER_EXTS: &[&str] = &["svg", "jpg", "png", "webp", "jpeg"];

pub const OFFLINE_MAX_FILE: u64 = 32 * 1024 * 1024;
pub const OFFLINE_MAX_BOOK: u64 = 160 * 1024 * 1024;
pub const OFFLINE_MAX_FILES: usize = 2500;
pub const IMPORT_MAX_IMAGE: u64 = 256 * 1024 * 1024;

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
    if path.ancestors().any(is_symlink) || root.ancestors().any(is_symlink) {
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub public_source: String,
    #[serde(default, skip_serializing)]
    pub direct_view: bool,
    #[serde(default, flatten)]
    pub languages: BookLanguages,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub public_source: String,
    #[serde(default, skip_serializing)]
    pub direct_view: bool,
    #[serde(default, flatten)]
    pub languages: BookLanguages,
    #[serde(default, skip_serializing)]
    pub bibliography: Map<String, Value>,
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

// Book-local edition IDs remain stable across a directory migration.
fn new_edition_dir(data: &Path, info: &Map<String, Value>, id: &str) -> PathBuf {
    let language = edition_language(info, id).unwrap_or_else(|| "und".into());
    data.join("译文").join(language).join(id)
}

fn language_dirs(data: &Path) -> impl Iterator<Item = PathBuf> {
    let root = data.join("译文");
    let entries = if !is_symlink(&root) { fs::read_dir(root).ok() } else { None };
    entries.into_iter().flatten().flatten().map(|e|e.path()).filter(|path| {
        let Some(code) = path.file_name().and_then(|v|v.to_str()) else { return false };
        (code == "und" || normalize_language(Some(&json!(code))).is_some())
            && !is_symlink(path) && path.is_dir()
    })
}

pub fn edition_dirs(data: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for root in language_dirs(data) {
        for e in fs::read_dir(root).into_iter().flatten().flatten() {
            let p = e.path();
            if p.file_name().and_then(|s|s.to_str()).is_some_and(|s| !RESERVED_DATA_DIRS.contains(&s)
                && !s.starts_with(['.', '_'])) && p.is_dir() && !is_symlink(&p) {
                paths.push(p);
            }
        }
    }
    paths
}

pub fn edition_dir(data: &Path, id: &str) -> PathBuf {
    let mut candidates = language_dirs(data).map(|p| p.join(id))
        .filter(|p| p.is_dir() && !is_symlink(p));
    match candidates.next() {
        None => new_edition_dir(data, &project_info(data.parent().unwrap_or(data)), id),
        Some(p) if candidates.next().is_none() => p,
        _ => data.join("项目.json").join("ambiguous-edition"),
    }
}

pub fn project_info(folder: &Path) -> Map<String, Value> {
    let data = folder.join("数据");
    let path = data.join("项目.json");
    let mut info = if path.is_file() && canonical_inside(&path,folder).is_some() {
        load_json(&path).ok().and_then(|v|v.as_object().cloned()).unwrap_or_default()
    } else { Map::new() };
    if data.join("译文").is_dir() {
        let mut langs = info.get("edition_languages").and_then(Value::as_object).cloned().unwrap_or_default();
        for dir in edition_dirs(&data) {
            if let (Some(id),Some(lang))=(dir.file_name().and_then(|v|v.to_str()),dir.parent().filter(|p|*p!=data).and_then(Path::file_name).and_then(|v|v.to_str())){
                langs.insert(id.to_string(),json!(lang));
            }
        }
        info.insert("edition_languages".into(),Value::Object(langs));
    }
    info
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


/// Explicit public discovery metadata contract. Older tags/isbn/internal notes
/// remain in storage but are not part of the public reader metadata.
fn discovery_fields(info: &Map<String, Value>) -> (Vec<String>, String) {
    let mut tags = Vec::new();
    let mut seen = HashSet::new();
    if let Some(list) = info.get("public_tags").and_then(Value::as_array) {
        for raw in list.iter().take(100).filter_map(Value::as_str) {
            let tag: String = raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
            let key: String = tag.chars().flat_map(|c| match c {
                'ß' | 'ẞ' => vec!['s','s'],
                'ς' => vec!['σ'],
                _ => c.to_lowercase().collect(),
            }).collect();
            if !tag.is_empty() && seen.insert(key) {
                tags.push(tag);
            }
        }
    }
    let source = info.get("public_source").and_then(Value::as_str).map(|s|
        s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect()
    ).unwrap_or_default();
    (tags, source)
}

fn add_discovery(value: &mut Value, tags: &[String], source: &str) {
    if !tags.is_empty() { value["public_tags"] = json!(tags); }
    if !source.is_empty() { value["public_source"] = json!(source); }
}

// Explicit, bounded publication metadata. Legacy top-level ISBN and private
// project fields are not promoted to a new edition's bibliographic identity.
pub(crate) fn bibliographic_fields(info: &Map<String, Value>, edition: &str) -> Map<String, Value> {
    fn clean(value: &Value, limit: usize) -> Option<Value> {
        let text = value.as_str()?.trim();
        if text.is_empty() || text.chars().count()>limit || text.chars().any(|c| (c<'\u{20}' && !matches!(c,'\t'|'\n'|'\r')) || c=='\u{7f}') { return None; }
        Some(json!(text))
    }
    fn isbn(value: &Value) -> Option<Value> {
        let raw: String = value.as_str()?.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        let raw = raw.to_ascii_uppercase();
        let bytes = raw.as_bytes();
        let valid = match bytes.len() {
            10 => bytes.iter().enumerate().all(|(i,b)| b.is_ascii_digit() || (i==9 && *b==b'X')) &&
                bytes.iter().enumerate().map(|(i,b)| (if *b==b'X' {10} else {(*b-b'0') as usize}) * (10-i)).sum::<usize>() % 11 == 0,
            13 => (raw.starts_with("978") || raw.starts_with("979")) && bytes.iter().all(u8::is_ascii_digit) &&
                bytes.iter().enumerate().map(|(i,b)| (*b-b'0') as usize * if i%2==0 {1} else {3}).sum::<usize>() % 10 == 0,
            _ => false
        };
        valid.then(||json!(raw))
    }
    fn source_url(value: &Value) -> Option<Value> {
        let clean_value=clean(value,2048)?;
        let raw=clean_value.as_str()?;
        if raw.chars().any(char::is_whitespace) || raw.contains('\\') || raw.contains('?') { return None; }
        let (scheme, rest)=raw.split_once("://")?;
        let authority=rest.split(['/', '#']).next()?;
        if !matches!(scheme.to_ascii_lowercase().as_str(),"http"|"https") || authority.is_empty() || authority.contains('@') { return None; }
        let url=reqwest::Url::parse(raw).ok()?;
        let host=url.domain()?.trim_end_matches('.');
        let public_host=Regex::new(r"^(?:[a-z0-9-]+\.)+[a-z][a-z0-9-]*$").ok()?;
        if !matches!(url.port(),None|Some(80)|Some(443)) || !public_host.is_match(host) ||
            [".local",".localhost",".lan",".internal",".home.arpa",".invalid",".onion"].iter().any(|suffix|host.ends_with(*suffix)) { return None; }
        Some(clean_value)
    }
    fn edition_info(value: &Value, names: &[&str]) -> Option<Value> {
        let input = value.as_object()?;
        let mut out = Map::new();
        for name in names {
            let Some(v) = input.get(*name) else { continue; };
            let checked = match *name {
                "year" => v.as_u64().filter(|year| *year>0 && *year<=9999).map(|year|json!(year)),
                "isbn" => isbn(v),
                "source_url" => source_url(v),
                "language" => normalize_language(Some(v)).map(|lang|json!(lang)),
                "description"|"coverage" => clean(v,2000),
                _ => clean(v,300),
            };
            if let Some(v)=checked { out.insert((*name).into(),v); }
        }
        (!out.is_empty()).then(||Value::Object(out))
    }
    let mut out = Map::new();
    if let Some(v)=info.get("description").and_then(|v|clean(v,2000)) { out.insert("description".into(),v); }
    if let Some(v)=info.get("source_edition").and_then(|v|edition_info(v,&["title","editor","publisher","year","pages","source_url","isbn","description"])) { out.insert("source_edition".into(),v); }
    if let Some(v)=info.get("edition_metadata").and_then(Value::as_object).and_then(|m|m.get(edition)).and_then(|v| edition_info(v,&["title","translator","description","coverage","year","isbn"])) { out.insert("edition_metadata".into(),json!({(edition):v})); }
    if let Some(references)=info.get("reference_editions").and_then(Value::as_array) {
        let values: Vec<_>=references.iter().take(20).filter_map(|v|edition_info(v,&["title","author","editor","translator","publisher","year","pages","isbn","source_url","description","language"])).collect();
        if !values.is_empty() { out.insert("reference_editions".into(),json!(values)); }
    }
    out
}

#[cfg(test)]
#[test]
fn bibliographic_projection_is_edition_specific_and_bounded() {
    let value = json!({
        "description":"work",
        "isbn":"9780306406157",
        "source_edition":{"title":"German source","isbn":"978-0-306-40615-7","source_url":"https://example.org/work","secret":"private"},
        "edition_metadata":{"V1":{"description":"Chinese","coverage":"First chapter","isbn":"invalid"},"V2":{"description":"English"}},
        "reference_editions":[{"title":"Reference","isbn":"0306406152","source_url":"http://192.168.1.1/private","language":"德语"},{"year":-1},{"description":"oversize".repeat(300),"source_url":"https://host.example:8443/private"},{"source_url":"https://@host.example/private"},{"source_url":"https://test.onion/private"},{"source_url":"https://host.example/?private"}],
        "private_notes":"private"
    });
    let info = value.as_object().unwrap();
    let one=bibliographic_fields(info,"V1");
    assert_eq!(one["source_edition"]["isbn"],"9780306406157");
    assert_eq!(one["reference_editions"][0]["isbn"],"0306406152");
    assert_eq!(one["reference_editions"][0]["language"],"de");
    assert_eq!(one["reference_editions"].as_array().unwrap().len(),1);
    assert_eq!(one["edition_metadata"]["V1"]["description"],"Chinese");
    assert!(one["edition_metadata"].get("V2").is_none());
    assert!(one.get("isbn").is_none());
    assert!(one["edition_metadata"]["V1"].get("isbn").is_none());
    assert!(!json!(one).to_string().contains("private"));
    assert_eq!(bibliographic_fields(info,"V2")["edition_metadata"]["V2"]["description"],"English");
    assert!(bibliographic_fields(&Map::new(),"V1").is_empty());
}

/// Language metadata is optional for old books. Only valid, readable translated
/// blocks contribute to the public list; arbitrary project fields never escape.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookLanguages {
    pub source_language: Option<String>,
    pub translation_languages: Vec<String>,
    pub edition_languages: BTreeMap<String, String>,
}

pub fn normalize_language(raw: Option<&Value>) -> Option<String> {
    let raw = raw?.as_str()?.trim().to_lowercase().replace('_', "-");
    let code = match raw.as_str() {
        "" | "auto" | "unknown" | "und" | "mul" | "zxx" | "未知" => return None,
        "english" | "英语" | "英文" | "eng" => "en",
        "chinese" | "中文" | "汉语" | "chi" | "zho" => "zh",
        "japanese" | "日语" | "日文" | "jpn" => "ja",
        "简体中文" | "zh-cn" | "zh-hans" => "zh-hans",
        "繁体中文" | "zh-tw" | "zh-hant" => "zh-hant",
        "french" | "法语" | "fra" | "fre" => "fr",
        "german" | "德语" | "deu" | "ger" => "de",
        "spanish" | "西班牙语" | "spa" => "es",
        "russian" | "俄语" | "rus" => "ru",
        "korean" | "韩语" | "kor" => "ko",
        _ => raw.as_str(),
    };
    let mut parts = code.split('-');
    let base = parts.next()?;
    if !(2..=3).contains(&base.len()) || !base.bytes().all(|b| b.is_ascii_lowercase())
        || code.len() > 35 || !parts.all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric())) {
        return None;
    }
    Some(code.to_string())
}

/// An explicit invalid/unknown mapping must not silently inherit the legacy
/// target language. Absent entries use the original single-language contract.
fn edition_language(info: &Map<String, Value>, edition: &str) -> Option<String> {
    let mapping = info.get("edition_languages").and_then(Value::as_object);
    normalize_language(mapping.and_then(|m| m.get(edition)).or_else(|| info.get("target_language")))
}

fn readable_translation(src: &Value, tr: &BTreeMap<String, String>) -> bool {
    raw_blocks(src).iter().any(|row| {
        let kind = row.get("kind").and_then(Value::as_str).unwrap_or("");
        !matches!(kind, "figure" | "gap") && row.get("id").and_then(Value::as_str)
            .and_then(|id| tr.get(id)).is_some_and(|t| !t.trim().is_empty())
    })
}

/// Short circuit per edition after the first actual readable translated block.
/// Site copies are constrained to their stored TOC, never unlisted chapters.
fn book_languages(
    folder: &Path, info: &Map<String, Value>, editions: &[String], files: &[PathBuf], inherit: bool,
) -> BookLanguages {
    let mut languages = BookLanguages { source_language: normalize_language(info.get("source_language")),
        ..Default::default() };
    let dir = folder.join("数据");
    let mut unique = Vec::new();
    for edition in editions {
        let Some(language) = edition_language(info, edition) else { continue; };
        let base = edition_dir(&dir, edition);
        if !base.is_dir() || canonical_inside(&base, folder).is_none() { continue; }
        languages.edition_languages.insert(edition.clone(), language.clone());
        if unique.contains(&language) { continue; }
        let chain = inherit.then(|| version_chain_with_info(&dir, edition, info));
        let readable = files.iter().any(|file| {
            let Some(name) = file.file_name().and_then(|v| v.to_str()) else { return false; };
            let path = base.join(name);
            let translation = if let Some(chain) = &chain {
                edition_text_from_chain(&dir, chain, name, &mut HashMap::new()).ok()
            } else if path.is_file() && canonical_inside(&path, folder).is_some() {
                load_json_typed::<BTreeMap<String, String>>(&path).ok()
            } else { None };
            let Some(tr) = translation else { return false; };
            if !tr.values().any(|t| !t.trim().is_empty()) { return false; }
            load_json(file).ok().is_some_and(|src| readable_translation(&src, &tr))
        });
        if readable { unique.push(language); }
    }
    unique.sort();
    languages.translation_languages = unique;
    languages
}

// Only the site operator's explicit list may expose additional translations.
// Never scan a manuscript tree for public editions.
fn site_editions(folder: &Path, stored: &StoredSiteBook) -> Vec<String> {
    let mut editions = vec![stored.edition.clone()];
    let data = folder.join("数据");
    if let Some(extra) = stored.extra.get("published_editions").and_then(Value::as_array) {
        for key in extra.iter().filter_map(Value::as_str) {
            if !re_chapter_id().is_match(key) || RESERVED_DATA_DIRS.contains(&key)
                || editions.iter().any(|ed| ed == key) { continue; }
            let path = data.join(key);
            if !is_symlink(&path) && path.is_dir() && canonical_inside(&path, folder).is_some() {
                editions.push(key.to_owned());
            }
        }
    }
    editions
}

fn site_languages(folder: &Path, stored: &StoredSiteBook, editions: &[String]) -> BookLanguages {
    // Old site records with no language metadata need no chapter scan.
    if editions.iter().all(|ed| edition_language(&stored.extra, ed).is_none()) {
        return BookLanguages { source_language: normalize_language(stored.extra.get("source_language")),
            ..Default::default() };
    }
    let files: Vec<_> = stored.toc.iter().filter(|c| re_chapter_id().is_match(&c.id))
        .map(|c| folder.join("数据/原文").join(format!("{}.json", c.id)))
        .filter(|p| canonical_inside(p, folder).is_some()).collect();
    book_languages(folder, &stored.extra, editions, &files, false)
}

fn add_languages(value: &mut Value, languages: &BookLanguages) {
    value["source_language"] = json!(languages.source_language);
    value["translation_languages"] = json!(languages.translation_languages);
    value["edition_languages"] = json!(languages.edition_languages);
}

/// Wire projection shared by HTTP and offline-manifest hashing.
pub fn public_summary_value(s: &BookSummary) -> Value {
    let mut value = json!({"id":s.id,"title":s.title,"author":s.author,
        "edition":s.edition,"public":s.public,"start":s.start,"color":s.color,
        "count":s.count,"cover":s.cover});
    if s.local || s.direct_view || s.editions.len()>1 {
        value["local"] = json!(s.local);
        value["editions"] = json!(s.editions);
    }
    add_discovery(&mut value,&s.public_tags,&s.public_source);
    add_languages(&mut value,&s.languages);
    value
}

pub fn public_meta_value(m: &BookMeta) -> Value {
    let mut value = json!({"id":m.id,"title":m.title,"author":m.author,
        "edition":m.edition,"public":m.public,"start":m.start,"color":m.color,
        "count":m.count,"toc":m.toc});
    if m.local || m.direct_view || m.editions.len()>1 {
        value["local"] = json!(m.local);
        value["editions"] = json!(m.editions);
        value["cover"] = json!(m.cover);
    }
    add_discovery(&mut value,&m.public_tags,&m.public_source);
    add_languages(&mut value,&m.languages);
    if let Some(obj)=value.as_object_mut() { obj.extend(m.bibliography.clone()); }
    value
}

pub fn direct_id(folder: &Path) -> String {
    direct_id_with_info(folder, &project_info(folder))
}

fn direct_id_with_info(folder: &Path, info: &Map<String, Value>) -> String {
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
    if !res_dir.is_dir() { return None; }
    let standard = COVER_EXTS.iter().map(|ext| res_dir.join(format!("封面.{ext}")));
    let legacy = ["图片", "images"].into_iter()
        .map(|sub| res_dir.join("原文").join(sub))
        .filter(|dir| dir.is_dir())
        .flat_map(|dir| ["jpg","jpeg","png","webp"].into_iter()
            .map(move |ext| dir.join(format!("cover.{ext}"))));
    for candidate in standard.chain(legacy) {
        if candidate.is_file() && !is_symlink(&candidate) {
            if canonical_inside(&candidate, &res_dir).is_some() && canonical_inside(&candidate,folder).is_some() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn chapter_paths(folder: &Path) -> Vec<PathBuf> {
    let orig = folder.join("数据").join("原文");
    if canonical_inside(&orig,folder).is_none() { return Vec::new(); }
    let Ok(entries) = fs::read_dir(&orig) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && canonical_inside(p,&orig).is_some()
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
    let info = data_dir.parent().map(project_info).unwrap_or_default();
    version_chain_with_info(data_dir, edition, &info)
}

fn version_chain_with_info(data_dir: &Path, edition: &str, info: &Map<String, Value>) -> Vec<String> {
    let mut chain = vec![edition.to_string()];
    let language = edition_language(info, edition);
    if let Some(caps) = re_numeric_edition().captures(edition) {
        if let Ok(num) = caps[1].parse::<u64>() {
            let inherit_marker = data_dir
                .join("参考")
                .join("版本继承")
                .join(format!("{}.json", edition));
            if num > 1 && !inherit_marker.is_file() {
                {
                    let mut older: Vec<(u64, String)> = edition_dirs(data_dir).into_iter()
                        .filter_map(|path| {
                            if !path.is_dir() || canonical_inside(&path,data_dir).is_none() {
                                return None;
                            }
                            let name = path.file_name()?.to_str()?.to_string();
                            let c = re_numeric_edition().captures(&name)?;
                            let n = c[1].parse::<u64>().ok()?;
                            if n < num && edition_language(info, &name) == language { Some((n, name)) } else { None }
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
    edition_text_from_chain(data_dir, &version_chain(data_dir, edition), filename, cache)
}

pub(crate) fn edition_text_from_chain(
    data_dir: &Path, chain: &[String], filename: &str,
    cache: &mut HashMap<PathBuf, BTreeMap<String, String>>,
) -> Result<BTreeMap<String, String>, String> {
    let mut merged: BTreeMap<String, String> = BTreeMap::new();
    for name in chain {
        let path = edition_dir(data_dir,name).join(filename);
        if !cache.contains_key(&path) {
            let map = if path.is_file() && canonical_inside(&path,data_dir).is_some() {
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
                && crate::chapter::original_text(obj)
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
        crate::chapter::original_text(b)
            .unwrap_or("")
            .to_string()
    };

    if headings.len() >= 3 {
        let marker = headings[0];
        let part = headings[1];
        let chapter = headings[2];
        let marker_txt = crate::chapter::original_text(marker)
            .unwrap_or("")
            .trim();
        let part_lvl = value_to_level_str(part.get("level"));
        let ch_lvl = value_to_level_str(chapter.get("level")).unwrap_or_else(|| "1".to_string());
        let ch_txt = crate::chapter::original_text(chapter)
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
        let text = crate::chapter::original_text(obj)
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
    local_summary_with_projection(folder, edition, direct, true)
}

/// Exact search does not consume cover or readable-language metadata. Avoid
/// loading chapter bodies solely for these fields, but retain every directory,
/// edition and source-only validity check used by the full shelf summary.
/// This is not a persistent cache: all authority and metadata are read afresh.
pub(crate) fn local_search_summary(
    folder: &Path, edition: Option<&str>, direct: bool,
) -> Result<Option<BookSummary>, ApiError> {
    local_summary_with_projection(folder, edition, direct, false)
}

fn local_summary_with_projection(
    folder: &Path, edition: Option<&str>, direct: bool, shelf_fields: bool,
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

    // The edition scan already walks every translation directory. Reuse its exact
    // filename matches; on incomplete listings or unusual spellings keep the old
    // lookup so case-insensitive/normalizing filesystems retain their behavior.
    let mut translated_stems = HashSet::new();
    let mut listing_complete = true;
    let mut ranks: HashMap<String, (i64, usize, String)> = HashMap::new();
    {
        let mut ids = HashSet::new();
        for path in edition_dirs(&data_dir) {
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if RESERVED_DATA_DIRS.contains(&name)
                || name.starts_with('.')
                || name.starts_with('_')
                || !path.is_dir()
                || canonical_inside(&path,&data_dir).is_none()
            {
                continue;
            }
            if !ids.insert(name.to_lowercase()) { return Err(ApiError::bad_request("译本 ID 重复")); }
            let mut count = 0;
            match fs::read_dir(&path) {
                Ok(entries) => for entry in entries {
                    let Ok(entry) = entry else { listing_complete = false; continue; };
                    let p = entry.path();
                    let ext = p.extension().and_then(|s| s.to_str());
                    if !ext.is_some_and(|ext| ext.eq_ignore_ascii_case("json")) { continue; }
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                    if ext != Some("json") { listing_complete = false; continue; }
                    let Some(key) = stems.get(stem) else { listing_complete = false; continue; };
                    if p.is_file() {
                        if canonical_inside(&p, &path).is_none() { listing_complete = false; continue; }
                        translated_stems.insert(key.as_str());
                        count += 1;
                    }
                },
                Err(_) => listing_complete = false,
            }
            if count > 0 {
                let num = re_numeric_edition()
                    .captures(name)
                    .and_then(|c| c[1].parse::<i64>().ok())
                    .unwrap_or(-1);
                ranks.insert(name.to_string(), (num, count, name.to_string()));
            }
        }
    }

    let has_editions = !ranks.is_empty();
    if !has_editions {
        // A genuine source-only book is readable without inventing a translation.
        if direct && !files.iter().any(|f| load_json(f).ok().is_some_and(|src|
            raw_blocks(&src).iter().any(|row| row.get("id").and_then(Value::as_str).is_some()
                && row.get("text").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty())))) {
            return Ok(None);
        }
        ranks.insert("V1".to_string(), (1, 0, "V1".to_string()));
    }

    let info = project_info(folder);
    let edition=edition.filter(|ed|!ed.is_empty());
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

    let key = direct_id_with_info(folder, &info);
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
    let (public_tags, public_source) = discovery_fields(&info);

    let count = files.len();
    let languages = if shelf_fields {
        let mut candidates = files;
        if listing_complete {
            candidates.retain(|f| f.file_stem().and_then(|s| s.to_str()).is_some_and(|s| translated_stems.contains(s)));
        }
        book_languages(folder, &info, if has_editions { &editions } else { &[] }, &candidates, !direct)
    } else {
        BookLanguages::default()
    };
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
        count,
        cover: shelf_fields && cover_file(folder).is_some(),
        local: !direct,
        tags,
        public_tags,
        public_source,
        direct_view: direct,
        languages,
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
    let base = edition_dir(&data_dir,&info.edition);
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
                    let p = edition_dir(&data_dir,v).join(fname);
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
    let bibliography = bibliographic_fields(&project_info(folder), &info.edition);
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
        public_tags: info.public_tags,
        public_source: info.public_source,
        direct_view: info.direct_view,
        languages: info.languages,
        bibliography,
        toc,
        chapters,
    })
}

pub fn load_site_book_stored(folder: &Path) -> Result<StoredSiteBook, ApiError> {
    let path = folder.join("book.json");
    if !path.is_file() || canonical_inside(&path,folder).is_none() {
        return Err(ApiError::not_found("未找到书籍"));
    }
    let stored = load_json_typed::<StoredSiteBook>(&path).map_err(|_| ApiError::not_found("书籍元数据无效"))?;
    if folder.file_name().and_then(|n|n.to_str()) != Some(stored.id.as_str())
        || !re_site_key().is_match(&stored.id) || !re_chapter_id().is_match(&stored.edition)
        || RESERVED_DATA_DIRS.contains(&stored.edition.as_str()) {
        return Err(ApiError::not_found("书籍元数据无效"));
    }
    Ok(stored)
}

pub fn site_meta_from_stored(folder: &Path, stored: &StoredSiteBook) -> BookMeta {
    let tags = normalize_tags(&stored.tags);
    let cover = cover_file(folder).is_some();
    let editions = site_editions(folder, stored);
    let (public_tags, public_source)=discovery_fields(&stored.extra);
    BookMeta {
        id: stored.id.clone(),
        title: stored.title.clone(),
        author: stored.author.clone(),
        isbn: stored.isbn.clone(),
        edition: stored.edition.clone(),
        languages: site_languages(folder, stored, &editions),
        editions,
        public: stored.public,
        start: stored.start.clone(),
        color: stored.color,
        count: stored.count,
        cover,
        local: false,
        tags,
        public_tags,
        public_source,
        direct_view:false,
        bibliography: bibliographic_fields(&stored.extra, &stored.edition),
        toc: stored.toc.clone(),
        chapters: stored.toc.clone(),
    }
}

pub fn site_summary_from_stored(folder: &Path, stored: &StoredSiteBook) -> BookSummary {
    site_summary_with_projection(folder, stored, true)
}

pub(crate) fn site_search_summary_from_stored(folder: &Path, stored: &StoredSiteBook) -> BookSummary {
    site_summary_with_projection(folder, stored, false)
}

fn site_summary_with_projection(folder: &Path, stored: &StoredSiteBook, shelf_fields: bool) -> BookSummary {
    let (public_tags, public_source)=discovery_fields(&stored.extra);
    let editions = site_editions(folder, stored);
    BookSummary {
        id: stored.id.clone(),
        title: stored.title.clone(),
        author: stored.author.clone(),
        isbn: stored.isbn.clone(),
        edition: stored.edition.clone(),
        languages: if shelf_fields { site_languages(folder, stored, &editions) } else { BookLanguages::default() },
        editions,
        public: stored.public,
        start: stored.start.clone(),
        color: stored.color,
        count: stored.count,
        cover: shelf_fields && cover_file(folder).is_some(),
        local: false,
        tags: normalize_tags(&stored.tags),
        public_tags,
        public_source,
        direct_view:false,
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
    let data = folder.join("数据");
    let dst = edition_dir(&data, &meta.edition).join(&fname);
    if !src.is_file() || canonical_inside(&src,folder).is_none() || dst.ancestors().any(is_symlink)
        || (dst.exists() && canonical_inside(&dst,folder).is_none())
        || (dst.parent().is_some_and(|p|p.exists() && canonical_inside(p,folder).is_none())) {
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
        load_json_typed::<BTreeMap<String, String>>(&dst).map_err(|_|ApiError::internal("译文格式异常"))?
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
        if let Some(ext) = cov.extension().and_then(|s| s.to_str()) {
            fs::copy(&cov, image_dir.join(format!("封面.{ext}"))).map_err(|e| e.to_string())?;
        }
    }

    let mut toc = Vec::new();
    let translated_dir = new_edition_dir(&folder.join("数据"), &info, edition);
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
            let text = crate::chapter::original_text(obj).map(String::from);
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
                                let (hash, _) = stream_sha256_file(&canon, IMPORT_MAX_IMAGE)
                                    .map_err(|e| {
                                        if e.status == StatusCode::PAYLOAD_TOO_LARGE {
                                            "图片超过站内导入大小限制".to_string()
                                        } else {
                                            e.detail
                                        }
                                    })?;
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
        atomic_write_json(&translated_dir.join(fname), &tr)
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
    let (public_tags, public_source)=discovery_fields(&info);
    let mut extra=bibliographic_fields(&info,edition);
    if !public_tags.is_empty(){extra.insert("public_tags".into(),json!(public_tags));}
    if !public_source.is_empty(){extra.insert("public_source".into(),json!(public_source));}
    if let Some(source) = normalize_language(info.get("source_language")) {
        extra.insert("source_language".into(), json!(source));
    }
    if let Some(language) = edition_language(&info, edition) {
        extra.insert("edition_languages".into(), json!({(edition):language}));
    }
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
        extra,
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
    pub book: Value,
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
        serde_json::to_vec(&public_meta_value(meta)).map_err(|_| ApiError::internal("序列化元数据失败"))?;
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
                            if canonical_inside(&img_path,folder).is_none(){return Err(ApiError::conflict("书中图片暂不可用"));}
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
        public_tags:meta.public_tags.clone(),
        public_source:meta.public_source.clone(),
        direct_view:false,
        languages:meta.languages.clone(),
    };

    Ok(OfflineManifest {
        revision,
        book: public_summary_value(&book_summary),
        files,
    })
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    use crate::catalog::{ExactSearchEngine, ExactSearchField};

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root=tempfile::tempdir().unwrap();
        let folder=root.path().join("public");
        fs::create_dir_all(folder.join("数据/原文")).unwrap();
        fs::create_dir_all(folder.join("数据/译文/zh/V1")).unwrap();
        atomic_write_json(&folder.join("book.json"), &json!({
            "id":"public","title":"Book","author":"Author","edition":"V1","public":true,
            "start":"C001","color":0,"count":1,"toc":[{"id":"C001","title":"Chapter","order":null}],
            "public_tags":["  Straße  ","STRASSE","科 学"],"public_source":"  Public   Source  ",
            "isbn":"privateisbn","tags":["历史"],"private":"secret"
        })).unwrap();
        atomic_write_json(&folder.join("数据/原文/C001.json"), &json!([{"id":"one","kind":"paragraph","text":"legitimate"}])).unwrap();
        atomic_write_json(&folder.join("数据/译文/zh/V1/C001.json"), &json!({"one":"译文"})).unwrap();
        atomic_write_json(&folder.join("数据/原文/PRIVATE.json"), &json!([{"id":"secret","kind":"paragraph","text":"privatecontent"}])).unwrap();
        (root,folder)
    }
    #[test]
    fn exact_projection_retains_source_only_validity_and_search_fields() {
        let (_root, folder)=fixture();
        let data=folder.join("数据");
        atomic_write_json(&data.join("项目.json"),&json!({"title":"old-title", "reader_id":"b123456789abc", "source_language":"en", "target_language":"zh", "public_tags":["science"]})).unwrap();
        let full=local_summary(&folder,None,true).unwrap().unwrap();
        let lite=local_search_summary(&folder,None,true).unwrap().unwrap();
        assert_eq!(full.id,lite.id); assert_eq!(full.title,lite.title);
        assert_eq!(full.edition,lite.edition); assert_eq!(full.public_tags,lite.public_tags);
        assert_eq!(full.count,lite.count); assert_eq!(full.local,lite.local);
        assert_eq!(full.direct_view,lite.direct_view);
        assert_eq!(full.languages.translation_languages,["zh"]);
        assert!(lite.languages.translation_languages.is_empty());
        let engine=ExactSearchEngine::new();
        for (field, query) in [(ExactSearchField::Title,"old-title"),(ExactSearchField::Tag,"science"),(ExactSearchField::Content,"legitimate"),(ExactSearchField::All,"legitimate")] {
            let a=engine.search(&[(folder.clone(),full.clone())],query,field,&[],None,None);
            let b=engine.search(&[(folder.clone(),lite.clone())],query,field,&[],None,None);
            assert_eq!(serde_json::to_value(a).unwrap(),serde_json::to_value(b).unwrap());
        }
        fs::remove_dir_all(data.join("译文/zh/V1")).unwrap();
        assert!(local_search_summary(&folder,None,true).unwrap().is_some());
        atomic_write_json(&data.join("原文/C001.json"),&json!([])).unwrap();
        atomic_write_json(&data.join("原文/PRIVATE.json"),&json!([])).unwrap();
        assert!(local_summary(&folder,None,true).unwrap().is_none());
        assert!(local_search_summary(&folder,None,true).unwrap().is_none());
    }

    #[test]
    fn multilingual_and_source_only_regressions() {
        let (_root, folder)=fixture();
        let dir=folder.join("数据");
        atomic_write_json(&dir.join("项目.json"), &json!({
            "source_language":"English","target_language":"zh",
            "edition_languages":{"V2":"zh","V3":"jpn","EMPTY":"fr","BAD":"auto","MISSING":"ko"}
        })).unwrap();
        atomic_write_json(&dir.join("译文/zh/V2/C001.json"), &json!({"one":"二版"})).unwrap();
        atomic_write_json(&dir.join("译文/ja/V3/C001.json"), &json!({"one":"日本語"})).unwrap();
        atomic_write_json(&dir.join("译文/fr/EMPTY/C001.json"), &json!({"one":"   ","orphan":"false"})).unwrap();
        atomic_write_json(&dir.join("译文/und/BAD/C001.json"), &json!({"one":"unknown"})).unwrap();
        let wire=public_summary_value(&local_summary(&folder,None,true).unwrap().unwrap());
        assert_eq!(wire["source_language"],"en");
        assert_eq!(wire["translation_languages"],json!(["ja","zh"]));
        assert_eq!(wire["edition_languages"],json!({"V1":"zh","V2":"zh","V3":"ja","EMPTY":"fr"}));
        atomic_write_json(&dir.join("译文/zh/V2/C001.json"),&json!({})).unwrap();
        atomic_write_json(&dir.join("译文/ja/V3/C001.json"),&json!({})).unwrap();
        assert_eq!(edition_text(&dir,"V2","C001.json",&mut HashMap::new()).unwrap()["one"],"译文");
        assert!(edition_text(&dir,"V3","C001.json",&mut HashMap::new()).unwrap().is_empty());
        let meta=local_meta(&folder,Some("V3"),false,&TocCache::default()).unwrap();
        assert_eq!(meta.languages.translation_languages,vec!["zh"]);
        let (rows,_)=build_chapter_response(&folder,&meta,"C001",false,&ImageRegistry::default()).unwrap();
        assert_eq!(rows[0].translated,"");
        for ed in ["V1","V2","V3","EMPTY","BAD"] { fs::remove_dir_all(edition_dir(&dir,ed)).unwrap(); }
        let meta=local_meta(&folder,None,true,&TocCache::default()).unwrap();
        assert_eq!(public_meta_value(&meta)["translation_languages"],json!([]));
        assert_eq!(public_meta_value(&meta)["edition_languages"],json!({}));
        let (rows,_)=build_chapter_response(&folder,&meta,"C001",true,&ImageRegistry::default()).unwrap();
        assert_eq!(rows[0].text.as_deref(),Some("legitimate"));
        assert!(rows[0].translated.is_empty());
        atomic_write_json(&dir.join("项目.json"),&json!({"source_language":26,"target_language":"unknown","edition_languages":"bad"})).unwrap();
        assert!(local_summary(&folder,None,true).unwrap().unwrap().languages.source_language.is_none());
    }

    #[test]
    fn sparse_languages_ignore_broken_files_without_hiding_other_readable_chapters() {
        let (_root, folder) = fixture();
        let dir = folder.join("数据");
        atomic_write_json(&dir.join("项目.json"), &json!({
            "target_language":"zh", "edition_languages":{"V2":"ja","V3":"zh","V4":"ja"}
        })).unwrap();
        atomic_write_json(&dir.join("原文/C002.json"), &json!([{"id":"two","text":"More"}])).unwrap();
        atomic_write_json(&dir.join("译文/zh/V1/C001.json"), &json!({"one":17})).unwrap();
        atomic_write_json(&dir.join("译文/ja/V2/C001.json"), &json!({"one":"   "})).unwrap();
        atomic_write_json(&dir.join("译文/zh/V3/C001.json"), &json!({"one":"坏文件不可继承"})).unwrap();
        atomic_write_json(&dir.join("译文/ja/V4/C002.json"), &json!({"absent":"orphan"})).unwrap();
        let summary = || local_summary(&folder, None, false).unwrap().unwrap();
        let first = summary();
        assert!(first.languages.translation_languages.is_empty());
        assert_eq!(first.languages.edition_languages.len(), 4);
        atomic_write_json(&dir.join("译文/zh/V1/C002.json"), &json!({"two":"可读"})).unwrap();
        assert_eq!(summary().languages.translation_languages, ["zh"]);
        atomic_write_json(&dir.join("译文/ja/V4/C002.json"), &json!({"two":"日本語"})).unwrap();
        let last = summary();
        assert_eq!(last.languages.translation_languages, ["ja","zh"]);
        assert_eq!(last.languages.edition_languages, first.languages.edition_languages);
        assert_eq!(last.count, first.count);
        fs::remove_file(dir.join("译文/zh/V1/C002.json")).unwrap();
        atomic_write_json(&dir.join("参考/版本继承/V3.json"), &json!({})).unwrap();
        // Independent V3 no longer inherits the broken V1 file.
        assert_eq!(summary().languages.translation_languages, ["ja","zh"]);
    }

    #[test]
    fn site_language_metadata_respects_toc_and_imported_edition() {
        let (root,folder)=fixture();
        let mut stored=load_site_book_stored(&folder).unwrap();
        stored.extra.insert("source_language".into(),json!("en"));
        stored.extra.insert("edition_languages".into(),json!({"V1":"zh","V9":"ja"}));
        atomic_write_json(&folder.join("数据/译文/zh/V1/C001.json"),&json!({"one":"  "})).unwrap();
        atomic_write_json(&folder.join("数据/译文/zh/V1/PRIVATE.json"),&json!({"secret":"hidden"})).unwrap();
        let wire=public_meta_value(&site_meta_from_stored(&folder,&stored));
        assert_eq!(wire["edition_languages"],json!({"V1":"zh"}));
        assert_eq!(wire["translation_languages"],json!([]));
        let dir=folder.join("数据");
        atomic_write_json(&dir.join("项目.json"),&json!({"source_language":"en","target_language":"zh","edition_languages":{"V1":"ja"}})).unwrap();
        fs::remove_dir_all(dir.join("译文/zh/V1")).unwrap();
        atomic_write_json(&dir.join("译文/ja/V1/C001.json"),&json!({"one":"日本語"})).unwrap();
        import_site_book(&folder,&root.path().join("copies"),root.path(),"imported","Book","Author","V1","C001",0,false).unwrap();
        let imported=root.path().join("copies/imported");
        let meta=site_meta_from_stored(&imported,&load_site_book_stored(&imported).unwrap());
        assert_eq!(meta.languages.source_language.as_deref(),Some("en"));
        assert_eq!(meta.languages.translation_languages,vec!["ja"]);
        assert_eq!(meta.languages.edition_languages["V1"],"ja");
    }

    #[test]
    fn current_public_projection_and_search_are_allowlisted() {
        let (_root,folder)=fixture();
        let stored=load_site_book_stored(&folder).unwrap();
        let summary=site_summary_from_stored(&folder,&stored);
        let meta=site_meta_from_stored(&folder,&stored);
        let value=public_meta_value(&meta);
        assert_eq!(value["public_tags"],json!(["Straße","科 学"]));
        assert_eq!(value["public_source"],"Public Source");
        assert!(value.get("isbn").is_none());
        assert!(value.get("tags").is_none());
        assert!(value.get("private").is_none());
        let engine=ExactSearchEngine::new();
        let candidates=vec![(folder,summary)];
        for probe in ["privateisbn","privatecontent","历史"] {
            assert_eq!(engine.search(&candidates,probe,ExactSearchField::All,&[],None,None).total_books,0);
        }
        let result=engine.search(&candidates,"Public Source",ExactSearchField::Source,&[],None,None);
        assert_eq!(result.total_books,1);
        let wire=serde_json::to_value(result).unwrap();
        assert_eq!(wire["matched_books"][0]["public_tags"],json!(["Straße","科 学"]));
        assert!(wire["matched_books"][0].get("isbn").is_none());
        assert_eq!(engine.search(&candidates,"legitimate",ExactSearchField::Content,&[],None,None).total_books,1);
        assert_eq!(engine.search(&candidates,"",ExactSearchField::All,&["科 学".into()],None,None).total_books,1);
    }
    #[test]
    fn invalid_site_metadata_rejected_and_offline_projection_matches() {
        let (_root,folder)=fixture();
        let stored=load_site_book_stored(&folder).unwrap();
        let meta=site_meta_from_stored(&folder,&stored);
        let manifest=build_offline_manifest(&folder,&meta,&ImageRegistry::default()).unwrap();
        assert_eq!(manifest.book["public_source"],"Public Source");
        assert_eq!(manifest.files["/api/book/public"].sha256,hex::encode(Sha256::digest(serde_json::to_vec(&public_meta_value(&meta)).unwrap())));
        let mut stored=stored;
        stored.edition="../secret".into();
        atomic_write_json(&folder.join("book.json"),&stored).unwrap();
        assert_eq!(load_site_book_stored(&folder).unwrap_err().status,StatusCode::NOT_FOUND);
    }
    #[test]
    fn exact_search_sees_middle_chapter_edits_without_warm_cache() {
        let (_root,folder)=fixture();
        let mut stored=load_site_book_stored(&folder).unwrap();
        stored.toc.clear();
        for n in 0..42 {
            let cid=format!("C{:03}",n);
            atomic_write_json(&folder.join("数据/原文").join(format!("{cid}.json")),
                &json!([{"id":"p","kind":"paragraph","text":"before"}])).unwrap();
            stored.toc.push(TocItem{id:cid,title:"Chapter".into(),order:Some(n)});
        }
        stored.count=42;
        atomic_write_json(&folder.join("book.json"),&stored).unwrap();
        let summary=site_summary_from_stored(&folder,&stored);
        let candidates=vec![(folder.clone(),summary)];
        let engine=ExactSearchEngine::new();
        assert_eq!(engine.search(&candidates,"after-edit",ExactSearchField::Content,&[],None,None).total_books,0);
        atomic_write_json(&folder.join("数据/原文/C020.json"), &json!([{"id":"p","kind":"paragraph","text":"after-edit"}])).unwrap();
        assert_eq!(engine.search(&candidates,"after-edit",ExactSearchField::Content,&[],None,None).hits[0].chapter_id,"C020");
    }
    #[test]
    fn refuses_malformed_translation_instead_of_overwriting_it() {
        let (_root,folder)=fixture();
        let meta=site_meta_from_stored(&folder,&load_site_book_stored(&folder).unwrap());
        fs::write(folder.join("数据/译文/zh/V1/C001.json"),"malformed").unwrap();
        let result=load_chapter_blocks(&folder,&meta,"C001",false,&ImageRegistry::default());
        assert_eq!(result.unwrap_err().status,StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(fs::read_to_string(folder.join("数据/译文/zh/V1/C001.json")).unwrap(),"malformed");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_resource_ancestor() {
        use std::os::unix::fs::symlink;
        let (root,folder)=fixture();
        let secret=root.path().join("secret");
        fs::create_dir_all(&secret).unwrap();
        fs::write(secret.join("封面.svg"),"<svg/>").unwrap();
        symlink(&secret,folder.join("数据/资源")).unwrap();
        assert!(cover_file(&folder).is_none());
    }
}
