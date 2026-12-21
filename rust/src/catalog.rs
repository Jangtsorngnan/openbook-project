use crate::store::{
    ApiError, atomic_write_json, is_symlink, load_json_typed, project_info,
};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::Path;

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

pub fn save_local_book_tags(folder: &Path, tags: &[String]) -> Result<Vec<String>, ApiError> {
    let normalized = validate_and_normalize_tags(tags)?;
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
    map.insert(
        "tags".to_string(),
        Value::Array(normalized.iter().cloned().map(Value::String).collect()),
    );
    atomic_write_json(&info_path, &map)
        .map_err(|e| ApiError::internal(format!("保存标签失败：{}", e)))?;
    Ok(normalized)
}

pub fn save_site_book_tags(folder: &Path, tags: &[String]) -> Result<Vec<String>, ApiError> {
    let normalized = validate_and_normalize_tags(tags)?;
    let book_json = folder.join("book.json");
    if !book_json.is_file() || is_symlink(&book_json) {
        return Err(ApiError::not_found("未找到书籍"));
    }
    let mut map = load_json_typed::<Map<String, Value>>(&book_json)
        .map_err(|_| ApiError::internal("书籍元数据读取失败"))?;
    map.insert(
        "tags".to_string(),
        Value::Array(normalized.iter().cloned().map(Value::String).collect()),
    );
    atomic_write_json(&book_json, &map)
        .map_err(|e| ApiError::internal(format!("保存标签失败：{}", e)))?;
    Ok(normalized)
}
