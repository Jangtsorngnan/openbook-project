use crate::catalog::{extract_epub_isbn, normalize_tags, validate_and_clean_isbn, validate_and_normalize_tags};
use crate::chapter::{BlockRow, blocks_of, validate_chapter};
use crate::store::{
    ApiError, PICTURE_EXTS, RESERVED_DATA_DIRS, atomic_write_bytes, atomic_write_json,
    chapter_title, direct_id, is_symlink, load_json_typed, strip_bom,
};
use chrono::Utc;
use encoding_rs::GB18030;
use quick_xml::Reader;
use quick_xml::events::Event;
use rand::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::ZipArchive;

pub const DEFAULT_UPSTREAM_REPO: &str = "Jangtsorngnan/openbook-library";
pub const MAX_UPLOAD_BYTES: usize = 30 * 1024 * 1024;
pub const MAX_ZIP_FILES: usize = 5000;
pub const MAX_SINGLE_EXTRACTED_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TOTAL_EXTRACTED_BYTES: u64 = 120 * 1024 * 1024;
pub const STAGE_TTL_SECS: u64 = 30 * 60;

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub success: bool,
    pub status_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Abstraction over external `gh` and `git` CLI invocations so tests can mock the PR workflow cleanly.
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str], cwd: Option<&Path>) -> Result<CmdOutput, String>;
}

pub struct RealCommandRunner;

impl CommandRunner for RealCommandRunner {
    fn run(&self, program: &str, args: &[&str], cwd: Option<&Path>) -> Result<CmdOutput, String> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let output = cmd
            .output()
            .map_err(|e| format!("无法执行命令 {}：{}", program, e))?;
        Ok(CmdOutput {
            success: output.status.success(),
            status_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GhStatus {
    pub installed: bool,
    pub authenticated: bool,
    pub username: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadStatusResponse {
    pub enabled: bool,
    pub workspace_ready: bool,
    pub workspace_dir: Option<String>,
    pub upstream_repo: String,
    pub gh: GhStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewBlock {
    pub id: String,
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translated: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterPreview {
    pub chapter_id: String,
    pub chapter_title: String,
    pub blocks: Vec<PreviewBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedMeta {
    pub stage_id: String,
    pub created_at: u64,
    pub format: String,
    pub filename: String,
    pub title: String,
    pub author: String,
    #[serde(default)]
    pub isbn: String,
    pub edition: String,
    pub start: String,
    pub tags: Vec<String>,
    pub chapter_count: usize,
    pub block_count: usize,
    pub has_cover: bool,
    pub has_translation: bool,
    pub warnings: Vec<String>,
    pub preview: ChapterPreview,
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadPreviewResponse {
    pub stage_id: String,
    pub format: String,
    pub filename: String,
    pub title: String,
    pub author: String,
    pub isbn: String,
    pub edition: String,
    pub start: String,
    pub tags: Vec<String>,
    pub chapter_count: usize,
    pub block_count: usize,
    pub has_cover: bool,
    pub has_translation: bool,
    pub conflict: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_reason: Option<String>,
    pub warnings: Vec<String>,
    pub preview: ChapterPreview,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UploadSubmitRequest {
    pub stage_id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub isbn: String,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub rights_confirmed: bool,
    #[serde(default = "default_true")]
    pub submit_pr: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadSubmitResponse {
    pub ok: bool,
    pub book_id: String,
    pub folder: String,
    pub title: String,
    pub author: String,
    pub isbn: String,
    pub edition: String,
    pub tags: Vec<String>,
    pub saved_locally: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fork_repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn check_gh_status(runner: &dyn CommandRunner) -> GhStatus {
    let out = match runner.run("gh", &["auth", "status"], None) {
        Ok(o) => o,
        Err(_) => {
            return GhStatus {
                installed: false,
                authenticated: false,
                username: None,
                message: "未检测到 GitHub CLI（gh），仅可保存到本机书库".to_string(),
            };
        }
    };
    let combined = format!("{}\n{}", out.stdout, out.stderr);
    if !out.success {
        return GhStatus {
            installed: true,
            authenticated: false,
            username: None,
            message: "GitHub CLI 尚未登录，请先执行 gh auth login，或选择仅保存到本机书库"
                .to_string(),
        };
    }

    static RE_USER: OnceLock<Regex> = OnceLock::new();
    let re = RE_USER.get_or_init(|| Regex::new(r"account\s+([A-Za-z0-9-]+)").unwrap());
    let mut username = re.captures(&combined).map(|c| c[1].to_string());
    if username.is_none() {
        if let Ok(api_out) = runner.run("gh", &["api", "user", "--jq", ".login"], None) {
            let trimmed = api_out.stdout.trim();
            if api_out.success && !trimmed.is_empty() && !trimmed.contains(char::is_whitespace) {
                username = Some(trimmed.to_string());
            }
        }
    }

    let message = match &username {
        Some(u) => format!("已登录 GitHub 账号 {}，可直接提 PR", u),
        None => "已登录 GitHub CLI，可直接提 PR".to_string(),
    };
    GhStatus {
        installed: true,
        authenticated: true,
        username,
        message,
    }
}

pub fn sanitize_book_folder_name(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("书名不能为空"));
    }
    if trimmed.chars().count() > 100 {
        return Err(ApiError::bad_request("书名过长（最多 100 个字符）"));
    }
    if trimmed == "." || trimmed == ".." || trimmed.starts_with('.') || trimmed.starts_with('_') {
        return Err(ApiError::bad_request("书名不能以点号或下划线开头"));
    }
    if trimmed.ends_with('.') || trimmed.ends_with(' ') {
        return Err(ApiError::bad_request("书名结尾不能包含点号"));
    }
    let forbidden = ['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'];
    if trimmed.chars().any(|c| forbidden.contains(&c) || c.is_control()) {
        return Err(ApiError::bad_request(
            "书名包含不允许的目录字符（/ \\ : * ? \" < > |）",
        ));
    }
    let upper = trimmed.to_ascii_uppercase();
    let base = upper.split('.').next().unwrap_or("");
    const WIN_RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if WIN_RESERVED.contains(&base) {
        return Err(ApiError::bad_request("书名与系统保留名称冲突，请修改书名"));
    }
    Ok(trimmed.to_string())
}

fn validate_raster_magic(ext: &str, bytes: &[u8]) -> bool {
    match ext {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}

/// Strictly validates a static SVG file, rejecting scripts, event handlers, external references, and XXE.
pub fn validate_static_svg(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "SVG 必须是 UTF-8 文本".to_string())?;
    let lower = text.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err("SVG 禁止包含 DOCTYPE 或 ENTITY 声明".to_string());
    }
    let bad_tokens = [
        "javascript:",
        "vbscript:",
        "data:text/html",
        "data:image/svg",
        "@import",
        "expression(",
    ];
    for tok in bad_tokens {
        if lower.contains(tok) {
            return Err(format!("SVG 包含不安全内容：{}", tok));
        }
    }

    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut saw_svg_root = false;
    let mut in_style = false;
    let forbidden_tags = [
        "script",
        "foreignobject",
        "iframe",
        "object",
        "embed",
        "applet",
        "audio",
        "video",
        "animate",
        "animatetransform",
        "animatemotion",
        "set",
        "handler",
    ];

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let raw_name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if !saw_svg_root {
                    if raw_name != "svg" {
                        return Err("SVG 根节点必须是 <svg>".to_string());
                    }
                    saw_svg_root = true;
                }
                if forbidden_tags.contains(&raw_name.as_str()) {
                    return Err(format!("SVG 禁止包含 <{}> 元素", raw_name));
                }
                if raw_name == "style" {
                    in_style = true;
                }
                for attr in e.attributes() {
                    let attr = attr.map_err(|_| "SVG 属性格式无效".to_string())?;
                    let key = String::from_utf8_lossy(attr.key.local_name().as_ref())
                        .to_ascii_lowercase();
                    if key.starts_with("on") {
                        return Err(format!("SVG 禁止事件属性 {}", key));
                    }
                    let val = attr
                        .unescape_value()
                        .map_err(|_| "SVG 属性转义无效".to_string())?
                        .to_ascii_lowercase();
                    if (key == "href" || key == "src" || key == "action")
                        && (val.starts_with("http://")
                            || val.starts_with("https://")
                            || val.starts_with("//")
                            || val.starts_with("javascript:")
                            || val.starts_with("data:"))
                    {
                        return Err(format!("SVG 禁止外部或动态链接属性 {}", key));
                    }
                    if val.contains("url(http://")
                        || val.contains("url(https://")
                        || val.contains("url(//")
                        || val.contains("javascript:")
                    {
                        return Err("SVG 属性禁止引用外部资源或脚本".to_string());
                    }
                }
            }
            Ok(Event::End(e)) => {
                let raw_name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if raw_name == "style" {
                    in_style = false;
                }
            }
            Ok(Event::Text(t)) if in_style => {
                let s = String::from_utf8_lossy(t.as_ref()).to_ascii_lowercase();
                if s.contains("http://")
                    || s.contains("https://")
                    || s.contains("@import")
                    || s.contains("javascript:")
                {
                    return Err("SVG 样式表禁止引用外部资源".to_string());
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err("SVG XML 解析失败".to_string()),
            _ => {}
        }
    }
    if !saw_svg_root {
        return Err("不是有效的 SVG 文件".to_string());
    }
    Ok(())
}

fn validate_safe_zip_path(name: &str) -> Result<Vec<String>, ApiError> {
    if name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\0')
        || name.contains('\\')
        || name.contains(':')
    {
        return Err(ApiError::bad_request(format!(
            "压缩包内存在不安全路径：{}",
            name
        )));
    }
    let mut parts = Vec::new();
    for comp in Path::new(name).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    ApiError::bad_request("压缩包内存在非 UTF-8 文件名")
                })?;
                parts.push(s.to_string());
            }
            Component::CurDir => {}
            _ => {
                return Err(ApiError::bad_request(format!(
                    "压缩包内存在路径穿越项：{}",
                    name
                )));
            }
        }
    }
    Ok(parts)
}

fn is_ignored_zip_entry(parts: &[String]) -> bool {
    if parts.is_empty() {
        return true;
    }
    if parts[0] == "__MACOSX" {
        return true;
    }
    let last = parts.last().map(|s| s.as_str()).unwrap_or("");
    last == ".DS_Store" || last == "Thumbs.db" || last.starts_with("._")
}

/// Safely reads all non-ignored file entries from a ZIP archive with strict zip-slip and zip-bomb checks.
fn safe_read_zip_entries(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, ApiError> {
    let cursor = Cursor::new(bytes);
    let mut archive =
        ZipArchive::new(cursor).map_err(|_| ApiError::bad_request("无法解析压缩包（ZIP 格式无效）"))?;
    if archive.len() > MAX_ZIP_FILES {
        return Err(ApiError::too_large(format!(
            "压缩包内文件过多（最多 {} 个）",
            MAX_ZIP_FILES
        )));
    }

    let mut entries = BTreeMap::new();
    let mut total_bytes: u64 = 0;

    for i in 0..archive.len() {
        let file = archive
            .by_index(i)
            .map_err(|_| ApiError::bad_request("读取压缩包条目失败"))?;
        let raw_name = file.name().to_string();
        if let Some(mode) = file.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(ApiError::bad_request(format!(
                    "压缩包不允许包含符号链接：{}",
                    raw_name
                )));
            }
        }
        let parts = validate_safe_zip_path(&raw_name)?;
        if file.is_dir() || is_ignored_zip_entry(&parts) {
            continue;
        }
        let clean_path = parts.join("/");
        let mut buf = Vec::new();
        let mut limited = file.take(MAX_SINGLE_EXTRACTED_BYTES + 1);
        limited
            .read_to_end(&mut buf)
            .map_err(|_| ApiError::bad_request(format!("解压文件失败：{}", clean_path)))?;
        if (buf.len() as u64) > MAX_SINGLE_EXTRACTED_BYTES {
            return Err(ApiError::too_large(format!(
                "单文件解压体积超过限制（16 MiB）：{}",
                clean_path
            )));
        }
        total_bytes += buf.len() as u64;
        if total_bytes > MAX_TOTAL_EXTRACTED_BYTES {
            return Err(ApiError::too_large("压缩包总解压体积超过 120 MiB 上限"));
        }
        entries.insert(clean_path, buf);
    }

    Ok(entries)
}

fn decode_text_auto(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        if let Ok(s) = std::str::from_utf8(rest) {
            return s.replace("\r\n", "\n").replace('\r', "\n");
        }
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.replace("\r\n", "\n").replace('\r', "\n");
    }
    let (decoded, _, _) = GB18030.decode(bytes);
    decoded.replace("\r\n", "\n").replace('\r', "\n")
}

struct ConvertedBook {
    title: String,
    author: String,
    isbn: String,
    edition: String,
    start: String,
    tags: Vec<String>,
    chapters: Vec<(String, Vec<BlockRow>)>,
    translations: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>, // edition -> chapter -> seg -> text
    assets: BTreeMap<String, Vec<u8>>, // relative to 数据/资源/
    warnings: Vec<String>,
}

fn chapter_code(index: usize, total: usize) -> String {
    if total >= 1000 {
        format!("C{:04}", index + 1)
    } else {
        format!("C{:03}", index + 1)
    }
}

fn make_blocks_for_chapter(
    cid: &str,
    items: Vec<(String, Option<u64>, String)>,
) -> Vec<BlockRow> {
    items
        .into_iter()
        .enumerate()
        .map(|(idx, (kind, level, text))| BlockRow {
            id: format!("{}-B{:04}", cid, idx + 1),
            kind,
            text: Some(text),
            level: level.map(|n| Value::Number(n.into())),
            image: None,
        })
        .collect()
}

fn parse_openbook_zip(bytes: &[u8], stem: &str) -> Result<ConvertedBook, ApiError> {
    let entries = safe_read_zip_entries(bytes)?;
    if entries.is_empty() {
        return Err(ApiError::bad_request("压缩包为空"));
    }

    // Detect either `数据/原文/...` at root OR `<single-root>/数据/原文/...`
    let has_root_data = entries.keys().any(|k| k.starts_with("数据/原文/"));
    let prefix = if has_root_data {
        String::new()
    } else {
        let top_dirs: HashSet<&str> = entries
            .keys()
            .filter_map(|k| k.split('/').next())
            .collect();
        if top_dirs.len() == 1 {
            let root = *top_dirs.iter().next().unwrap();
            let candidate = format!("{}/", root);
            if entries
                .keys()
                .any(|k| k.starts_with(&format!("{}数据/原文/", candidate)))
            {
                candidate
            } else {
                return Err(ApiError::bad_request(
                    "标准 OpenBook ZIP 必须包含 数据/原文/*.json",
                ));
            }
        } else {
            return Err(ApiError::bad_request(
                "标准 OpenBook ZIP 必须包含 数据/原文/*.json（可置于单个顶层目录内）",
            ));
        }
    };

    let default_title = if !prefix.is_empty() {
        prefix.trim_end_matches('/').to_string()
    } else {
        stem.to_string()
    };

    let mut stripped: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (k, v) in entries {
        if let Some(rel) = k.strip_prefix(&prefix) {
            if !rel.is_empty() {
                stripped.insert(rel.to_string(), v);
            }
        }
    }

    // Optional 数据/项目.json
    let mut info = Map::new();
    if let Some(raw_info) = stripped.get("数据/项目.json") {
        let txt = std::str::from_utf8(raw_info)
            .map_err(|_| ApiError::bad_request("数据/项目.json 不是有效的 UTF-8"))?;
        if let Value::Object(map) = serde_json::from_str::<Value>(strip_bom(txt))
            .map_err(|_| ApiError::bad_request("数据/项目.json JSON 格式无效"))?
        {
            info = map;
        }
    }

    let title = info
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .unwrap_or(default_title);
    let author = info
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let isbn = info
        .get("isbn")
        .and_then(|v| v.as_str())
        .and_then(|s| validate_and_clean_isbn(s).ok())
        .unwrap_or_default();
    let tags: Vec<String> = info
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

    // Collect original chapters
    let mut orig_files: Vec<(String, &Vec<u8>)> = Vec::new();
    for (path, data) in &stripped {
        if let Some(rest) = path.strip_prefix("数据/原文/") {
            if !rest.contains('/') && rest.ends_with(".json") {
                let cid = rest.trim_end_matches(".json");
                if !crate::store::re_chapter_id().is_match(cid) {
                    return Err(ApiError::bad_request(format!("无效章节名：{}", rest)));
                }
                orig_files.push((cid.to_string(), data));
            }
        }
    }
    orig_files.sort_by(|a, b| a.0.cmp(&b.0));
    if orig_files.is_empty() {
        return Err(ApiError::bad_request("ZIP 中没有找到任何 数据/原文/*.json 章节"));
    }
    let orig_set: HashSet<String> = orig_files.iter().map(|(c, _)| c.clone()).collect();

    // Collect translations
    let mut translations: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> =
        BTreeMap::new();
    for (path, data) in &stripped {
        if let Some(rest) = path.strip_prefix("数据/") {
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() == 2 && parts[1].ends_with(".json") {
                let ed = parts[0];
                if RESERVED_DATA_DIRS.contains(&ed) || ed.starts_with('.') || ed.starts_with('_') {
                    continue;
                }
                let cid = parts[1].trim_end_matches(".json");
                if !orig_set.contains(cid) {
                    return Err(ApiError::bad_request(format!(
                        "译本 {}/{} 缺少对应原文章节",
                        ed, parts[1]
                    )));
                }
                let txt = std::str::from_utf8(data).map_err(|_| {
                    ApiError::bad_request(format!("{}/{} 不是有效的 UTF-8", ed, parts[1]))
                })?;
                let map: BTreeMap<String, String> = serde_json::from_str(strip_bom(txt))
                    .map_err(|_| {
                        ApiError::bad_request(format!(
                            "{}/{} 必须是段号到字符串的 JSON 映射",
                            ed, parts[1]
                        ))
                    })?;
                translations
                    .entry(ed.to_string())
                    .or_default()
                    .insert(cid.to_string(), map);
            }
        }
    }

    // Validate assets under 数据/资源/
    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut warnings = Vec::new();
    for (path, data) in &stripped {
        if let Some(rel) = path.strip_prefix("数据/资源/") {
            if rel.is_empty() {
                continue;
            }
            let ext = Path::new(rel)
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "svg" {
                validate_static_svg(data).map_err(|e| {
                    ApiError::bad_request(format!("资源文件 {} 校验未通过：{}", rel, e))
                })?;
                assets.insert(rel.to_string(), data.clone());
            } else if PICTURE_EXTS.contains(&ext.as_str()) {
                if !validate_raster_magic(&ext, data) {
                    return Err(ApiError::bad_request(format!(
                        "图片文件 {} 的内容与扩展名不符（魔数校验失败）",
                        rel
                    )));
                }
                assets.insert(rel.to_string(), data.clone());
            } else {
                return Err(ApiError::bad_request(format!(
                    "数据/资源/ 包含不支持的文件类型：{}",
                    rel
                )));
            }
        }
    }

    // Validate chapters and ensure globally unique block IDs
    let mut seen_ids = HashSet::new();
    let mut chapters = Vec::with_capacity(orig_files.len());
    let chosen_edition = info
        .get("edition")
        .and_then(|v| v.as_str())
        .filter(|e| translations.contains_key(*e))
        .map(String::from)
        .or_else(|| translations.keys().next_back().cloned())
        .unwrap_or_else(|| "V1".to_string());

    for (cid, raw_bytes) in orig_files {
        let txt = std::str::from_utf8(raw_bytes)
            .map_err(|_| ApiError::bad_request(format!("原文/{}.json 不是有效的 UTF-8", cid)))?;
        let val: Value = serde_json::from_str(strip_bom(txt))
            .map_err(|_| ApiError::bad_request(format!("原文/{}.json JSON 格式无效", cid)))?;

        // Validate against every translation edition present
        if translations.is_empty() {
            let (errs, _) = validate_chapter(&val, &Value::Object(Map::new()), true);
            if let Some(first) = errs.into_iter().next() {
                return Err(ApiError::bad_request(format!("{}：{}", cid, first)));
            }
        } else {
            for (ed, ch_map) in &translations {
                let empty = BTreeMap::new();
                let tr_map = ch_map.get(&cid).unwrap_or(&empty);
                let tr_val = Value::Object(
                    tr_map
                        .iter()
                        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                        .collect(),
                );
                let (errs, fwarns) = validate_chapter(&val, &tr_val, true);
                if let Some(first) = errs.into_iter().next() {
                    return Err(ApiError::bad_request(format!("{}({})：{}", cid, ed, first)));
                }
                for w in fwarns {
                    warnings.push(format!("{}({})：{}", cid, ed, w));
                }
            }
        }

        let mut dummy = Vec::new();
        let blocks = blocks_of(&val, &mut dummy).unwrap();
        if blocks.is_empty() {
            return Err(ApiError::bad_request(format!("{}：没有原文段落", cid)));
        }
        let mut rows = Vec::with_capacity(blocks.len());
        for b in blocks {
            let obj = b.as_object().unwrap();
            let bid = obj["id"].as_str().unwrap().to_string();
            if !seen_ids.insert(bid.clone()) {
                return Err(ApiError::bad_request(format!(
                    "{}：书内段号 {} 重复",
                    cid, bid
                )));
            }
            let kind = obj["kind"].as_str().unwrap().to_string();
            let text = obj.get("text").and_then(|v| v.as_str()).map(String::from);
            let level = obj.get("level").cloned();
            let image = obj
                .get("asset")
                .or_else(|| obj.get("file"))
                .and_then(|v| v.as_str())
                .map(String::from);
            rows.push(BlockRow {
                id: bid,
                kind,
                text,
                level,
                image,
            });
        }
        chapters.push((cid, rows));
    }

    let start = info
        .get("start")
        .and_then(|v| v.as_str())
        .filter(|s| orig_set.contains(*s))
        .map(String::from)
        .unwrap_or_else(|| chapters[0].0.clone());

    Ok(ConvertedBook {
        title,
        author,
        isbn,
        edition: chosen_edition,
        start,
        tags,
        chapters,
        translations,
        assets,
        warnings,
    })
}

fn is_txt_chapter_heading(line: &str) -> bool {
    static RE_ZH: OnceLock<Regex> = OnceLock::new();
    static RE_EN: OnceLock<Regex> = OnceLock::new();
    static RE_SPECIAL: OnceLock<Regex> = OnceLock::new();

    let zh = RE_ZH.get_or_init(|| {
        Regex::new(r"^第[零一二三四五六七八九十百千万〇两0-9]+[章节回卷部篇](?:[\s　：:、.．·\-–—].*)?$")
            .unwrap()
    });
    let en = RE_EN.get_or_init(|| {
        Regex::new(r"^(?:Chapter|CHAPTER|Part|PART|Book|BOOK)\s+(?:[0-9]+|[IVXLCDM]+)(?:[\s:.\-–—].*)?$")
            .unwrap()
    });
    let special = RE_SPECIAL.get_or_init(|| {
        Regex::new(r"^(?:序言|前言|引言|导言|楔子|后记|尾声|附录(?:[\s　：:].*)?)$").unwrap()
    });

    let t = line.trim();
    if t.is_empty() || t.chars().count() > 80 {
        return false;
    }
    zh.is_match(t) || en.is_match(t) || special.is_match(t)
}

fn parse_txt(bytes: &[u8], stem: &str) -> Result<ConvertedBook, ApiError> {
    let text = decode_text_auto(bytes);
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("TXT 文件内容为空"));
    }

    let lines: Vec<&str> = text.lines().collect();
    let has_blank_lines = lines.iter().any(|l| l.trim().is_empty());

    let mut raw_chapters: Vec<Vec<(String, Option<u64>, String)>> = Vec::new();
    let mut current: Vec<(String, Option<u64>, String)> = Vec::new();
    let mut para_buf: Vec<String> = Vec::new();

    let flush_para = |buf: &mut Vec<String>, target: &mut Vec<(String, Option<u64>, String)>| {
        if !buf.is_empty() {
            let joined = buf.join("\n").trim().to_string();
            if !joined.is_empty() {
                target.push(("paragraph".to_string(), None, joined));
            }
            buf.clear();
        }
    };

    for line in &lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut current);
            continue;
        }
        if is_txt_chapter_heading(trimmed) {
            flush_para(&mut para_buf, &mut current);
            if !current.is_empty() {
                raw_chapters.push(std::mem::take(&mut current));
            }
            current.push(("heading".to_string(), Some(1), trimmed.to_string()));
        } else if !has_blank_lines {
            current.push(("paragraph".to_string(), None, trimmed.to_string()));
        } else {
            para_buf.push(trimmed.to_string());
        }
    }
    flush_para(&mut para_buf, &mut current);
    if !current.is_empty() {
        raw_chapters.push(current);
    }

    if raw_chapters.is_empty() {
        return Err(ApiError::bad_request("TXT 中未识别到有效段落"));
    }

    // Ensure first chapter has a heading if single chapter without heading
    if raw_chapters.len() == 1 && raw_chapters[0][0].0 != "heading" {
        raw_chapters[0].insert(0, ("heading".to_string(), Some(1), stem.to_string()));
    }

    let total = raw_chapters.len();
    let chapters: Vec<(String, Vec<BlockRow>)> = raw_chapters
        .into_iter()
        .enumerate()
        .map(|(i, items)| {
            let cid = chapter_code(i, total);
            let rows = make_blocks_for_chapter(&cid, items);
            (cid, rows)
        })
        .collect();

    Ok(ConvertedBook {
        title: stem.to_string(),
        author: String::new(),
        isbn: String::new(),
        edition: "V1".to_string(),
        start: chapters[0].0.clone(),
        tags: Vec::new(),
        chapters,
        translations: BTreeMap::new(),
        assets: BTreeMap::new(),
        warnings: Vec::new(),
    })
}

fn parse_md(bytes: &[u8], stem: &str) -> Result<ConvertedBook, ApiError> {
    let text = decode_text_auto(bytes);
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("Markdown 文件内容为空"));
    }

    let mut title = stem.to_string();
    let mut author = String::new();
    let mut lines: Vec<&str> = text.lines().collect();

    // Parse optional YAML frontmatter
    if lines.first().map(|l| l.trim()) == Some("---") {
        if let Some(end_idx) = lines.iter().skip(1).position(|l| l.trim() == "---") {
            for fm_line in &lines[1..=end_idx] {
                if let Some((k, v)) = fm_line.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                    if key == "title" && !val.is_empty() {
                        title = val;
                    } else if key == "author" && !val.is_empty() {
                        author = val;
                    }
                }
            }
            lines = lines[end_idx + 2..].to_vec();
        }
    }

    static RE_HEADING: OnceLock<Regex> = OnceLock::new();
    static RE_LIST: OnceLock<Regex> = OnceLock::new();
    let re_h = RE_HEADING.get_or_init(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*#*$").unwrap());
    let re_list = RE_LIST.get_or_init(|| Regex::new(r"^(?:[-*+]|\d+[.)])\s+(.+)$").unwrap());

    // First pass: parse flat list of typed blocks (respecting fenced code blocks)
    let mut flat: Vec<(String, Option<u64>, String)> = Vec::new();
    let mut in_fence = false;
    let mut fence_buf: Vec<String> = Vec::new();
    let mut para_buf: Vec<String> = Vec::new();
    let mut quote_buf: Vec<String> = Vec::new();
    let mut list_buf: Vec<String> = Vec::new();

    let flush_all = |para: &mut Vec<String>,
                     quote: &mut Vec<String>,
                     list: &mut Vec<String>,
                     out: &mut Vec<(String, Option<u64>, String)>| {
        if !para.is_empty() {
            let s = para.join("\n").trim().to_string();
            if !s.is_empty() {
                out.push(("paragraph".to_string(), None, s));
            }
            para.clear();
        }
        if !quote.is_empty() {
            let s = quote.join("\n").trim().to_string();
            if !s.is_empty() {
                out.push(("quote".to_string(), None, s));
            }
            quote.clear();
        }
        if !list.is_empty() {
            let s = list.join("\n").trim().to_string();
            if !s.is_empty() {
                out.push(("list".to_string(), None, s));
            }
            list.clear();
        }
    };

    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);
            if in_fence {
                if !fence_buf.is_empty() {
                    flat.push(("paragraph".to_string(), None, fence_buf.join("\n")));
                    fence_buf.clear();
                }
                in_fence = false;
            } else {
                in_fence = true;
            }
            continue;
        }
        if in_fence {
            fence_buf.push(line.to_string());
            continue;
        }
        if trimmed.is_empty() {
            flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);
            continue;
        }
        if let Some(caps) = re_h.captures(trimmed) {
            flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);
            let lvl = caps[1].len() as u64;
            let txt = caps[2].trim().to_string();
            if !txt.is_empty() {
                flat.push(("heading".to_string(), Some(lvl), txt));
            }
            continue;
        }
        if let Some(q) = trimmed.strip_prefix('>') {
            if !para_buf.is_empty() || !list_buf.is_empty() {
                flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);
            }
            let qtxt = q.trim();
            if !qtxt.is_empty() {
                quote_buf.push(qtxt.to_string());
            }
            continue;
        }
        if re_list.is_match(trimmed) {
            if !para_buf.is_empty() || !quote_buf.is_empty() {
                flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);
            }
            list_buf.push(trimmed.to_string());
            continue;
        }
        if !quote_buf.is_empty() || !list_buf.is_empty() {
            flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);
        }
        para_buf.push(trimmed.to_string());
    }
    if in_fence && !fence_buf.is_empty() {
        flat.push(("paragraph".to_string(), None, fence_buf.join("\n")));
    }
    flush_all(&mut para_buf, &mut quote_buf, &mut list_buf, &mut flat);

    if flat.is_empty() {
        return Err(ApiError::bad_request("Markdown 中未识别到有效内容"));
    }

    let h1_count = flat
        .iter()
        .filter(|(k, l, _)| k == "heading" && *l == Some(1))
        .count();
    let h2_count = flat
        .iter()
        .filter(|(k, l, _)| k == "heading" && *l == Some(2))
        .count();

    // If there is a single document-title H1 followed by multiple H2 sections, use H1 as title and split on H2.
    let split_level: Option<u64> = if h1_count >= 2 {
        Some(1)
    } else if h1_count == 1 && h2_count >= 2 {
        if let Some((_, _, h1_txt)) = flat.iter().find(|(k, l, _)| k == "heading" && *l == Some(1)) {
            if title == stem {
                title = h1_txt.clone();
            }
        }
        Some(2)
    } else if h1_count == 0 && h2_count >= 2 {
        Some(2)
    } else {
        if h1_count == 1 && title == stem {
            if let Some((_, _, h1_txt)) =
                flat.iter().find(|(k, l, _)| k == "heading" && *l == Some(1))
            {
                title = h1_txt.clone();
            }
        }
        None
    };

    let mut raw_chapters: Vec<Vec<(String, Option<u64>, String)>> = Vec::new();
    if let Some(sl) = split_level {
        let mut cur: Vec<(String, Option<u64>, String)> = Vec::new();
        for item in flat {
            if item.0 == "heading" && item.1 == Some(sl) && !cur.is_empty() {
                // Skip keeping a lonely single document-title H1 as an empty chapter
                let only_doc_title =
                    cur.len() == 1 && cur[0].0 == "heading" && cur[0].1 == Some(1) && sl == 2;
                if only_doc_title {
                    cur.clear();
                } else {
                    raw_chapters.push(std::mem::take(&mut cur));
                }
            }
            cur.push(item);
        }
        if !cur.is_empty() {
            raw_chapters.push(cur);
        }
    } else {
        raw_chapters.push(flat);
    }

    if raw_chapters.len() == 1 && raw_chapters[0][0].0 != "heading" {
        raw_chapters[0].insert(0, ("heading".to_string(), Some(1), title.clone()));
    }

    let total = raw_chapters.len();
    let chapters: Vec<(String, Vec<BlockRow>)> = raw_chapters
        .into_iter()
        .enumerate()
        .map(|(i, items)| {
            let cid = chapter_code(i, total);
            let rows = make_blocks_for_chapter(&cid, items);
            (cid, rows)
        })
        .collect();

    Ok(ConvertedBook {
        title,
        author,
        isbn: String::new(),
        edition: "V1".to_string(),
        start: chapters[0].0.clone(),
        tags: Vec::new(),
        chapters,
        translations: BTreeMap::new(),
        assets: BTreeMap::new(),
        warnings: Vec::new(),
    })
}

fn unescape_html_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            let mut entity = String::new();
            let mut closed = false;
            while let Some(&nc) = chars.peek() {
                if nc == ';' {
                    chars.next();
                    closed = true;
                    break;
                }
                if entity.len() > 12 || nc.is_whitespace() || nc == '&' {
                    break;
                }
                entity.push(nc);
                chars.next();
            }
            if closed {
                let decoded = match entity.as_str() {
                    "amp" => Some("&".to_string()),
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" => Some("'".to_string()),
                    "nbsp" => Some(" ".to_string()),
                    "mdash" => Some("—".to_string()),
                    "ndash" => Some("–".to_string()),
                    "ldquo" => Some("“".to_string()),
                    "rdquo" => Some("”".to_string()),
                    "lsquo" => Some("‘".to_string()),
                    "rsquo" => Some("’".to_string()),
                    "hellip" => Some("…".to_string()),
                    e if e.starts_with("#x") || e.starts_with("#X") => {
                        u32::from_str_radix(&e[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|ch| ch.to_string())
                    }
                    e if e.starts_with('#') => e[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(|ch| ch.to_string()),
                    _ => None,
                };
                if let Some(d) = decoded {
                    out.push_str(&d);
                    continue;
                }
            }
            out.push('&');
            out.push_str(&entity);
            if closed {
                out.push(';');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn resolve_relative_zip_path(base_dir: &str, href: &str) -> String {
    let clean_href = href.split('#').next().unwrap_or(href);
    let decoded = percent_encoding::percent_decode_str(clean_href)
        .decode_utf8_lossy()
        .to_string();
    let combined = if base_dir.is_empty() {
        decoded
    } else {
        format!("{}/{}", base_dir, decoded)
    };
    let mut stack: Vec<&str> = Vec::new();
    for part in combined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            seg => stack.push(seg),
        }
    }
    stack.join("/")
}

fn parse_xhtml_blocks(xhtml: &str) -> Vec<(String, Option<u64>, String)> {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(false);
    let mut in_body = false;
    let mut skip_depth = 0usize;
    let mut blocks: Vec<(String, Option<u64>, String)> = Vec::new();
    let mut cur_kind: Option<(String, Option<u64>)> = None;
    let mut cur_text = String::new();
    let mut block_depth = 0usize;

    let flush = |ck: &mut Option<(String, Option<u64>)>,
                 ct: &mut String,
                 out: &mut Vec<(String, Option<u64>, String)>| {
        if let Some((kind, level)) = ck.take() {
            let cleaned: String = ct.split_whitespace().collect::<Vec<_>>().join(" ");
            if !cleaned.is_empty() {
                out.push((kind, level, cleaned));
            }
            ct.clear();
        }
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if tag == "body" {
                    in_body = true;
                    continue;
                }
                if !in_body {
                    continue;
                }
                if matches!(tag.as_str(), "script" | "style" | "head" | "nav") {
                    skip_depth += 1;
                    continue;
                }
                if skip_depth > 0 {
                    skip_depth += 1;
                    continue;
                }
                let mapped = match tag.as_str() {
                    "h1" => Some(("heading".to_string(), Some(1))),
                    "h2" => Some(("heading".to_string(), Some(2))),
                    "h3" => Some(("heading".to_string(), Some(3))),
                    "h4" => Some(("heading".to_string(), Some(4))),
                    "h5" => Some(("heading".to_string(), Some(5))),
                    "h6" => Some(("heading".to_string(), Some(6))),
                    "blockquote" => Some(("quote".to_string(), None)),
                    "li" => Some(("list".to_string(), None)),
                    "p" | "pre" => Some(("paragraph".to_string(), None)),
                    _ => None,
                };
                if let Some(m) = mapped {
                    if cur_kind.is_none() {
                        cur_kind = Some(m);
                        block_depth = 1;
                    } else {
                        block_depth += 1;
                    }
                } else if cur_kind.is_some() {
                    block_depth += 1;
                }
            }
            Ok(Event::Empty(e)) => {
                if !in_body || skip_depth > 0 {
                    continue;
                }
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if tag == "br" && cur_kind.is_some() {
                    cur_text.push(' ');
                }
            }
            Ok(Event::Text(t)) => {
                if !in_body || skip_depth > 0 {
                    continue;
                }
                let raw = String::from_utf8_lossy(t.as_ref());
                let decoded = unescape_html_entities(&raw);
                if cur_kind.is_some() {
                    cur_text.push_str(&decoded);
                } else {
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        blocks.push(("paragraph".to_string(), None, trimmed.to_string()));
                    }
                }
            }
            Ok(Event::CData(c)) => {
                if in_body && skip_depth == 0 {
                    let raw = String::from_utf8_lossy(c.as_ref());
                    if cur_kind.is_some() {
                        cur_text.push_str(&raw);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if tag == "body" {
                    flush(&mut cur_kind, &mut cur_text, &mut blocks);
                    in_body = false;
                    continue;
                }
                if !in_body {
                    continue;
                }
                if skip_depth > 0 {
                    skip_depth -= 1;
                    continue;
                }
                if cur_kind.is_some() {
                    if block_depth <= 1 {
                        flush(&mut cur_kind, &mut cur_text, &mut blocks);
                        block_depth = 0;
                    } else {
                        block_depth -= 1;
                    }
                }
            }
            Ok(Event::Eof) => {
                flush(&mut cur_kind, &mut cur_text, &mut blocks);
                break;
            }
            Err(_) => {
                flush(&mut cur_kind, &mut cur_text, &mut blocks);
                break;
            }
            _ => {}
        }
    }

    blocks
}

fn parse_epub(bytes: &[u8], stem: &str) -> Result<ConvertedBook, ApiError> {
    let entries = safe_read_zip_entries(bytes)?;
    let container_bytes = entries
        .get("META-INF/container.xml")
        .ok_or_else(|| ApiError::bad_request("EPUB 缺少 META-INF/container.xml"))?;
    let container_xml = decode_text_auto(container_bytes);

    let mut opf_path = None;
    let mut reader = Reader::from_str(&container_xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if e.local_name().as_ref().eq_ignore_ascii_case(b"rootfile") {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref().eq_ignore_ascii_case(b"full-path") {
                            if let Ok(v) = attr.unescape_value() {
                                opf_path = Some(v.to_string());
                                break;
                            }
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    let opf_rel = opf_path.ok_or_else(|| ApiError::bad_request("EPUB 未找到 OPF 路径"))?;
    let opf_clean = resolve_relative_zip_path("", &opf_rel);
    let opf_bytes = entries
        .get(&opf_clean)
        .ok_or_else(|| ApiError::bad_request("EPUB OPF 清单文件缺失"))?;
    let opf_xml = decode_text_auto(opf_bytes);
    let opf_dir = opf_clean
        .rsplit_once('/')
        .map(|(d, _)| d)
        .unwrap_or("");

    let mut title = String::new();
    let mut author = String::new();
    let mut isbn = String::new();
    let mut cur_id_marked_isbn = false;
    let mut cover_id_meta: Option<String> = None;
    let mut cover_href_prop: Option<String> = None;
    let mut manifest: HashMap<String, (String, String)> = HashMap::new(); // id -> (href, media_type)
    let mut spine: Vec<String> = Vec::new();

    let mut opf_reader = Reader::from_str(&opf_xml);
    let mut cur_meta_tag: Option<String> = None;
    loop {
        match opf_reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "title" || name == "creator" {
                    cur_meta_tag = Some(name);
                } else if name == "identifier" {
                    cur_meta_tag = Some(name);
                    cur_id_marked_isbn = false;
                    for attr in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(attr.key.local_name().as_ref())
                            .to_ascii_lowercase();
                        if let Ok(v) = attr.unescape_value() {
                            let vl = v.to_ascii_lowercase();
                            if (k == "scheme" && vl.contains("isbn"))
                                || (k == "id" && vl.contains("isbn"))
                            {
                                cur_id_marked_isbn = true;
                            }
                        }
                    }
                } else if name == "meta" {
                    let mut mname = None;
                    let mut mcontent = None;
                    for attr in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(attr.key.local_name().as_ref())
                            .to_ascii_lowercase();
                        if let Ok(v) = attr.unescape_value() {
                            if k == "name" {
                                mname = Some(v.to_string());
                            } else if k == "content" {
                                mcontent = Some(v.to_string());
                            }
                        }
                    }
                    if mname.as_deref() == Some("cover") {
                        cover_id_meta = mcontent;
                    }
                } else if name == "item" {
                    parse_opf_item(&e, &mut manifest, &mut cover_href_prop);
                } else if name == "itemref" {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref().eq_ignore_ascii_case(b"idref") {
                            if let Ok(v) = attr.unescape_value() {
                                spine.push(v.to_string());
                            }
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                if name == "meta" {
                    let mut mname = None;
                    let mut mcontent = None;
                    for attr in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(attr.key.local_name().as_ref())
                            .to_ascii_lowercase();
                        if let Ok(v) = attr.unescape_value() {
                            if k == "name" {
                                mname = Some(v.to_string());
                            } else if k == "content" {
                                mcontent = Some(v.to_string());
                            }
                        }
                    }
                    if mname.as_deref() == Some("cover") {
                        cover_id_meta = mcontent;
                    }
                } else if name == "item" {
                    parse_opf_item(&e, &mut manifest, &mut cover_href_prop);
                } else if name == "itemref" {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref().eq_ignore_ascii_case(b"idref") {
                            if let Ok(v) = attr.unescape_value() {
                                spine.push(v.to_string());
                            }
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(tag) = &cur_meta_tag {
                    let v = unescape_html_entities(&String::from_utf8_lossy(t.as_ref()))
                        .trim()
                        .to_string();
                    if tag == "title" && title.is_empty() && !v.is_empty() {
                        title = v;
                    } else if tag == "creator" && author.is_empty() && !v.is_empty() {
                        author = v;
                    } else if tag == "identifier" && isbn.is_empty() && !v.is_empty() {
                        if let Some(found) = extract_epub_isbn(&v, cur_id_marked_isbn) {
                            isbn = found;
                        }
                    }
                }
            }
            Ok(Event::End(_)) => {
                cur_meta_tag = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    if title.is_empty() {
        title = stem.to_string();
    }

    let mut assets = BTreeMap::new();
    let mut warnings = Vec::new();
    let cover_href = cover_href_prop.or_else(|| {
        cover_id_meta
            .as_deref()
            .and_then(|id| manifest.get(id))
            .map(|(href, _)| href.clone())
    });
    if let Some(chref) = cover_href {
        let cov_zip_path = resolve_relative_zip_path(opf_dir, &chref);
        if let Some(cov_bytes) = entries.get(&cov_zip_path) {
            let ext = Path::new(&cov_zip_path)
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if PICTURE_EXTS.contains(&ext.as_str()) && validate_raster_magic(&ext, cov_bytes) {
                assets.insert(format!("封面.{}", ext), cov_bytes.clone());
            } else {
                warnings.push("EPUB 封面格式不支持或校验未通过，已跳过封面".to_string());
            }
        }
    }

    let mut raw_chapters: Vec<Vec<(String, Option<u64>, String)>> = Vec::new();
    for idref in &spine {
        let Some((href, media_type)) = manifest.get(idref) else {
            continue;
        };
        if !media_type.contains("html") && !media_type.contains("xml") && !href.ends_with("html") {
            continue;
        }
        let item_path = resolve_relative_zip_path(opf_dir, href);
        let Some(item_bytes) = entries.get(&item_path) else {
            continue;
        };
        let xhtml = decode_text_auto(item_bytes);
        let blks = parse_xhtml_blocks(&xhtml);
        if !blks.is_empty() {
            raw_chapters.push(blks);
        }
    }

    if raw_chapters.is_empty() {
        return Err(ApiError::bad_request("EPUB 中未能提取到任何章节文本"));
    }

    let total = raw_chapters.len();
    let chapters: Vec<(String, Vec<BlockRow>)> = raw_chapters
        .into_iter()
        .enumerate()
        .map(|(i, items)| {
            let cid = chapter_code(i, total);
            let rows = make_blocks_for_chapter(&cid, items);
            (cid, rows)
        })
        .collect();

    Ok(ConvertedBook {
        title,
        author,
        isbn,
        edition: "V1".to_string(),
        start: chapters[0].0.clone(),
        tags: Vec::new(),
        chapters,
        translations: BTreeMap::new(),
        assets,
        warnings,
    })
}

fn parse_opf_item(
    e: &quick_xml::events::BytesStart<'_>,
    manifest: &mut HashMap<String, (String, String)>,
    cover_href_prop: &mut Option<String>,
) {
    let mut id = None;
    let mut href = None;
    let mut media_type = String::new();
    let mut props = String::new();
    for attr in e.attributes().flatten() {
        let k = String::from_utf8_lossy(attr.key.local_name().as_ref()).to_ascii_lowercase();
        if let Ok(v) = attr.unescape_value() {
            match k.as_str() {
                "id" => id = Some(v.to_string()),
                "href" => href = Some(v.to_string()),
                "media-type" => media_type = v.to_ascii_lowercase(),
                "properties" => props = v.to_ascii_lowercase(),
                _ => {}
            }
        }
    }
    if let (Some(i), Some(h)) = (id, href) {
        if props.split_whitespace().any(|p| p == "cover-image") {
            *cover_href_prop = Some(h.clone());
        }
        manifest.insert(i, (h, media_type));
    }
}

fn parse_docx_style_levels(styles_xml: &str) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_str(styles_xml);
    let mut cur_id: Option<String> = None;
    let mut cur_name: Option<String> = None;
    let mut cur_outline: Option<u64> = None;

    let heading_from_str = |s: &str| -> Option<u64> {
        let low = s.trim().to_ascii_lowercase();
        for prefix in ["heading", "标题"] {
            if let Some(rest) = low.strip_prefix(prefix) {
                let num = rest.trim().parse::<u64>().ok()?;
                if (1..=6).contains(&num) {
                    return Some(num);
                }
            }
        }
        None
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "style" {
                    cur_id = None;
                    cur_name = None;
                    cur_outline = None;
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"styleId" {
                            if let Ok(v) = attr.unescape_value() {
                                cur_id = Some(v.to_string());
                            }
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "name" {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"val" {
                            if let Ok(v) = attr.unescape_value() {
                                cur_name = Some(v.to_string());
                            }
                        }
                    }
                } else if tag == "outlineLvl" {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"val" {
                            if let Ok(v) = attr.unescape_value() {
                                if let Ok(lvl) = v.parse::<u64>() {
                                    if lvl < 6 {
                                        cur_outline = Some(lvl + 1);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == b"style" {
                    if let Some(id) = cur_id.take() {
                        let lvl = cur_outline
                            .or_else(|| cur_name.as_deref().and_then(heading_from_str))
                            .or_else(|| heading_from_str(&id));
                        if let Some(l) = lvl {
                            map.insert(id, l);
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn parse_docx(bytes: &[u8], stem: &str) -> Result<ConvertedBook, ApiError> {
    let entries = safe_read_zip_entries(bytes)?;
    let doc_bytes = entries
        .get("word/document.xml")
        .ok_or_else(|| ApiError::bad_request("DOCX 缺少 word/document.xml"))?;
    let doc_xml = decode_text_auto(doc_bytes);

    let mut title = String::new();
    let mut author = String::new();
    if let Some(core_bytes) = entries.get("docProps/core.xml") {
        let core_xml = decode_text_auto(core_bytes);
        let mut r = Reader::from_str(&core_xml);
        let mut tag_now: Option<String> = None;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    let n = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                    if n == "title" || n == "creator" {
                        tag_now = Some(n);
                    }
                }
                Ok(Event::Text(t)) => {
                    if let Some(tn) = &tag_now {
                        let v = unescape_html_entities(&String::from_utf8_lossy(t.as_ref()))
                            .trim()
                            .to_string();
                        if tn == "title" && title.is_empty() && !v.is_empty() {
                            title = v;
                        } else if tn == "creator" && author.is_empty() && !v.is_empty() {
                            author = v;
                        }
                    }
                }
                Ok(Event::End(_)) => tag_now = None,
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    if title.is_empty() {
        title = stem.to_string();
    }

    let style_levels = entries
        .get("word/styles.xml")
        .map(|b| parse_docx_style_levels(&decode_text_auto(b)))
        .unwrap_or_default();

    let heading_from_style = |sid: &str| -> Option<u64> {
        if let Some(&l) = style_levels.get(sid) {
            return Some(l);
        }
        let low = sid.trim().to_ascii_lowercase();
        for prefix in ["heading", "标题"] {
            if let Some(rest) = low.strip_prefix(prefix) {
                if let Ok(n) = rest.trim().parse::<u64>() {
                    if (1..=6).contains(&n) {
                        return Some(n);
                    }
                }
            }
        }
        None
    };

    let mut flat: Vec<(String, Option<u64>, String)> = Vec::new();
    let mut reader = Reader::from_str(&doc_xml);
    reader.config_mut().trim_text(false);
    let mut in_p = false;
    let mut in_t = false;
    let mut p_text = String::new();
    let mut p_heading: Option<u64> = None;
    let mut p_is_list = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                match tag.as_str() {
                    "p" => {
                        in_p = true;
                        p_text.clear();
                        p_heading = None;
                        p_is_list = false;
                    }
                    "t" if in_p => in_t = true,
                    "numPr" if in_p => p_is_list = true,
                    "pStyle" if in_p => {
                        for attr in e.attributes().flatten() {
                            if attr.key.local_name().as_ref() == b"val" {
                                if let Ok(v) = attr.unescape_value() {
                                    if let Some(l) = heading_from_style(&v) {
                                        p_heading = Some(l);
                                    }
                                }
                            }
                        }
                    }
                    "outlineLvl" if in_p => {
                        for attr in e.attributes().flatten() {
                            if attr.key.local_name().as_ref() == b"val" {
                                if let Ok(v) = attr.unescape_value() {
                                    if let Ok(l) = v.parse::<u64>() {
                                        if l < 6 {
                                            p_heading = Some(l + 1);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if in_p => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                match tag.as_str() {
                    "pStyle" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.local_name().as_ref() == b"val" {
                                if let Ok(v) = attr.unescape_value() {
                                    if let Some(l) = heading_from_style(&v) {
                                        p_heading = Some(l);
                                    }
                                }
                            }
                        }
                    }
                    "outlineLvl" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.local_name().as_ref() == b"val" {
                                if let Ok(v) = attr.unescape_value() {
                                    if let Ok(l) = v.parse::<u64>() {
                                        if l < 6 {
                                            p_heading = Some(l + 1);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    "numPr" => p_is_list = true,
                    "tab" => p_text.push('\t'),
                    "br" | "cr" => p_text.push('\n'),
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_p && in_t => {
                let s = unescape_html_entities(&String::from_utf8_lossy(t.as_ref()));
                p_text.push_str(&s);
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "t" {
                    in_t = false;
                } else if tag == "p" && in_p {
                    in_p = false;
                    let cleaned = p_text.trim().to_string();
                    if !cleaned.is_empty() {
                        if let Some(lvl) = p_heading {
                            flat.push(("heading".to_string(), Some(lvl), cleaned));
                        } else if p_is_list {
                            flat.push(("list".to_string(), None, cleaned));
                        } else {
                            flat.push(("paragraph".to_string(), None, cleaned));
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    if flat.is_empty() {
        return Err(ApiError::bad_request("DOCX 中未识别到任何有效段落"));
    }

    let h1_count = flat
        .iter()
        .filter(|(k, l, _)| k == "heading" && *l == Some(1))
        .count();
    let h2_count = flat
        .iter()
        .filter(|(k, l, _)| k == "heading" && *l == Some(2))
        .count();

    let split_level = if h1_count >= 2 {
        Some(1)
    } else if h1_count == 1 && h2_count >= 2 {
        Some(2)
    } else if h1_count == 0 && h2_count >= 2 {
        Some(2)
    } else {
        None
    };

    let mut raw_chapters: Vec<Vec<(String, Option<u64>, String)>> = Vec::new();
    if let Some(sl) = split_level {
        let mut cur: Vec<(String, Option<u64>, String)> = Vec::new();
        for item in flat {
            if item.0 == "heading" && item.1 == Some(sl) && !cur.is_empty() {
                let only_doc_title =
                    cur.len() == 1 && cur[0].0 == "heading" && cur[0].1 == Some(1) && sl == 2;
                if only_doc_title {
                    cur.clear();
                } else {
                    raw_chapters.push(std::mem::take(&mut cur));
                }
            }
            cur.push(item);
        }
        if !cur.is_empty() {
            raw_chapters.push(cur);
        }
    } else {
        raw_chapters.push(flat);
    }

    if raw_chapters.len() == 1 && raw_chapters[0][0].0 != "heading" {
        raw_chapters[0].insert(0, ("heading".to_string(), Some(1), title.clone()));
    }

    let total = raw_chapters.len();
    let chapters: Vec<(String, Vec<BlockRow>)> = raw_chapters
        .into_iter()
        .enumerate()
        .map(|(i, items)| {
            let cid = chapter_code(i, total);
            let rows = make_blocks_for_chapter(&cid, items);
            (cid, rows)
        })
        .collect();

    Ok(ConvertedBook {
        title,
        author,
        isbn: String::new(),
        edition: "V1".to_string(),
        start: chapters[0].0.clone(),
        tags: Vec::new(),
        chapters,
        translations: BTreeMap::new(),
        assets: BTreeMap::new(),
        warnings: Vec::new(),
    })
}

pub fn cleanup_expired_stages(stage_root: &Path) {
    let Ok(entries) = fs::read_dir(stage_root) else {
        return;
    };
    let now = unix_now();
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let meta_file = path.join("stage.json");
        let expired = match load_json_typed::<StagedMeta>(&meta_file) {
            Ok(m) => now.saturating_sub(m.created_at) > STAGE_TTL_SECS,
            Err(_) => fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .map(|d| d > Duration::from_secs(STAGE_TTL_SECS))
                .unwrap_or(true),
        };
        if expired {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

pub fn preview_upload(
    bytes: &[u8],
    raw_filename: &str,
    data_root: &Path,
    workspace_dir: &Path,
) -> Result<UploadPreviewResponse, ApiError> {
    if bytes.is_empty() {
        return Err(ApiError::bad_request("上传文件不能为空"));
    }
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err(ApiError::too_large("上传文件超过 30 MiB 限制"));
    }

    let decoded_name = percent_encoding::percent_decode_str(raw_filename)
        .decode_utf8_lossy()
        .to_string();
    let filename = Path::new(&decoded_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("book.txt")
        .to_string();
    let ext = Path::new(&filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let stem = Path::new(&filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("新书")
        .trim()
        .to_string();

    let converted = match ext.as_str() {
        "zip" => parse_openbook_zip(bytes, &stem)?,
        "txt" => parse_txt(bytes, &stem)?,
        "md" | "markdown" => parse_md(bytes, &stem)?,
        "epub" => parse_epub(bytes, &stem)?,
        "docx" => parse_docx(bytes, &stem)?,
        _ => {
            return Err(ApiError::bad_request(
                "仅支持上传 .zip、.txt、.md、.epub 或 .docx 格式文件",
            ));
        }
    };

    let stage_root = data_root.join("upload-stage");
    fs::create_dir_all(&stage_root)
        .map_err(|e| ApiError::internal(format!("创建暂存目录失败：{}", e)))?;
    cleanup_expired_stages(&stage_root);

    let mut id_bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut id_bytes);
    let stage_id = hex::encode(id_bytes);
    let stage_dir = stage_root.join(&stage_id);
    let book_dir = stage_dir.join("book");
    let orig_dir = book_dir.join("数据").join("原文");
    fs::create_dir_all(&orig_dir)
        .map_err(|e| ApiError::internal(format!("初始化暂存书目失败：{}", e)))?;

    let mut block_count = 0usize;
    for (cid, rows) in &converted.chapters {
        block_count += rows.len();
        // Store figure rows with standard `asset` key for OpenBook format compatibility.
        let json_rows: Vec<Value> = rows
            .iter()
            .map(|r| {
                let mut m = Map::new();
                m.insert("id".to_string(), Value::String(r.id.clone()));
                m.insert("kind".to_string(), Value::String(r.kind.clone()));
                if let Some(lvl) = &r.level {
                    m.insert("level".to_string(), lvl.clone());
                }
                if let Some(t) = &r.text {
                    m.insert("text".to_string(), Value::String(t.clone()));
                }
                if r.kind == "figure" {
                    if let Some(img) = &r.image {
                        m.insert("asset".to_string(), Value::String(img.clone()));
                    }
                }
                Value::Object(m)
            })
            .collect();
        atomic_write_json(&orig_dir.join(format!("{}.json", cid)), &json_rows)
            .map_err(|e| ApiError::internal(format!("写入暂存章节失败：{}", e)))?;
    }

    for (ed, ch_map) in &converted.translations {
        let ed_dir = book_dir.join("数据").join(ed);
        fs::create_dir_all(&ed_dir)
            .map_err(|e| ApiError::internal(format!("写入暂存译本目录失败：{}", e)))?;
        for (cid, tr_map) in ch_map {
            atomic_write_json(&ed_dir.join(format!("{}.json", cid)), tr_map)
                .map_err(|e| ApiError::internal(format!("写入暂存译文失败：{}", e)))?;
        }
    }

    let mut has_cover = false;
    for (rel, data) in &converted.assets {
        let dst = book_dir.join("数据").join("资源").join(rel);
        atomic_write_bytes(&dst, data)
            .map_err(|e| ApiError::internal(format!("写入暂存资源失败：{}", e)))?;
        if rel.starts_with("封面.") {
            has_cover = true;
        }
    }

    // Build first chapter preview
    let (first_cid, first_rows) = &converted.chapters[0];
    let first_tr = converted
        .translations
        .get(&converted.edition)
        .and_then(|m| m.get(first_cid));
    let first_raw_vals: Vec<Value> = first_rows
        .iter()
        .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
        .collect();
    let empty_tr = BTreeMap::new();
    let first_title = chapter_title(&first_raw_vals, first_tr.unwrap_or(&empty_tr))
        .unwrap_or_else(|| first_cid.clone());
    let preview_blocks: Vec<PreviewBlock> = first_rows
        .iter()
        .take(12)
        .map(|r| PreviewBlock {
            id: r.id.clone(),
            kind: r.kind.clone(),
            text: r.text.clone().unwrap_or_default(),
            translated: first_tr.and_then(|m| m.get(&r.id).cloned()),
        })
        .collect();

    let preview = ChapterPreview {
        chapter_id: first_cid.clone(),
        chapter_title: first_title,
        blocks: preview_blocks,
    };

    let staged = StagedMeta {
        stage_id: stage_id.clone(),
        created_at: unix_now(),
        format: if ext == "markdown" {
            "md".to_string()
        } else {
            ext
        },
        filename,
        title: converted.title,
        author: converted.author,
        isbn: converted.isbn,
        edition: converted.edition,
        start: converted.start,
        tags: converted.tags,
        chapter_count: converted.chapters.len(),
        block_count,
        has_cover,
        has_translation: !converted.translations.is_empty(),
        warnings: converted.warnings,
        preview,
    };

    atomic_write_json(&stage_dir.join("stage.json"), &staged)
        .map_err(|e| ApiError::internal(format!("写入暂存元数据失败：{}", e)))?;

    let (conflict, conflict_reason) = match sanitize_book_folder_name(&staged.title) {
        Ok(folder_name) => {
            if workspace_dir.join(&folder_name).exists() {
                (
                    true,
                    Some(format!(
                        "本机书库已存在同名书籍《{}》，提交前请修改书名",
                        folder_name
                    )),
                )
            } else {
                (false, None)
            }
        }
        Err(e) => (true, Some(e.detail)),
    };

    Ok(UploadPreviewResponse {
        stage_id: staged.stage_id,
        format: staged.format,
        filename: staged.filename,
        title: staged.title,
        author: staged.author,
        isbn: staged.isbn,
        edition: staged.edition,
        start: staged.start,
        tags: staged.tags,
        chapter_count: staged.chapter_count,
        block_count: staged.block_count,
        has_cover: staged.has_cover,
        has_translation: staged.has_translation,
        conflict,
        conflict_reason,
        warnings: staged.warnings,
        preview: staged.preview,
    })
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("创建目录失败：{}", e))?;
    for entry in fs::read_dir(src).map_err(|e| format!("读取目录失败：{}", e))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if is_symlink(&sp) {
            return Err("拒绝复制符号链接".to_string());
        }
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp).map_err(|e| format!("复制文件失败：{}", e))?;
        }
    }
    Ok(())
}

fn make_branch_slug(title: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 28 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "book".to_string()
    } else {
        trimmed.to_string()
    }
}

fn run_pr_workflow(
    runner: &dyn CommandRunner,
    upstream_repo: &str,
    staged_book_dir: &Path,
    folder_name: &str,
    title: &str,
    author: &str,
    tags: &[String],
) -> Result<(String, String, String), ApiError> {
    let gh = check_gh_status(runner);
    if !gh.authenticated {
        return Err(ApiError::bad_request(gh.message));
    }
    let username = gh.username.ok_or_else(|| {
        ApiError::bad_request("无法识别当前 GitHub CLI 登录账号，请先执行 gh auth login")
    })?;
    let repo_name = upstream_repo
        .split('/')
        .nth(1)
        .filter(|s| !s.is_empty())
        .unwrap_or("openbook-library");
    let fork_repo = format!("{}/{}", username, repo_name);

    // 1. Ensure user fork exists (idempotent)
    let fork_out = runner
        .run("gh", &["repo", "fork", upstream_repo, "--clone=false"], None)
        .map_err(ApiError::internal)?;
    if !fork_out.success {
        return Err(ApiError::internal(format!(
            "Fork 上游仓库 {} 失败：{}",
            upstream_repo,
            fork_out.stderr.trim()
        )));
    }

    // 2. Shallow clone upstream main into an isolated temporary directory
    let tmp = tempfile::tempdir()
        .map_err(|e| ApiError::internal(format!("创建 PR 临时目录失败：{}", e)))?;
    let repo_dir = tmp.path().join("repo");
    let repo_dir_str = repo_dir.to_string_lossy().to_string();

    let clone_out = runner
        .run(
            "gh",
            &[
                "repo",
                "clone",
                upstream_repo,
                &repo_dir_str,
                "--",
                "--depth",
                "1",
                "--branch",
                "main",
            ],
            None,
        )
        .map_err(ApiError::internal)?;
    if !clone_out.success {
        return Err(ApiError::internal(format!(
            "克隆上游仓库 {} 失败：{}",
            upstream_repo,
            clone_out.stderr.trim()
        )));
    }

    // 3. Check upstream main conflict
    let upstream_book_dir = repo_dir.join(folder_name);
    if upstream_book_dir.exists() {
        return Err(ApiError::conflict(format!(
            "上游书库 {} 已存在同名书籍目录《{}》，请修改书名后再提 PR",
            upstream_repo, folder_name
        )));
    }

    // 4. Create feature branch
    let ts = Utc::now().format("%Y%m%d%H%M%S");
    let branch = format!("add-book/{}-{}", make_branch_slug(title), ts);
    let co_out = runner
        .run("git", &["checkout", "-b", &branch], Some(&repo_dir))
        .map_err(ApiError::internal)?;
    if !co_out.success {
        return Err(ApiError::internal(format!(
            "创建分支失败：{}",
            co_out.stderr.trim()
        )));
    }

    // 5. Copy book directory into temp clone
    copy_dir_recursive(staged_book_dir, &upstream_book_dir).map_err(ApiError::internal)?;

    // 6. Stage and commit (relying on existing git user config without overriding identity)
    let add_out = runner
        .run("git", &["add", "--", folder_name], Some(&repo_dir))
        .map_err(ApiError::internal)?;
    if !add_out.success {
        return Err(ApiError::internal(format!(
            "git add 失败：{}",
            add_out.stderr.trim()
        )));
    }

    let commit_msg = format!("Add book: {}", title);
    let ci_out = runner
        .run("git", &["commit", "-m", &commit_msg], Some(&repo_dir))
        .map_err(ApiError::internal)?;
    if !ci_out.success {
        return Err(ApiError::internal(format!(
            "git commit 失败（请确认本机已配置 git user.name 和 user.email）：{}",
            ci_out.stderr.trim()
        )));
    }

    // 7. Push to user's fork
    let fork_url = format!("https://github.com/{}.git", fork_repo);
    let _ = runner.run("git", &["remote", "remove", "fork"], Some(&repo_dir));
    let rem_out = runner
        .run("git", &["remote", "add", "fork", &fork_url], Some(&repo_dir))
        .map_err(ApiError::internal)?;
    if !rem_out.success {
        return Err(ApiError::internal(format!(
            "添加 fork 远端失败：{}",
            rem_out.stderr.trim()
        )));
    }

    let push_out = runner
        .run("git", &["push", "-u", "fork", &branch], Some(&repo_dir))
        .map_err(ApiError::internal)?;
    if !push_out.success {
        return Err(ApiError::internal(format!(
            "推送到个人 Fork ({}) 失败：{}",
            fork_repo,
            push_out.stderr.trim()
        )));
    }

    // 8. Open Pull Request against upstream main
    let head_ref = format!("{}:{}", username, branch);
    let pr_title = format!("Add book: {}", title);
    let tags_line = if tags.is_empty() {
        "未分类".to_string()
    } else {
        tags.join("、")
    };
    let pr_body = format!(
        "## 新增书目\n\n- 书名：{}\n- 作者：{}\n- 分类标签：{}\n- 提交方式：OpenBook 本地工作区上传\n",
        title,
        if author.is_empty() { "—" } else { author },
        tags_line
    );
    let pr_out = runner
        .run(
            "gh",
            &[
                "pr",
                "create",
                "--repo",
                upstream_repo,
                "--head",
                &head_ref,
                "--base",
                "main",
                "--title",
                &pr_title,
                "--body",
                &pr_body,
            ],
            Some(&repo_dir),
        )
        .map_err(ApiError::internal)?;
    if !pr_out.success {
        return Err(ApiError::internal(format!(
            "创建 Pull Request 失败：{}",
            pr_out.stderr.trim()
        )));
    }

    let pr_url = pr_out
        .stdout
        .lines()
        .rev()
        .find(|l| l.trim().starts_with("http"))
        .map(|l| l.trim().to_string())
        .unwrap_or_else(|| pr_out.stdout.trim().to_string());

    // `tmp` drops here, completely cleaning up the isolated clone directory.
    Ok((pr_url, fork_repo, branch))
}

pub fn submit_upload(
    req: UploadSubmitRequest,
    data_root: &Path,
    workspace_dir: &Path,
    upstream_repo: &str,
    runner: Arc<dyn CommandRunner>,
) -> Result<UploadSubmitResponse, ApiError> {
    static RE_STAGE: OnceLock<Regex> = OnceLock::new();
    let re_stage = RE_STAGE.get_or_init(|| Regex::new(r"^[a-f0-9]{32}$").unwrap());
    if !re_stage.is_match(&req.stage_id) {
        return Err(ApiError::bad_request("无效的暂存编号"));
    }

    let stage_root = data_root.join("upload-stage");
    cleanup_expired_stages(&stage_root);

    let stage_dir = stage_root.join(&req.stage_id);
    let stage_meta_path = stage_dir.join("stage.json");
    let staged_book_dir = stage_dir.join("book");
    if !stage_meta_path.is_file() || !staged_book_dir.is_dir() {
        return Err(ApiError::not_found("上传暂存已过期或不存在，请重新选择文件"));
    }
    let staged = load_json_typed::<StagedMeta>(&stage_meta_path)
        .map_err(|_| ApiError::not_found("暂存元数据读取失败"))?;

    let folder_name = sanitize_book_folder_name(&req.title)?;
    let author = req.author.trim().chars().take(120).collect::<String>();
    let isbn = validate_and_clean_isbn(&req.isbn)?;
    let edition = if req.edition.trim().is_empty() {
        staged.edition.clone()
    } else {
        let ed = req.edition.trim();
        if !crate::store::re_chapter_id().is_match(ed) || RESERVED_DATA_DIRS.contains(&ed) {
            return Err(ApiError::bad_request("无效的译本名称"));
        }
        ed.to_string()
    };
    let tags = validate_and_normalize_tags(&req.tags)?;

    if req.submit_pr && !req.rights_confirmed {
        return Err(ApiError::bad_request(
            "提交 Pull Request 至公共书库前，必须先勾选分享授权确认",
        ));
    }

    let target_dir = workspace_dir.join(&folder_name);
    if target_dir.exists() {
        return Err(ApiError::conflict(format!(
            "本机书库已存在同名书籍《{}》，拒绝覆盖",
            folder_name
        )));
    }

    // Write final 数据/项目.json inside staged book folder first
    let mut project = Map::new();
    project.insert("title".to_string(), Value::String(folder_name.clone()));
    if !author.is_empty() {
        project.insert("author".to_string(), Value::String(author.clone()));
    }
    if !isbn.is_empty() {
        project.insert("isbn".to_string(), Value::String(isbn.clone()));
    }
    project.insert("edition".to_string(), Value::String(edition.clone()));
    project.insert("start".to_string(), Value::String(staged.start.clone()));
    project.insert(
        "tags".to_string(),
        Value::Array(tags.iter().cloned().map(Value::String).collect()),
    );
    atomic_write_json(&staged_book_dir.join("数据").join("项目.json"), &project)
        .map_err(|e| ApiError::internal(format!("写入项目元数据失败：{}", e)))?;

    // Run PR workflow BEFORE moving into local workspace so failure leaves workspace clean and stage reusable.
    let (pr_url, fork_repo, branch) = if req.submit_pr {
        let (url, fork, br) = run_pr_workflow(
            runner.as_ref(),
            upstream_repo,
            &staged_book_dir,
            &folder_name,
            &folder_name,
            &author,
            &tags,
        )?;
        (Some(url), Some(fork), Some(br))
    } else {
        (None, None, None)
    };

    // Atomically install into local workspace via hidden staging sibling dir + rename
    let temp_target = workspace_dir.join(format!(".uploading-{}", req.stage_id));
    if temp_target.exists() {
        let _ = fs::remove_dir_all(&temp_target);
    }
    if let Err(e) = copy_dir_recursive(&staged_book_dir, &temp_target) {
        let _ = fs::remove_dir_all(&temp_target);
        return Err(ApiError::internal(format!("写入本机书库失败：{}", e)));
    }
    if target_dir.exists() {
        let _ = fs::remove_dir_all(&temp_target);
        return Err(ApiError::conflict(format!(
            "本机书库已存在同名书籍《{}》，拒绝覆盖",
            folder_name
        )));
    }
    if let Err(e) = fs::rename(&temp_target, &target_dir) {
        let _ = fs::remove_dir_all(&temp_target);
        return Err(ApiError::internal(format!("原子落盘本机书库失败：{}", e)));
    }

    // Remove used stage directory
    let _ = fs::remove_dir_all(&stage_dir);

    let book_id = direct_id(&target_dir);
    Ok(UploadSubmitResponse {
        ok: true,
        book_id,
        folder: folder_name.clone(),
        title: folder_name,
        author,
        isbn,
        edition,
        tags,
        saved_locally: true,
        pr_url,
        fork_repo,
        branch,
    })
}
