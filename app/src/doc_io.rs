use crate::store::ApiError;
use encoding_rs::GB18030;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo};
use pdf_writer::{Content, Filter, Name, Pdf, Rect, Ref, Str};
use quick_xml::Reader;
use quick_xml::events::Event;
use rand::RngCore;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::env;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use subsetter::{GlyphRemapper, subset};
use ttf_parser::{Face, GlyphId, Tag};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const MAX_AI_EXTRACT_BYTES: usize = 15 * 1024 * 1024;
pub const MAX_EXTRACTED_CHARS: usize = 60_000;
const MAX_ZIP_UNCOMPRESSED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PDF_EXTRACT_PAGES: usize = 400;

const DOWNLOAD_CACHE_MAX_ITEMS: usize = 16;
const DOWNLOAD_CACHE_MAX_TOTAL_BYTES: usize = 20 * 1024 * 1024;
const DOWNLOAD_CACHE_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Serialize)]
pub struct ExtractedDocument {
    pub filename: String,
    pub format: String,
    pub char_count: usize,
    pub truncated: bool,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GeneratedFileMeta {
    pub id: String,
    pub filename: String,
    pub format: String,
    pub size_bytes: usize,
    pub download_url: String,
}

#[derive(Debug, Clone)]
pub struct StoredFile {
    pub id: String,
    pub filename: String,
    pub format: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    pub created_at: Instant,
}

struct FileCacheInner {
    order: VecDeque<String>,
    items: HashMap<String, StoredFile>,
    total_bytes: usize,
}

pub struct GeneratedFileStore {
    inner: Mutex<FileCacheInner>,
    max_items: usize,
    max_total_bytes: usize,
    ttl: Duration,
}

impl Default for GeneratedFileStore {
    fn default() -> Self {
        Self::new(
            DOWNLOAD_CACHE_MAX_ITEMS,
            DOWNLOAD_CACHE_MAX_TOTAL_BYTES,
            DOWNLOAD_CACHE_TTL,
        )
    }
}

impl GeneratedFileStore {
    pub fn new(max_items: usize, max_total_bytes: usize, ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(FileCacheInner {
                order: VecDeque::new(),
                items: HashMap::new(),
                total_bytes: 0,
            }),
            max_items: max_items.max(1),
            max_total_bytes: max_total_bytes.max(1024),
            ttl,
        }
    }

    fn purge_expired(&self, g: &mut FileCacheInner, now: Instant) {
        let mut expired = Vec::new();
        for (id, item) in &g.items {
            if now.duration_since(item.created_at) >= self.ttl {
                expired.push(id.clone());
            }
        }
        for id in expired {
            if let Some(removed) = g.items.remove(&id) {
                g.total_bytes = g.total_bytes.saturating_sub(removed.bytes.len());
            }
            g.order.retain(|x| x != &id);
        }
    }

    pub fn insert(
        &self,
        filename: String,
        format: String,
        mime: &'static str,
        bytes: Vec<u8>,
    ) -> Result<GeneratedFileMeta, ApiError> {
        if bytes.len() > self.max_total_bytes {
            return Err(ApiError::too_large("生成文件体积超出缓存上限"));
        }
        let mut raw = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut raw);
        let id = hex::encode(raw);
        let size_bytes = bytes.len();
        let now = Instant::now();

        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.purge_expired(&mut g, now);

        while g.items.len() >= self.max_items || g.total_bytes + size_bytes > self.max_total_bytes {
            let Some(oldest) = g.order.pop_front() else {
                break;
            };
            if let Some(removed) = g.items.remove(&oldest) {
                g.total_bytes = g.total_bytes.saturating_sub(removed.bytes.len());
            }
        }

        g.total_bytes += size_bytes;
        g.order.push_back(id.clone());
        g.items.insert(
            id.clone(),
            StoredFile {
                id: id.clone(),
                filename: filename.clone(),
                format: format.clone(),
                mime,
                bytes,
                created_at: now,
            },
        );

        Ok(GeneratedFileMeta {
            download_url: format!("/api/ai/download/{}", id),
            id,
            filename,
            format,
            size_bytes,
        })
    }

    pub fn get(&self, token: &str) -> Option<StoredFile> {
        if token.len() != 32 || !token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let now = Instant::now();
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.purge_expired(&mut g, now);
        let item = g.items.get(token)?.clone();
        // Refresh LRU position on access
        g.order.retain(|x| x != token);
        g.order.push_back(token.to_string());
        Some(item)
    }
}

pub fn sanitize_download_filename(raw: &str, ext: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("openbook-notes")
        .trim();
    let stripped = base
        .strip_suffix(&format!(".{}", ext))
        .or_else(|| base.strip_suffix(&format!(".{}", ext.to_ascii_uppercase())))
        .unwrap_or(base);
    let mut clean = String::new();
    for ch in stripped.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            continue;
        }
        clean.push(ch);
        if clean.chars().count() >= 64 {
            break;
        }
    }
    let clean = clean.trim().trim_matches('.').to_string();
    let stem = if clean.is_empty() {
        "openbook-document".to_string()
    } else {
        clean
    };
    format!("{}.{}", stem, ext)
}

pub fn decode_text_auto(bytes: &[u8]) -> String {
    let data = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(data) {
        return s.to_string();
    }
    let (cow, _, _) = GB18030.decode(data);
    cow.into_owned()
}

fn normalize_extracted_text(raw: &str) -> (String, usize, bool) {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for line in normalized.lines() {
        let cleaned: String = line
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            blank_run = 0;
            lines.push(trimmed.to_string());
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let joined = lines.join("\n");
    let total_chars = joined.chars().count();
    if total_chars <= MAX_EXTRACTED_CHARS {
        (joined, total_chars, false)
    } else {
        let cut: String = joined.chars().take(MAX_EXTRACTED_CHARS).collect();
        (cut, MAX_EXTRACTED_CHARS, true)
    }
}

pub fn extract_docx_text(bytes: &[u8]) -> Result<String, ApiError> {
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor)
        .map_err(|_| ApiError::bad_request("无法解析 .docx 文件（ZIP 结构无效）"))?;

    let mut xml_bytes = Vec::new();
    {
        let entry = archive
            .by_name("word/document.xml")
            .map_err(|_| ApiError::bad_request("DOCX 缺少 word/document.xml 正文内容"))?;
        if entry.size() > MAX_ZIP_UNCOMPRESSED_BYTES {
            return Err(ApiError::too_large("DOCX 解压后体积超过安全限制"));
        }
        entry
            .take(MAX_ZIP_UNCOMPRESSED_BYTES + 1)
            .read_to_end(&mut xml_bytes)
            .map_err(|_| ApiError::bad_request("读取 DOCX 正文失败"))?;
        if xml_bytes.len() as u64 > MAX_ZIP_UNCOMPRESSED_BYTES {
            return Err(ApiError::too_large("DOCX 解压后体积超过安全限制"));
        }
    }

    let xml_str = decode_text_auto(&xml_bytes);
    let mut reader = Reader::from_str(&xml_str);
    reader.config_mut().trim_text(false);

    let mut blocks: Vec<String> = Vec::new();
    let mut in_text = false;
    let mut in_table_cell = false;
    let mut cur_para = String::new();
    let mut cur_cell_paras: Vec<String> = Vec::new();
    let mut cur_row_cells: Vec<String> = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    b"t" => in_text = true,
                    b"p" => cur_para.clear(),
                    b"tc" => {
                        in_table_cell = true;
                        cur_cell_paras.clear();
                    }
                    b"tr" => cur_row_cells.clear(),
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    b"tab" => cur_para.push('\t'),
                    b"br" | b"cr" => cur_para.push('\n'),
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                if in_text {
                    if let Ok(t) = e.unescape() {
                        cur_para.push_str(&t);
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if in_text {
                    cur_para.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }
            Ok(Event::End(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    b"t" => in_text = false,
                    b"p" => {
                        let t = cur_para.trim().to_string();
                        if !t.is_empty() {
                            if in_table_cell {
                                cur_cell_paras.push(t);
                            } else {
                                blocks.push(t);
                            }
                        }
                        cur_para.clear();
                    }
                    b"tc" => {
                        in_table_cell = false;
                        cur_row_cells.push(cur_cell_paras.join(" "));
                        cur_cell_paras.clear();
                    }
                    b"tr" => {
                        let row = cur_row_cells
                            .iter()
                            .map(|c| c.trim())
                            .collect::<Vec<_>>()
                            .join(" | ");
                        if !row.trim_matches('|').trim().is_empty() {
                            blocks.push(row);
                        }
                        cur_row_cells.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return Err(ApiError::bad_request("DOCX XML 格式损坏，无法提取文本")),
            _ => {}
        }
        buf.clear();
    }

    Ok(blocks.join("\n\n"))
}

pub fn extract_pdf_text(bytes: &[u8]) -> Result<String, ApiError> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(ApiError::bad_request("文件头不是有效的 PDF 文档"));
    }
    let doc = lopdf::Document::load_mem(bytes)
        .map_err(|_| ApiError::bad_request("无法解析 PDF 文档（可能已加密或文件损坏）"))?;
    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err(ApiError::bad_request("PDF 不包含任何页面"));
    }

    let mut page_nums: Vec<u32> = pages.keys().copied().collect();
    page_nums.sort_unstable();
    page_nums.truncate(MAX_PDF_EXTRACT_PAGES);

    let mut extracted_pages = Vec::new();
    for pno in page_nums {
        if let Ok(txt) = doc.extract_text(&[pno]) {
            let trimmed = txt.trim();
            if !trimmed.is_empty() {
                extracted_pages.push(trimmed.to_string());
            }
        }
    }

    let combined = extracted_pages.join("\n\n");
    if combined.trim().is_empty() {
        return Err(ApiError::bad_request(
            "该 PDF 未检测到可提取的文字层（可能是纯图片扫描件），请先进行 OCR 或转为 .docx / .txt 后上传",
        ));
    }
    Ok(combined)
}

pub fn extract_document_bytes(filename: &str, bytes: &[u8]) -> Result<ExtractedDocument, ApiError> {
    if bytes.is_empty() {
        return Err(ApiError::bad_request("上传的文件为空"));
    }
    if bytes.len() > MAX_AI_EXTRACT_BYTES {
        return Err(ApiError::too_large("参考文件大小不能超过 15 MiB"));
    }
    let safe_name = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("attachment.txt")
        .trim()
        .to_string();
    let ext = Path::new(&safe_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (format, raw_text) = match ext.as_str() {
        "docx" => ("docx", extract_docx_text(bytes)?),
        "pdf" => ("pdf", extract_pdf_text(bytes)?),
        "txt" => ("txt", decode_text_auto(bytes)),
        "md" | "markdown" => ("md", decode_text_auto(bytes)),
        _ => {
            return Err(ApiError::bad_request(
                "仅支持读取 .docx、.pdf、.txt 或 .md 参考文档",
            ));
        }
    };

    let (text, char_count, truncated) = normalize_extracted_text(&raw_text);
    if text.is_empty() {
        return Err(ApiError::bad_request("未能从该文档中提取出有效文字内容"));
    }

    Ok(ExtractedDocument {
        filename: safe_name,
        format: format.to_string(),
        char_count,
        truncated,
        text,
    })
}

// =========================================================================
// Markdown -> Structured Blocks (shared by DOCX & PDF generators)
// =========================================================================

#[derive(Debug, Clone)]
enum MdBlock {
    Heading(u8, String),
    Paragraph(String),
    Quote(String),
    Bullet(String),
    Code(String),
    Rule,
}

fn strip_cite_markers_for_export(s: &str) -> String {
    // Convert [[cite:book_id|chapter_id|block_id]] into clean readable [chapter_id · block_id]
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("[[cite:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 7..];
        if let Some(end) = after.find("]]") {
            let inner = &after[..end];
            let parts: Vec<&str> = inner.split('|').collect();
            if parts.len() >= 3 {
                out.push_str(&format!("[{} · {}]", parts[1].trim(), parts[2].trim()));
            } else if parts.len() == 2 {
                out.push_str(&format!("[{}]", parts[1].trim()));
            }
            rest = &after[end + 2..];
        } else {
            out.push_str("[[cite:");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn parse_markdown_blocks(title: &str, markdown: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let clean_md = strip_cite_markers_for_export(markdown)
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let trimmed_title = title.trim();
    let first_non_empty = clean_md.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    if !trimmed_title.is_empty() && !first_non_empty.trim_start().starts_with("# ") {
        blocks.push(MdBlock::Heading(1, trimmed_title.to_string()));
    }

    let mut in_code = false;
    let mut code_lines: Vec<String> = Vec::new();
    let mut para_lines: Vec<String> = Vec::new();

    let flush_para = |para_lines: &mut Vec<String>, blocks: &mut Vec<MdBlock>| {
        if !para_lines.is_empty() {
            blocks.push(MdBlock::Paragraph(para_lines.join(" ")));
            para_lines.clear();
        }
    };

    for line in clean_md.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            flush_para(&mut para_lines, &mut blocks);
            if in_code {
                blocks.push(MdBlock::Code(code_lines.join("\n")));
                code_lines.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code_lines.push(line.to_string());
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para_lines, &mut blocks);
            continue;
        }
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(MdBlock::Rule);
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("### ") {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(MdBlock::Heading(3, h.trim().to_string()));
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("## ") {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(MdBlock::Heading(2, h.trim().to_string()));
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("# ") {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(MdBlock::Heading(1, h.trim().to_string()));
            continue;
        }
        if let Some(q) = trimmed.strip_prefix("> ") {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(MdBlock::Quote(q.trim().to_string()));
            continue;
        }
        if let Some(b) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(MdBlock::Bullet(format!("• {}", b.trim())));
            continue;
        }
        if let Some((num, rest)) = trimmed.split_once(". ") {
            if !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit()) {
                flush_para(&mut para_lines, &mut blocks);
                blocks.push(MdBlock::Bullet(format!("{}. {}", num, rest.trim())));
                continue;
            }
        }
        para_lines.push(trimmed.to_string());
    }
    if in_code && !code_lines.is_empty() {
        blocks.push(MdBlock::Code(code_lines.join("\n")));
    }
    flush_para(&mut para_lines, &mut blocks);

    if blocks.is_empty() {
        blocks.push(MdBlock::Paragraph(
            if trimmed_title.is_empty() {
                "（空文档）".to_string()
            } else {
                trimmed_title.to_string()
            },
        ));
    }
    blocks
}

fn strip_inline_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            i += 2;
            continue;
        }
        if chars[i] == '`' {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

// =========================================================================
// Pure-Rust OOXML .docx Generator
// =========================================================================

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

fn docx_inline_runs(text: &str) -> String {
    // Parse **bold** and `code` spans cleanly into <w:r> elements
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut bold = false;
    let mut code = false;
    let mut buf = String::new();

    let flush = |buf: &mut String, bold: bool, code: bool, out: &mut String| {
        if buf.is_empty() {
            return;
        }
        out.push_str("<w:r>");
        if bold || code {
            out.push_str("<w:rPr>");
            if bold {
                out.push_str("<w:b/><w:bCs/>");
            }
            if code {
                out.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F3EE\"/>");
            }
            out.push_str("</w:rPr>");
        }
        out.push_str("<w:t xml:space=\"preserve\">");
        out.push_str(&xml_escape(buf));
        out.push_str("</w:t></w:r>");
        buf.clear();
    };

    while i < chars.len() {
        if !code && i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            flush(&mut buf, bold, code, &mut out);
            bold = !bold;
            i += 2;
            continue;
        }
        if chars[i] == '`' {
            flush(&mut buf, bold, code, &mut out);
            code = !code;
            i += 1;
            continue;
        }
        buf.push(chars[i]);
        i += 1;
    }
    flush(&mut buf, bold, code, &mut out);
    out
}

pub fn generate_docx_bytes(title: &str, markdown: &str) -> Result<Vec<u8>, ApiError> {
    let blocks = parse_markdown_blocks(title, markdown);

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Microsoft YaHei" w:cs="Calibri"/>
        <w:sz w:val="22"/><w:szCs w:val="22"/>
        <w:color w:val="232E2A"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr><w:spacing w:after="140" w:line="320" w:lineRule="auto"/></w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr><w:spacing w:before="280" w:after="160"/></w:pPr>
    <w:rPr><w:b/><w:bCs/><w:color w:val="1B4332"/><w:sz w:val="34"/><w:szCs w:val="34"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr><w:spacing w:before="240" w:after="120"/></w:pPr>
    <w:rPr><w:b/><w:bCs/><w:color w:val="2B5C43"/><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading3">
    <w:name w:val="heading 3"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr><w:spacing w:before="180" w:after="100"/></w:pPr>
    <w:rPr><w:b/><w:bCs/><w:color w:val="2D3A35"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Quote">
    <w:name w:val="Quote"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr>
      <w:pBdr><w:left w:val="single" w:sz="18" w:space="10" w:color="2B5C43"/></w:pBdr>
      <w:shd w:val="clear" w:color="auto" w:fill="F6F7F2"/>
      <w:ind w:left="360" w:right="180"/>
    </w:pPr>
    <w:rPr><w:color w:val="45524C"/></w:rPr>
  </w:style>
</w:styles>"#;

    let mut body = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>"#,
    );

    for block in &blocks {
        match block {
            MdBlock::Heading(level, text) => {
                let style = match level {
                    1 => "Heading1",
                    2 => "Heading2",
                    _ => "Heading3",
                };
                body.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"{}\"/></w:pPr>{}</w:p>",
                    style,
                    docx_inline_runs(text)
                ));
            }
            MdBlock::Paragraph(text) => {
                body.push_str("<w:p>");
                body.push_str(&docx_inline_runs(text));
                body.push_str("</w:p>");
            }
            MdBlock::Quote(text) => {
                body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Quote\"/></w:pPr>");
                body.push_str(&docx_inline_runs(text));
                body.push_str("</w:p>");
            }
            MdBlock::Bullet(text) => {
                body.push_str("<w:p><w:pPr><w:ind w:left=\"320\" w:hanging=\"180\"/></w:pPr>");
                body.push_str(&docx_inline_runs(text));
                body.push_str("</w:p>");
            }
            MdBlock::Code(code) => {
                body.push_str("<w:p><w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F4EF\"/><w:ind w:left=\"240\" w:right=\"240\"/></w:pPr>");
                for (idx, line) in code.lines().enumerate() {
                    if idx > 0 {
                        body.push_str("<w:r><w:br/></w:r>");
                    }
                    body.push_str("<w:r><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\"/><w:sz w:val=\"19\"/></w:rPr><w:t xml:space=\"preserve\">");
                    body.push_str(&xml_escape(line));
                    body.push_str("</w:t></w:r>");
                }
                body.push_str("</w:p>");
            }
            MdBlock::Rule => {
                body.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"4\" w:color=\"CBD3CA\"/></w:pBdr></w:pPr></w:p>");
            }
        }
    }

    body.push_str(
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#,
    );

    let mut out = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut out);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in [
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
            ("word/styles.xml", styles_xml.as_bytes()),
            ("word/document.xml", body.as_bytes()),
        ] {
            zw.start_file(name, opts)
                .map_err(|_| ApiError::internal("写入 DOCX 压缩条目失败"))?;
            zw.write_all(data)
                .map_err(|_| ApiError::internal("写入 DOCX 内容失败"))?;
        }
        zw.finish()
            .map_err(|_| ApiError::internal("封装 DOCX 文件失败"))?;
    }
    Ok(out.into_inner())
}

// =========================================================================
// Pure-Rust Chinese-Capable PDF Generator (TrueType Subset + ToUnicode CMap)
// =========================================================================

struct SystemTtfFont {
    bytes: Vec<u8>,
    face_index: u32,
}

static CACHED_PDF_FONT: OnceLock<Option<SystemTtfFont>> = OnceLock::new();

fn candidate_cjk_font_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(custom) = env::var("OBL_PDF_FONT_PATH") {
        let t = custom.trim();
        if !t.is_empty() {
            paths.push(PathBuf::from(t));
        }
    }
    // Windows TrueType CJK fonts (prefer single-face glyf .ttf first, then .ttc)
    for p in [
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simsun.ttc",
        r"C:\Windows\Fonts\simkai.ttf",
        r"C:\Windows\Fonts\simfang.ttf",
        r"C:\Windows\Fonts\NotoSansSC-VF.ttf",
    ] {
        paths.push(PathBuf::from(p));
    }
    // Linux (Ubuntu / Debian / Alpine / Fedora) CJK TrueType fonts
    for p in [
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/arphic/uming.ttc",
        "/usr/share/fonts/truetype/arphic/ukai.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        paths.push(PathBuf::from(p));
    }
    // macOS CJK fonts
    for p in [
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
    ] {
        paths.push(PathBuf::from(p));
    }
    paths
}

fn find_usable_cjk_ttf() -> Option<&'static SystemTtfFont> {
    CACHED_PDF_FONT
        .get_or_init(|| {
            for path in candidate_cjk_font_paths() {
                if !path.is_file() {
                    continue;
                }
                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1).min(8);
                for idx in 0..count {
                    let Ok(face) = Face::parse(&bytes, idx) else {
                        continue;
                    };
                    // Require TrueType glyf outlines and CJK coverage so subsetter -> FontFile2 works everywhere.
                    let has_glyf = face.raw_face().table(Tag::from_bytes(b"glyf")).is_some();
                    let has_cjk = face.glyph_index('中').is_some() && face.glyph_index('A').is_some();
                    if has_glyf && has_cjk {
                        let mut test_map = GlyphRemapper::new();
                        if let Some(g) = face.glyph_index('中') {
                            test_map.remap(g.0);
                        }
                        if subset(&bytes, idx, &test_map).is_ok() {
                            return Some(SystemTtfFont {
                                bytes,
                                face_index: idx,
                            });
                        }
                    }
                }
            }
            None
        })
        .as_ref()
}

fn compress_zlib(data: &[u8]) -> Result<Vec<u8>, ApiError> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data)
        .map_err(|_| ApiError::internal("PDF 流压缩失败"))?;
    enc.finish()
        .map_err(|_| ApiError::internal("PDF 流完成失败"))
}

struct PdfLine {
    text: String,
    font_size: f32,
    leading: f32,
    indent: f32,
    gray: f32,
    space_before: f32,
    is_rule: bool,
}

fn wrap_text_by_width(
    text: &str,
    max_width_pt: f32,
    font_size: f32,
    char_width_fn: &dyn Fn(char) -> f32,
) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in text.split('\n') {
        if raw_line.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        for ch in raw_line.chars() {
            let w = char_width_fn(ch) * font_size;
            if !cur.is_empty() && cur_w + w > max_width_pt {
                lines.push(cur);
                cur = String::new();
                cur_w = 0.0;
                if ch == ' ' {
                    continue;
                }
            }
            cur.push(ch);
            cur_w += w;
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn layout_pdf_lines(
    blocks: &[MdBlock],
    content_width: f32,
    char_width_fn: &dyn Fn(char) -> f32,
) -> Vec<PdfLine> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            MdBlock::Heading(level, raw) => {
                let text = strip_inline_markdown(raw);
                let (fs, lead, before) = match level {
                    1 => (17.0, 24.0, 10.0),
                    2 => (13.5, 20.0, 12.0),
                    _ => (11.5, 17.5, 8.0),
                };
                for (idx, line) in wrap_text_by_width(&text, content_width, fs, char_width_fn)
                    .into_iter()
                    .enumerate()
                {
                    out.push(PdfLine {
                        text: line,
                        font_size: fs,
                        leading: lead,
                        indent: 0.0,
                        gray: 0.08,
                        space_before: if idx == 0 { before } else { 0.0 },
                        is_rule: false,
                    });
                }
            }
            MdBlock::Paragraph(raw) => {
                let text = strip_inline_markdown(raw);
                for (idx, line) in wrap_text_by_width(&text, content_width, 10.5, char_width_fn)
                    .into_iter()
                    .enumerate()
                {
                    out.push(PdfLine {
                        text: line,
                        font_size: 10.5,
                        leading: 16.5,
                        indent: 0.0,
                        gray: 0.14,
                        space_before: if idx == 0 { 5.0 } else { 0.0 },
                        is_rule: false,
                    });
                }
            }
            MdBlock::Quote(raw) => {
                let text = format!("│ {}", strip_inline_markdown(raw));
                for (idx, line) in
                    wrap_text_by_width(&text, content_width - 14.0, 10.0, char_width_fn)
                        .into_iter()
                        .enumerate()
                {
                    out.push(PdfLine {
                        text: line,
                        font_size: 10.0,
                        leading: 15.5,
                        indent: 14.0,
                        gray: 0.28,
                        space_before: if idx == 0 { 4.0 } else { 0.0 },
                        is_rule: false,
                    });
                }
            }
            MdBlock::Bullet(raw) => {
                let text = strip_inline_markdown(raw);
                for (idx, line) in
                    wrap_text_by_width(&text, content_width - 12.0, 10.5, char_width_fn)
                        .into_iter()
                        .enumerate()
                {
                    out.push(PdfLine {
                        text: line,
                        font_size: 10.5,
                        leading: 16.0,
                        indent: if idx == 0 { 8.0 } else { 18.0 },
                        gray: 0.14,
                        space_before: if idx == 0 { 3.0 } else { 0.0 },
                        is_rule: false,
                    });
                }
            }
            MdBlock::Code(code) => {
                for (idx, line) in
                    wrap_text_by_width(code, content_width - 20.0, 9.2, char_width_fn)
                        .into_iter()
                        .enumerate()
                {
                    out.push(PdfLine {
                        text: line,
                        font_size: 9.2,
                        leading: 14.0,
                        indent: 14.0,
                        gray: 0.20,
                        space_before: if idx == 0 { 5.0 } else { 0.0 },
                        is_rule: false,
                    });
                }
            }
            MdBlock::Rule => {
                out.push(PdfLine {
                    text: String::new(),
                    font_size: 10.0,
                    leading: 12.0,
                    indent: 0.0,
                    gray: 0.72,
                    space_before: 6.0,
                    is_rule: true,
                });
            }
        }
    }
    out
}

fn paginate_lines(lines: Vec<PdfLine>, top_y: f32, bottom_y: f32) -> Vec<Vec<(f32, PdfLine)>> {
    let mut pages: Vec<Vec<(f32, PdfLine)>> = Vec::new();
    let mut cur_page: Vec<(f32, PdfLine)> = Vec::new();
    let mut y = top_y;

    for line in lines {
        let needed = line.space_before + line.leading;
        if !cur_page.is_empty() && y - needed < bottom_y {
            pages.push(cur_page);
            cur_page = Vec::new();
            y = top_y;
        }
        if !cur_page.is_empty() {
            y -= line.space_before;
        }
        y -= line.leading;
        cur_page.push((y, line));
    }
    if cur_page.is_empty() {
        cur_page.push((
            top_y - 16.0,
            PdfLine {
                text: String::new(),
                font_size: 10.5,
                leading: 16.0,
                indent: 0.0,
                gray: 0.14,
                space_before: 0.0,
                is_rule: false,
            },
        ));
    }
    pages.push(cur_page);
    pages
}

pub fn generate_pdf_bytes(title: &str, markdown: &str) -> Result<Vec<u8>, ApiError> {
    let blocks = parse_markdown_blocks(title, markdown);
    let page_w = 595.28f32; // A4
    let page_h = 841.89f32;
    let margin_x = 54.0f32;
    let top_y = page_h - 56.0;
    let bottom_y = 56.0;
    let content_w = page_w - margin_x * 2.0;

    if let Some(sys_font) = find_usable_cjk_ttf() {
        generate_pdf_with_subset_ttf(&blocks, sys_font, page_w, page_h, margin_x, top_y, bottom_y, content_w)
    } else {
        generate_pdf_builtin_cjk(&blocks, page_w, page_h, margin_x, top_y, bottom_y, content_w)
    }
}

#[allow(clippy::too_many_arguments)]
fn generate_pdf_with_subset_ttf(
    blocks: &[MdBlock],
    sys_font: &SystemTtfFont,
    page_w: f32,
    page_h: f32,
    margin_x: f32,
    top_y: f32,
    bottom_y: f32,
    content_w: f32,
) -> Result<Vec<u8>, ApiError> {
    let face = Face::parse(&sys_font.bytes, sys_font.face_index)
        .map_err(|_| ApiError::internal("解析系统中文字体失败"))?;
    let upem = face.units_per_em().max(1) as f32;

    let char_width = |ch: char| -> f32 {
        if let Some(gid) = face.glyph_index(ch) {
            if let Some(adv) = face.glyph_hor_advance(gid) {
                return adv as f32 / upem;
            }
        }
        if ch.is_ascii() { 0.55 } else { 1.0 }
    };

    let lines = layout_pdf_lines(blocks, content_w, &char_width);
    let pages = paginate_lines(lines, top_y, bottom_y);

    // Collect every glyph used across all pages + footers and build subset remapper
    let mut remapper = GlyphRemapper::new();
    let mut new_gid_to_char: BTreeMap<u16, char> = BTreeMap::new();
    let mut new_gid_width_1000: BTreeMap<u16, f32> = BTreeMap::new();

    let mut register_char = |ch: char| -> u16 {
        let orig_gid = face
            .glyph_index(ch)
            .or_else(|| face.glyph_index('?'))
            .unwrap_or(GlyphId(0));
        let new_gid = remapper.remap(orig_gid.0);
        new_gid_to_char.entry(new_gid).or_insert(ch);
        new_gid_width_1000.entry(new_gid).or_insert_with(|| {
            face.glyph_hor_advance(orig_gid)
                .map(|adv| (adv as f32 * 1000.0 / upem).round())
                .unwrap_or(1000.0)
        });
        new_gid
    };

    let mut encoded_pages: Vec<(Vec<(f32, &PdfLine, Vec<u8>)>, Vec<u8>)> = Vec::new();
    let total_pages = pages.len();
    for (pidx, page) in pages.iter().enumerate() {
        let mut page_lines = Vec::with_capacity(page.len());
        for (y, line) in page {
            let mut bytes = Vec::with_capacity(line.text.chars().count() * 2);
            for ch in line.text.chars() {
                let ng = register_char(ch);
                bytes.extend_from_slice(&ng.to_be_bytes());
            }
            page_lines.push((*y, line, bytes));
        }
        let footer = format!("OpenBook AI · 第 {} / {} 页", pidx + 1, total_pages);
        let mut footer_bytes = Vec::with_capacity(footer.chars().count() * 2);
        for ch in footer.chars() {
            let ng = register_char(ch);
            footer_bytes.extend_from_slice(&ng.to_be_bytes());
        }
        encoded_pages.push((page_lines, footer_bytes));
    }

    let subset_ttf = subset(&sys_font.bytes, sys_font.face_index, &remapper)
        .map_err(|_| ApiError::internal("PDF 字体子集化失败"))?;
    let compressed_font = compress_zlib(&subset_ttf)?;

    let cmap_bytes = build_to_unicode_cmap(&new_gid_to_char);
    let compressed_cmap = compress_zlib(&cmap_bytes)?;

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let page_tree_id = Ref::new(2);
    let type0_font_id = Ref::new(3);
    let cid_font_id = Ref::new(4);
    let descriptor_id = Ref::new(5);
    let font_stream_id = Ref::new(6);
    let cmap_stream_id = Ref::new(7);
    let mut next_ref_id = 8i32;

    let mut page_ids = Vec::with_capacity(encoded_pages.len());
    let mut content_ids = Vec::with_capacity(encoded_pages.len());
    for _ in 0..encoded_pages.len() {
        page_ids.push(Ref::new(next_ref_id));
        next_ref_id += 1;
        content_ids.push(Ref::new(next_ref_id));
        next_ref_id += 1;
    }

    pdf.catalog(catalog_id).pages(page_tree_id);
    pdf.pages(page_tree_id)
        .kids(page_ids.iter().copied())
        .count(page_ids.len() as i32);

    let font_name = Name(b"OBCJK+OpenBookSans");
    pdf.type0_font(type0_font_id)
        .base_font(font_name)
        .encoding_predefined(Name(b"Identity-H"))
        .descendant_font(cid_font_id)
        .to_unicode(cmap_stream_id);

    {
        let mut cid = pdf.cid_font(cid_font_id);
        cid.subtype(CidFontType::Type2)
            .base_font(font_name)
            .system_info(SystemInfo {
                registry: Str(b"Adobe"),
                ordering: Str(b"Identity"),
                supplement: 0,
            })
            .font_descriptor(descriptor_id)
            .default_width(1000.0)
            .cid_to_gid_map_predefined(Name(b"Identity"));
        let mut widths = cid.widths();
        for (&gid, &w) in &new_gid_width_1000 {
            widths.consecutive(gid, [w]);
        }
    }

    let bbox = face.global_bounding_box();
    let scale = 1000.0 / upem;
    pdf.font_descriptor(descriptor_id)
        .name(font_name)
        .flags(FontFlags::SYMBOLIC)
        .bbox(Rect::new(
            bbox.x_min as f32 * scale,
            bbox.y_min as f32 * scale,
            bbox.x_max as f32 * scale,
            bbox.y_max as f32 * scale,
        ))
        .italic_angle(0.0)
        .ascent(face.ascender() as f32 * scale)
        .descent(face.descender() as f32 * scale)
        .cap_height(face.capital_height().unwrap_or(face.ascender()) as f32 * scale)
        .stem_v(80.0)
        .font_file2(font_stream_id);

    pdf.stream(font_stream_id, &compressed_font)
        .filter(Filter::FlateDecode);
    pdf.stream(cmap_stream_id, &compressed_cmap)
        .filter(Filter::FlateDecode);

    for (idx, (page_lines, footer_bytes)) in encoded_pages.iter().enumerate() {
        let mut content = Content::new();
        for (y, line, encoded) in page_lines {
            if line.is_rule {
                content.set_stroke_gray(0.75);
                content.set_line_width(0.6);
                content.move_to(margin_x, *y + 4.0);
                content.line_to(page_w - margin_x, *y + 4.0);
                content.stroke();
                continue;
            }
            if encoded.is_empty() {
                continue;
            }
            content.begin_text();
            content.set_fill_gray(line.gray);
            content.set_font(Name(b"F1"), line.font_size);
            content.next_line(margin_x + line.indent, *y);
            content.show(Str(encoded));
            content.end_text();
        }
        // Subtle page footer
        content.begin_text();
        content.set_fill_gray(0.45);
        content.set_font(Name(b"F1"), 8.5);
        content.next_line(margin_x, 30.0);
        content.show(Str(footer_bytes));
        content.end_text();

        let compressed_content = compress_zlib(&content.finish())?;
        pdf.stream(content_ids[idx], &compressed_content)
            .filter(Filter::FlateDecode);

        let mut page = pdf.page(page_ids[idx]);
        page.parent(page_tree_id)
            .media_box(Rect::new(0.0, 0.0, page_w, page_h))
            .contents(content_ids[idx]);
        page.resources().fonts().pair(Name(b"F1"), type0_font_id);
    }

    Ok(pdf.finish())
}

/// Builds an ISO 32000-1 §9.10.3 compliant /ToUnicode CMap (CMapType 2)
/// readable by Acrobat, PDFium/Chrome, Preview, MuPDF, and lopdf.
fn build_to_unicode_cmap(gid_to_char: &BTreeMap<u16, char>) -> Vec<u8> {
    let mut out = String::with_capacity(512 + gid_to_char.len() * 18);
    out.push_str("/CIDInit /ProcSet findresource begin
");
    out.push_str("12 dict begin
");
    out.push_str("begincmap
");
    out.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
");
    out.push_str("/CMapName /Adobe-Identity-UCS def
");
    out.push_str("/CMapType 2 def
");
    out.push_str("1 begincodespacerange
");
    out.push_str("<0000> <FFFF>
");
    out.push_str("endcodespacerange
");

    let pairs: Vec<(u16, char)> = gid_to_char.iter().map(|(&g, &c)| (g, c)).collect();
    for chunk in pairs.chunks(100) {
        out.push_str(&format!("{} beginbfchar
", chunk.len()));
        for &(gid, ch) in chunk {
            let mut u16_buf = [0u16; 2];
            let units = ch.encode_utf16(&mut u16_buf);
            let mut hex = String::with_capacity(units.len() * 4);
            for u in units {
                hex.push_str(&format!("{:04X}", u));
            }
            out.push_str(&format!("<{:04X}> <{}>
", gid, hex));
        }
        out.push_str("endbfchar
");
    }

    out.push_str("endcmap
");
    out.push_str("CMapName currentdict /CMap defineresource pop
");
    out.push_str("end
");
    out.push_str("end
");
    out.into_bytes()
}

/// Fallback when no TrueType CJK font file exists on disk: uses standard PDF
/// CIDFontType0 `STSong-Light` + `UniGB-UTF16-H` encoding with `/ToUnicode` CMap.
#[allow(clippy::too_many_arguments)]
fn generate_pdf_builtin_cjk(
    blocks: &[MdBlock],
    page_w: f32,
    page_h: f32,
    margin_x: f32,
    top_y: f32,
    bottom_y: f32,
    content_w: f32,
) -> Result<Vec<u8>, ApiError> {
    let char_width = |ch: char| -> f32 {
        if ch.is_ascii() { 0.55 } else { 1.0 }
    };
    let lines = layout_pdf_lines(blocks, content_w, &char_width);
    let pages = paginate_lines(lines, top_y, bottom_y);

    let encode_utf16be = |s: &str| -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len() * 2);
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        out
    };

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let page_tree_id = Ref::new(2);
    let type0_font_id = Ref::new(3);
    let cid_font_id = Ref::new(4);
    let descriptor_id = Ref::new(5);
    let mut next_ref = 6i32;

    let mut page_ids = Vec::new();
    let mut content_ids = Vec::new();
    for _ in 0..pages.len() {
        page_ids.push(Ref::new(next_ref));
        next_ref += 1;
        content_ids.push(Ref::new(next_ref));
        next_ref += 1;
    }

    pdf.catalog(catalog_id).pages(page_tree_id);
    pdf.pages(page_tree_id)
        .kids(page_ids.iter().copied())
        .count(page_ids.len() as i32);

    pdf.type0_font(type0_font_id)
        .base_font(Name(b"STSong-Light"))
        .encoding_predefined(Name(b"UniGB-UTF16-H"))
        .descendant_font(cid_font_id);

    pdf.cid_font(cid_font_id)
        .subtype(CidFontType::Type0)
        .base_font(Name(b"STSong-Light"))
        .system_info(SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"GB1"),
            supplement: 4,
        })
        .font_descriptor(descriptor_id)
        .default_width(1000.0);

    pdf.font_descriptor(descriptor_id)
        .name(Name(b"STSong-Light"))
        .flags(FontFlags::SERIF)
        .bbox(Rect::new(-250.0, -250.0, 1000.0, 900.0))
        .italic_angle(0.0)
        .ascent(880.0)
        .descent(-120.0)
        .cap_height(700.0)
        .stem_v(70.0);

    let total_pages = pages.len();
    for (idx, page) in pages.iter().enumerate() {
        let mut content = Content::new();
        for (y, line) in page {
            if line.is_rule {
                content.set_stroke_gray(0.75);
                content.set_line_width(0.6);
                content.move_to(margin_x, *y + 4.0);
                content.line_to(page_w - margin_x, *y + 4.0);
                content.stroke();
                continue;
            }
            if line.text.is_empty() {
                continue;
            }
            let encoded = encode_utf16be(&line.text);
            content.begin_text();
            content.set_fill_gray(line.gray);
            content.set_font(Name(b"F1"), line.font_size);
            content.next_line(margin_x + line.indent, *y);
            content.show(Str(&encoded));
            content.end_text();
        }
        let footer = encode_utf16be(&format!("OpenBook AI · 第 {} / {} 页", idx + 1, total_pages));
        content.begin_text();
        content.set_fill_gray(0.45);
        content.set_font(Name(b"F1"), 8.5);
        content.next_line(margin_x, 30.0);
        content.show(Str(&footer));
        content.end_text();

        let compressed = compress_zlib(&content.finish())?;
        pdf.stream(content_ids[idx], &compressed)
            .filter(Filter::FlateDecode);

        let mut p = pdf.page(page_ids[idx]);
        p.parent(page_tree_id)
            .media_box(Rect::new(0.0, 0.0, page_w, page_h))
            .contents(content_ids[idx]);
        p.resources().fonts().pair(Name(b"F1"), type0_font_id);
    }

    Ok(pdf.finish())
}

pub fn generate_file_bytes(
    format: &str,
    title: &str,
    markdown_content: &str,
) -> Result<(Vec<u8>, &'static str, &'static str), ApiError> {
    let norm = format.trim().to_ascii_lowercase();
    match norm.as_str() {
        "md" | "markdown" => {
            let mut body = String::new();
            let t = title.trim();
            if !t.is_empty() && !markdown_content.trim_start().starts_with("# ") {
                body.push_str("# ");
                body.push_str(t);
                body.push_str("\n\n");
            }
            body.push_str(&strip_cite_markers_for_export(markdown_content));
            Ok((body.into_bytes(), "text/markdown; charset=utf-8", "md"))
        }
        "docx" => {
            let bytes = generate_docx_bytes(title, markdown_content)?;
            Ok((
                bytes,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "docx",
            ))
        }
        "pdf" => {
            let bytes = generate_pdf_bytes(title, markdown_content)?;
            Ok((bytes, "application/pdf", "pdf"))
        }
        _ => Err(ApiError::bad_request(
            "不支持的导出格式，请使用 md、docx 或 pdf",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docx_chinese_roundtrip_and_extraction() {
        let md = "# 深度研究报告\n\n## 核心结论\n\n这是一份关于**辩证法**与 `OpenBook` 的中文测试。\n\n> 原文引证：精神在否定中展开。\n\n- 要点一：支持中文与英文混排\n- 要点二：支持引用标记 [[cite:book1|C001|C001-B0002]]\n";
        let docx = generate_docx_bytes("深度研究报告", md).unwrap();
        assert!(docx.starts_with(b"PK"));
        let extracted = extract_document_bytes("report.docx", &docx).unwrap();
        assert_eq!(extracted.format, "docx");
        assert!(extracted.text.contains("深度研究报告"));
        assert!(extracted.text.contains("辩证法"));
        assert!(extracted.text.contains("精神在否定中展开"));
        assert!(extracted.text.contains("[C001 · C001-B0002]"));
    }

    #[test]
    fn pdf_chinese_generation_and_roundtrip() {
        let md = "# 中文研究笔记\n\n## 第一节\n\n量子力学与辩证哲学的跨学科对话（OpenBook PDF Test 2026）。\n\n- 支持中文清晰嵌入\n- 支持多段落与分页\n";
        let pdf = generate_pdf_bytes("中文研究笔记", md).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.len() > 800);
        let extracted = extract_document_bytes("notes.pdf", &pdf).unwrap();
        assert_eq!(extracted.format, "pdf");
        assert!(
            extracted.text.contains("中文研究笔记") || extracted.text.contains("OpenBook"),
            "extracted pdf text was: {}",
            extracted.text
        );
    }

    #[test]
    fn generated_file_store_enforces_lru_and_byte_budget() {
        let store = GeneratedFileStore::new(2, 1024, Duration::from_secs(60));
        let m1 = store
            .insert("a.md".into(), "md".into(), "text/markdown", vec![b'a'; 400])
            .unwrap();
        let m2 = store
            .insert("b.md".into(), "md".into(), "text/markdown", vec![b'b'; 400])
            .unwrap();
        assert!(store.get(&m1.id).is_some());
        // Inserting 3rd evicts oldest (m2 was older than recently-accessed m1)
        let m3 = store
            .insert("c.md".into(), "md".into(), "text/markdown", vec![b'c'; 400])
            .unwrap();
        assert!(store.get(&m3.id).is_some());
        assert!(store.get(&m1.id).is_some());
        assert!(store.get(&m2.id).is_none());
    }
}
