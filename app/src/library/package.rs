//! Import one user-selected OpenBook ZIP into a new local workspace folder.
//! No archive names or caller-controlled paths are used as library identities.
use super::{
    protocol::{Manifest, ManifestFile, digest, safe_path},
    validate_book,
};
use crate::store::{
    OFFLINE_MAX_BOOK, OFFLINE_MAX_FILE, OFFLINE_MAX_FILES, chapter_paths, direct_id, local_summary,
};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::Path,
};
use zip::ZipArchive;

pub(crate) fn import(root: &Path, file: &fs::File) -> Result<(), &'static str> {
    let bad = "请选择一本标准 OpenBook 书籍包";
    let io = "无法写入本机书库";
    let limit = "文件过大或数量超限";
    let mismatch = "书籍清单与文件不符";
    let mut zip = ZipArchive::new(file).map_err(|_| bad)?;
    if zip.len() > OFFLINE_MAX_FILES + 1 {
        return Err(limit);
    }
    let mut manifests = zip
        .file_names()
        .filter_map(|name| name.strip_suffix("数据/项目.json"));
    let prefix = manifests.next().ok_or(bad)?.to_owned();
    if manifests.next().is_some() || !prefix.is_empty() && !prefix.ends_with('/') {
        return Err(bad);
    }
    drop(manifests);
    let tmp = tempfile::tempdir_in(root.join("transfer")).map_err(|_| io)?;
    let dir = tmp.path();
    let mut total = 0;
    let mut manifest = None;
    let mut files = BTreeMap::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|_| bad)?;
        let name = entry.name();
        if !safe_path(name.trim_end_matches('/'))
            || entry.enclosed_name().is_none()
            || entry.is_symlink()
        {
            return Err(bad);
        }
        if entry.is_dir() {
            continue;
        }
        let path = name.strip_prefix(&prefix).ok_or(bad)?.to_owned();
        if path != "manifest.json" && !path.starts_with("数据/") {
            return Err(bad);
        }
        let size = entry.size();
        if size > OFFLINE_MAX_FILE || total + size > OFFLINE_MAX_BOOK {
            return Err(limit);
        }
        if path == "manifest.json" && (manifest.is_some() || size > 1024 * 1024) {
            return Err(bad);
        }
        let mut bytes = Vec::new();
        (&mut entry)
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| bad)?;
        if bytes.len() as u64 != size {
            return Err(bad);
        }
        if path == "manifest.json" {
            manifest = Some(serde_json::from_slice::<Manifest>(&bytes).map_err(|_| mismatch)?);
            continue;
        }
        total += size;
        let dest = dir.join(&path);
        fs::create_dir_all(dest.parent().ok_or(bad)?).map_err(|_| io)?;
        let mut output = fs::File::create_new(&dest).map_err(|_| bad)?;
        output.write_all(&bytes).map_err(|_| io)?;
        files.insert(
            path.clone(),
            ManifestFile {
                path,
                bytes: size,
                sha256: digest(&bytes),
            },
        );
    }
    let identity = digest(&serde_json::to_vec(&files).map_err(|_| bad)?);
    let manifest = if let Some(m) = manifest {
        if files.len() != m.files.len()
            || m.files.iter().any(|f| {
                files
                    .get(&f.path)
                    .is_none_or(|g| g.bytes != f.bytes || g.sha256 != f.sha256)
            })
        {
            return Err(mismatch);
        }
        m
    } else {
        let summary = local_summary(dir, None, false)
            .map_err(|_| bad)?
            .ok_or(bad)?;
        let chapters: Vec<_> = chapter_paths(dir)
            .iter()
            .filter_map(|p| p.file_stem()?.to_str().map(str::to_owned))
            .collect();
        Manifest {
            schema: 1,
            id: identity.clone(),
            edition: summary.edition,
            chapters,
            bytes: total,
            files: files.into_values().collect(),
        }
    };
    manifest.validate_files().map_err(|_| bad)?;
    validate_book(dir, &manifest).map_err(|_| bad)?;
    let books = root.join("books");
    let destination = books.join(format!("import-{identity}"));
    // reader_id, when supplied, also participates in the reader's draft keys.
    let key = if crate::store::project_info(dir)
        .get("reader_id")
        .and_then(|v| v.as_str())
        .is_some_and(|id| crate::store::re_local_key().is_match(id))
    {
        direct_id(dir)
    } else {
        direct_id(&destination)
    };
    for item in fs::read_dir(&books).map_err(|_| io)? {
        let p = item.map_err(|_| io)?.path();
        if p == destination || direct_id(&p) == key {
            return Err("此书或同标识书籍已存在，原件已保留");
        }
    }
    fs::rename(dir, destination).map_err(|_| io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Seek;
    use zip::write::SimpleFileOptions;

    fn archive(extra: Option<(&str, &str)>) -> fs::File {
        let mut out = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for (name,bytes) in [
            ("数据/项目.json",r#"{"title":"Imported","edition":"V1","reader_id":"b000000000001","source_language":"en"}"#),
            ("数据/原文/C001.json",r#"[{"id":"C001-B0001","kind":"paragraph","text":"Original"}]"#),
            ("数据/译文/zh/V1/C001.json",r#"{"C001-B0001":"译文"}"#),
        ].into_iter().chain(extra){
            out.start_file(format!("book/{name}"),SimpleFileOptions::default()).unwrap();
            out.write_all(bytes.as_bytes()).unwrap();
        }
        let mut f = out.finish().unwrap();
        f.rewind().unwrap();
        f
    }

    #[test]
    fn mobile_import_is_atomic_and_cannot_replace_a_draft_identity() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for sub in ["transfer", "books"] {
            fs::create_dir(root.join(sub)).unwrap();
        }
        for invalid in [
            ("数据/../escape", "bad"),
            ("manifest.json", "{}"),
            ("数据/原文/C002.json", "[null]"),
        ] {
            assert!(import(root, &archive(Some(invalid))).is_err());
            assert_eq!(fs::read_dir(root.join("books")).unwrap().count(), 0);
        }
        import(root, &archive(None)).unwrap();
        assert!(import(root, &archive(None)).is_err());
        assert!(import(root, &archive(Some(("数据/资源/note.txt", "changed")))).is_err());
        assert_eq!(fs::read_dir(root.join("books")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root.join("transfer")).unwrap().count(), 0);
    }
}
