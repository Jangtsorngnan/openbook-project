//! Private app sandbox for experiments; native caller owns the root.
use crate::{AppConfig,AppState};
use std::{fs,io,path::{Path,PathBuf},sync::Arc};
fn invalid(s: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidInput, s) }
fn checked_dir(root: &Path, name: &str, create: bool) -> io::Result<PathBuf> {
    let p = root.join(name);
    if create && !p.exists() { fs::create_dir(&p)?; }
    let m = fs::symlink_metadata(&p)?;
    if m.file_type().is_symlink() || !m.is_dir() || p.canonicalize()? != p {
        return Err(invalid("unsafe sandbox child"))
    }
    Ok(p)
}
// POC only: no external mounts. The native caller owns the private root.
fn check_tree(dir: &Path) -> io::Result<()> {
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(path) = dirs.pop() {
        for e in fs::read_dir(path)? {
            let e = e?; let t = e.file_type()?;
            if t.is_symlink() || (!t.is_file() && !t.is_dir()) { return Err(invalid("unsafe sandbox entry")) }
            if t.is_dir() { dirs.push(e.path()); }
        }
    }
    Ok(())
}
pub(crate) fn make_state(root: &Path) -> io::Result<Arc<AppState>> {
    let root = root.canonicalize()?;
    if !root.is_dir() { return Err(invalid("invalid sandbox")) }
    let web = checked_dir(&root, "web", false)?;
    let workspace = checked_dir(&root, "books", true)?;
    let data = checked_dir(&root, "data", true)?;
    let site = checked_dir(&root, "site", true)?;
    for dir in [&web, &workspace, &data, &site] { check_tree(dir)?; }
    if !web.join("index.html").is_file() { return Err(invalid("bundled index.html missing")) }
    let mut state = AppState::from_config(AppConfig { app_root: root, web_dir: web, data_dir: data, books_dir: site, workspace: Some(workspace), direct: false, embedder: None, vector_readonly: true });
    let s = Arc::get_mut(&mut state).expect("new state");
    s.ai_enabled = false; s.ai_private_local_mode = false;
    // No library mutation/recovery or external download in this read-only PoC.
    Ok(state)
}

/// Only an independently consent-gated native catalog mode may initialize managed copies.
pub(crate) fn make_catalog_state(root: &Path) -> io::Result<Arc<AppState>> {
    let mut state = make_state(root)?;
    let state_mut = Arc::get_mut(&mut state).expect("new state");
    let library = crate::library::Library::new(&state_mut.data_dir);
    library.recover().map_err(|_| invalid("private catalog recovery failed"))?;
    state_mut.library = Some(library);
    state_mut.context_only = true;
    state_mut.ai_enabled = true;
    Ok(state)
}

const WEB: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/mobile_web.rs"));

pub(crate) fn install_web(root: &Path) -> io::Result<()> {
    let web = checked_dir(&root.canonicalize()?, "web", true)?;
    check_tree(&web)?;
    for &(name, bytes) in WEB {
        let file = web.join(name);
        if fs::read(&file).as_deref().ok() != Some(bytes) {
            crate::store::atomic_write_bytes(&file, bytes)?;
        }
    }
    Ok(())
}

#[test]
fn bundled_ui_repairs_stale_assets_without_replacing_books() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    install_web(root).unwrap();
    make_catalog_state(root).unwrap();
    fs::write(root.join("books/keep"), b"user").unwrap();
    fs::write(root.join("web/index.html"), b"old").unwrap();
    install_web(root).unwrap();
    assert_eq!(fs::read(root.join("web/index.html")).unwrap(), include_bytes!("../web/index.html"));
    assert_eq!(fs::read(root.join("books/keep")).unwrap(), b"user");
}
