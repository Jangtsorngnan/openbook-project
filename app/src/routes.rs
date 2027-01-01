use crate::AppState;
use crate::auth::{LoginError, REMEMBER_TTL_SECS, SESSION_COOKIE, SESSION_TTL_SECS};
use crate::catalog::{ExactSearchField, ExactSearchResponse};
use crate::vector::VectorSearchResponse;
use crate::chapter::{
    EditPayload, chapter_revision, plan_contribution, validate_single_edit,
};
use crate::store::{
    ApiError, BookMeta, BookSummary, atomic_write_json, build_chapter_response,
    build_offline_manifest, canonical_inside, cover_file, direct_folders, direct_id, is_symlink,
    load_chapter_blocks, load_json_typed, load_site_book_stored, local_meta, local_summary, local_search_summary,
    re_image_name, re_local_key, re_site_key, site_meta_from_stored, site_summary_from_stored, site_search_summary_from_stored,
    public_summary_value, public_meta_value,
};
use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rand::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub const SANDBOX_SVG_CSP: &str =
    "sandbox; default-src 'none'; style-src 'unsafe-inline'";

pub fn api_error_response(err: ApiError) -> Response {
    (err.status, Json(json!({ "detail": err.detail }))).into_response()
}

pub fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("txt") => "text/plain; charset=utf-8",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn serve_file(path: &Path, custom_csp: Option<&'static str>) -> Response {
    let Ok(file) = fs::File::open(path) else {
        return api_error_response(ApiError::not_found("文件不存在"));
    };
    let Ok(meta) = file.metadata() else {
        return api_error_response(ApiError::not_found("文件不存在"));
    };
    if !meta.is_file() {
        return api_error_response(ApiError::not_found("文件不存在"));
    }
    let len = meta.len();
    let async_file = tokio::fs::File::from_std(file);
    let stream = futures_util::stream::unfold(Some((async_file,len)), |state| async move {
        use tokio::io::AsyncReadExt;
        let (mut f, remaining) = state?;
        if remaining == 0 { return None; }
        let mut buf = vec![0u8; remaining.min(64 * 1024) as usize];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<bytes::Bytes, std::io::Error>(bytes::Bytes::from(buf)),
                    Some((f, remaining - n as u64)),
                ))
            }
            Err(e) => Some((Err(e), None)),
        }
    });
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static(mime_for_path(path)),
        )
        .header(header::CONTENT_LENGTH, HeaderValue::from(len))
        .body(axum::body::Body::from_stream(stream))
        .unwrap_or_else(|_| api_error_response(ApiError::internal("构建响应失败")));
    if let Some(csp) = custom_csp {
        resp.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(csp),
        );
    }
    resp
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6
                    .to_ipv4_mapped()
                    .map(|v4| v4.is_loopback())
                    .unwrap_or(false)
        }
    }
}

fn host_header_hostname(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::HOST)?.to_str().ok()?.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        let host = rest.split(']').next()?;
        Some(host.to_ascii_lowercase())
    } else {
        let host = raw.split(':').next()?;
        Some(host.to_ascii_lowercase())
    }
}

pub fn is_local_request(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    state.workspace.is_some() && !state.direct && is_personal_request(peer, headers)
}

pub fn is_personal_request(peer: SocketAddr, headers: &HeaderMap) -> bool {
    if !is_loopback_ip(peer.ip()) {
        return false;
    }
    let host_ok = matches!(
        host_header_hostname(headers).as_deref(),
        Some("127.0.0.1") | Some("localhost") | Some("::1")
    );
    if !host_ok {
        return false;
    }
    let sfs_ok = match headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        None | Some("none") | Some("same-origin") => true,
        _ => false,
    };
    if !sfs_ok {
        return false;
    }
    let forwarded = headers.contains_key("forwarded")
        || headers.contains_key("x-forwarded-for")
        || headers.contains_key("x-forwarded-host")
        || headers.contains_key("x-forwarded-proto")
        || headers.contains_key("x-real-ip");
    !forwarded
}

/// Direct sharing is an explicit LAN-only read surface. Unlike the personal
/// path, a private listener may serve peers from the same conservative /24,
/// but never loopback proxies, public peers, or forwarded browser requests.
pub(crate) fn is_shared_library_request(addr: SocketAddr, peer: SocketAddr, headers: &HeaderMap, https: bool) -> bool {
    let (IpAddr::V4(local), IpAddr::V4(remote)) = (addr.ip(), peer.ip()) else {
        return false;
    };
    if !local.is_private() || !remote.is_private()
        || local.octets()[..3] != remote.octets()[..3] {
        return false;
    }
    let authority = addr.to_string();
    let bare = local.to_string();
    let (scheme, default_port) = if https { ("https", 443) } else { ("http", 80) };
    let host_ok = headers.get(header::HOST).and_then(|v| v.to_str().ok())
        .is_some_and(|host| host == authority || (addr.port() == default_port && host == bare));
    if !host_ok { return false; }
    if headers.keys().any(|key| {
        let name = key.as_str();
        name == "forwarded" || name.starts_with("x-forwarded-") || name == "x-real-ip"
    }) {
        return false;
    }
    match headers.get("sec-fetch-site") {
        None => (),
        Some(v) if matches!(v.to_str(), Ok("none" | "same-origin")) => (),
        _ => return false,
    }
    let origin_ok = headers.get(header::ORIGIN).is_none_or(|v| {
        v.to_str().is_ok_and(|origin|
            origin == format!("{scheme}://{authority}")
                || (addr.port() == default_port && origin == format!("{scheme}://{bare}")))
    });
    origin_ok
}

fn direct_access_allowed(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    match state.shared_library_addr {
        Some(addr) => is_shared_library_request(addr, peer, headers, state.shared_library_https),
        None => is_personal_request(peer, headers),
    }
}

fn cookie_header_str(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::COOKIE).and_then(|v| v.to_str().ok())
}

pub(crate) fn is_admin_req(state: &AppState, headers: &HeaderMap) -> bool {
    state.shared_library_addr.is_none() && state.auth.is_admin(cookie_header_str(headers))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Read,
    Edit,
    Publish,
}

fn check_permission(admin: bool, action: Action, public: bool) -> Result<(), ApiError> {
    if admin {
        return Ok(());
    }
    match action {
        Action::Read if public => Ok(()),
        Action::Read => Err(ApiError::not_found("未找到书籍")),
        Action::Edit | Action::Publish => Err(ApiError::forbidden("请先登录管理员")),
    }
}

pub fn resolve_book(
    state: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    key: &str,
    edition: Option<&str>,
    action: Action,
) -> Result<(PathBuf, BookMeta), ApiError> {
    let admin = is_admin_req(state, headers);
    let local_req = is_local_request(state, peer, headers);

    if crate::library::Library::is_copy_key(key) && !state.direct {
        let library = state.library.as_ref().filter(|_| is_personal_request(peer, headers))
            .ok_or_else(|| ApiError::not_found("未找到书籍"))?;
        if action != Action::Read {
            return Err(ApiError::forbidden("下载的书籍只在浏览器保存个人修改"));
        }
        return library.book(state, key, edition);
    }

    if state.direct && !direct_access_allowed(state, peer, headers) {
        return Err(ApiError::not_found("未找到书籍"));
    }
    if state.shared_library_addr.is_some() && action != Action::Read {
        return Err(ApiError::forbidden("局域网共享书库只读"));
    }
    if state.direct || (local_req && re_local_key().is_match(key)) {
        let root = if state.direct {
            Some(state.books_dir.as_path())
        } else {
            state.workspace.as_deref()
        };
        if let Some(root_dir) = root {
            if let Some(folder) = direct_folders(root_dir, &state.app_root)
                .into_iter()
                .find(|f| direct_id(f) == key)
            {
                if !state.direct && action != Action::Read {
                    return Err(ApiError::forbidden("本机稿只在浏览器保存修改"));
                }
                let meta = local_meta(&folder, edition, state.direct, &state.toc_cache)?;
                if state.direct {
                    check_permission(admin, action, meta.public)?;
                }
                return Ok((folder, meta));
            }
        }
        if state.direct {
            return Err(ApiError::not_found("未找到书籍"));
        }
    }

    if !re_site_key().is_match(key) {
        return Err(ApiError::not_found("未找到书籍"));
    }
    let folder = state.books_dir.join(key);
    let Some(canon_folder) = canonical_inside(&folder, &state.books_dir) else {
        return Err(ApiError::not_found("未找到书籍"));
    };
    let stored = load_site_book_stored(&canon_folder)?;
    let mut meta = site_meta_from_stored(&canon_folder, &stored);
    check_permission(admin, action, meta.public)?;
    if let (Action::Read, Some(requested)) = (action, edition) {
        if !meta.editions.iter().any(|ed| ed == requested) {
            return Err(ApiError::not_found("此译本未上架"));
        }
        if meta.edition != requested {
            meta.edition = requested.to_owned();
            meta.bibliography = crate::store::bibliographic_fields(&stored.extra, requested);
        }
    }
    Ok((canon_folder, meta))
}

fn collect_visible_books(
    state: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    exact_search: bool,
) -> (bool, Vec<(PathBuf, BookSummary)>) {
    let admin = is_admin_req(state, headers);
    let local_req = is_local_request(state, peer, headers);
    let mut items = Vec::new();

    if let Some(library) = state.library.as_ref().filter(|_| is_personal_request(peer, headers)) {
        items.extend(library.summaries());
    }

    if state.direct && !direct_access_allowed(state, peer, headers) { return (admin, items); }
    if state.direct || local_req {
        let root = if state.direct {
            Some(state.books_dir.as_path())
        } else {
            state.workspace.as_deref()
        };
        if let Some(root_dir) = root {
            for folder in direct_folders(root_dir, &state.app_root) {
                let summary = if exact_search {
                    local_search_summary(&folder, None, state.direct)
                } else {
                    local_summary(&folder, None, state.direct)
                };
                if let Ok(Some(sum)) = summary { items.push((folder, sum)); }
            }
        }
        if state.direct {
            return (admin, items);
        }
    }

    if let Ok(entries) = fs::read_dir(&state.books_dir) {
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && !is_symlink(p)
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .map(|n| !n.starts_with('.'))
                        .unwrap_or(false)
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            if let Ok(stored) = load_site_book_stored(&dir) {
                if admin || stored.public {
                    let sum = if exact_search { site_search_summary_from_stored(&dir, &stored) }
                        else { site_summary_from_stored(&dir, &stored) };
                    items.push((dir, sum));
                }
            }
        }
    }

    (admin, items)
}

// ---------- Static Routes ----------

pub async fn get_home(State(state): State<Arc<AppState>>) -> Response {
    get_public_reader(State(state)).await
}

/// Same reader shell, with external connections limited to registered public origins.
pub async fn get_public_reader(State(state): State<Arc<AppState>>) -> Response {
    // Arbitrary public HTTPS subscription URLs are fetched only by the browser,
    // credential-free; script execution remains same-origin.
    let csp = format!("{}; connect-src 'self' https:; img-src 'self' blob:", crate::DEFAULT_CSP);
    let Ok(header) = HeaderValue::from_str(&csp) else {
        return api_error_response(ApiError::internal("公开书库来源配置无效"));
    };
    let mut response = serve_file(&state.web_dir.join("index.html"), None);
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, header);
    response
}

pub async fn get_public_sources(State(state): State<Arc<AppState>>) -> Response {
    crate::library::public_directory(&state.data_dir, state.library.as_ref()).await
}

pub async fn get_offline_worker(State(state): State<Arc<AppState>>) -> Response {
    serve_file(&state.web_dir.join("offline-worker.js"), None)
}

pub async fn get_web_asset(
    State(state): State<Arc<AppState>>,
    AxumPath(rel): AxumPath<String>,
) -> Response {
    if rel.is_empty() || rel.contains('\0') || rel.contains('\\') {
        return api_error_response(ApiError::not_found("资源不存在"));
    }
    let rel_path = Path::new(&rel);
    for comp in rel_path.components() {
        if !matches!(comp, Component::Normal(_)) {
            return api_error_response(ApiError::not_found("资源不存在"));
        }
    }
    let target = state.web_dir.join(rel_path);
    let Some(canon) = canonical_inside(&target, &state.web_dir) else {
        return api_error_response(ApiError::not_found("资源不存在"));
    };
    if !canon.is_file() {
        return api_error_response(ApiError::not_found("资源不存在"));
    }
    serve_file(&canon, None)
}

// ---------- Auth Routes ----------

#[derive(Deserialize)]
pub struct LoginRequest {
    pub password: String,
    #[serde(default)]
    pub remember: bool,
}

pub async fn post_login(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Response {
    if body.password.chars().count() > 200 {
        return api_error_response(ApiError::bad_request("密码长度超限"));
    }
    match state.auth.login_with_preference(peer.ip(), body.password, body.remember).await {
        Ok(token) => {
            let is_https = headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .map(|v| v.eq_ignore_ascii_case("https"))
                .unwrap_or(false);
            let mut cookie = format!(
                "{}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
                SESSION_COOKIE, token, if body.remember { REMEMBER_TTL_SECS } else { SESSION_TTL_SECS }
            );
            if is_https {
                cookie.push_str("; Secure");
            }
            let mut resp = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
            if let Ok(hv) = HeaderValue::from_str(&cookie) {
                resp.headers_mut().insert(header::SET_COOKIE, hv);
            }
            resp
        }
        Err(LoginError::NotConfigured) => {
            api_error_response(ApiError::forbidden("请先在服务器设置管理员密码"))
        }
        Err(LoginError::RateLimited) => {
            api_error_response(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "请稍后再试"))
        }
        Err(LoginError::InvalidPassword) => {
            api_error_response(ApiError::new(StatusCode::UNAUTHORIZED, "密码不正确"))
        }
        Err(LoginError::Internal(msg)) => api_error_response(ApiError::internal(msg)),
    }
}

pub async fn post_logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if state.auth.logout(cookie_header_str(&headers)).is_err() {
        return api_error_response(ApiError::internal("无法撤销设备登录，请稍后重试"));
    }
    let mut resp = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    let clear = format!(
        "{}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        SESSION_COOKIE
    );
    if let Ok(hv) = HeaderValue::from_str(&clear) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

// ---------- Books & Reader Routes ----------

// A readable empty directory is a valid public catalog, but an unavailable
// shared root must be distinguishable from it so clients can try another source.
fn check_shared_library_root(root: &Path) -> Result<(), ApiError> {
    fs::read_dir(root)
        .map(|_| ())
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "共享书库目录暂不可用"))
}

pub async fn get_books(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let personal_local = is_personal_request(peer, &headers);
    let personal = state.library.is_some() && personal_local;
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _downloads = st.library.as_ref().and_then(|library| library.files.read().ok());
        if st.shared_library_addr.is_some() && direct_access_allowed(&st, peer, &headers) {
            check_shared_library_root(&st.books_dir)?;
        }
        let (admin, items) = collect_visible_books(&st, peer, &headers, false);
        let source_names = if personal {
            st.library.as_ref().map(|library| library.copy_sources()).unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let books: Vec<Value> = items.iter().map(|(_, summary)| {
            let mut book = public_summary_value(summary);
            if let Some(name) = source_names.get(&summary.id) {
                book["library_source"] = json!(name);
            }
            book
        }).collect();
        Ok::<_, ApiError>((admin, books))
    }).await;
    match res {
        Ok(Ok((admin, books))) => {
            (
                StatusCode::OK,
                Json(json!({
                    "admin": admin,
                    "review_available": crate::review::enabled(&state),
                    "direct_view": state.direct,
                    "shared_library": state.shared_library_addr.is_some(),
                    "ai_available": state.ai_enabled && state.shared_library_addr.is_none(),
                    "library_downloads": personal,
                    "personal_local": personal_local,
                    "books": books
                })),
            )
                .into_response()
        }
        Ok(Err(error)) => api_error_response(error),
        Err(_) => api_error_response(ApiError::internal("读取书架失败")),
    }
}

#[derive(Deserialize)]
pub struct EditionQuery {
    pub edition: Option<String>,
}

pub async fn get_book(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(key): AxumPath<String>,
    Query(query): Query<EditionQuery>,
) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _downloads = st.library.as_ref().and_then(|library| library.files.read().ok());
        resolve_book(&st, peer, &headers, &key, query.edition.as_deref(), Action::Read)
    })
    .await;
    match res {
        Ok(Ok((_, meta))) => (StatusCode::OK, Json(public_meta_value(&meta))).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("读取书籍信息失败")),
    }
}

pub async fn get_chapter(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((key, cid)): AxumPath<(String, String)>,
    Query(query): Query<EditionQuery>,
) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _downloads = st.library.as_ref().and_then(|library| library.files.read().ok());
        let (folder, meta) =
            resolve_book(&st, peer, &headers, &key, query.edition.as_deref(), Action::Read)?;
        build_chapter_response(&folder, &meta, &cid, st.direct, &st.image_registry)
    })
    .await;
    match res {
        Ok(Ok((rows, revision))) => {
            let mut resp = (StatusCode::OK, Json(rows)).into_response();
            if let Ok(hv) = HeaderValue::from_str(&revision) {
                resp.headers_mut().insert("x-chapter-revision", hv);
            }
            resp
        }
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("读取章节失败")),
    }
}

pub async fn get_cover(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(key): AxumPath<String>,
    Query(query): Query<EditionQuery>,
) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _downloads = st.library.as_ref().and_then(|library| library.files.read().ok());
        let (folder, _) = resolve_book(&st, peer, &headers, &key, query.edition.as_deref(), Action::Read)?;
        let path = cover_file(&folder).ok_or_else(|| ApiError::not_found("无封面"))?;
        Ok(serve_file(&path, Some(SANDBOX_SVG_CSP)))
    })
    .await;
    match res {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("读取封面失败")),
    }
}

pub async fn get_image(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((key, name)): AxumPath<(String, String)>,
    Query(query): Query<EditionQuery>,
) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _downloads = st.library.as_ref().and_then(|library| library.files.read().ok());
        let (folder, meta) = resolve_book(&st, peer, &headers, &key, query.edition.as_deref(), Action::Read)?;
        if st.direct || meta.local {
            let path = st
                .image_registry
                .read()
                .ok()
                .and_then(|g| g.get(&(folder.clone(), name.clone())).cloned())
                .ok_or_else(|| ApiError::not_found("图片不存在"))?;
            let res_root = folder.join("数据").join("资源");
            let canon =
                canonical_inside(&path, &res_root).ok_or_else(|| ApiError::not_found("图片不存在"))?;
            if !canon.is_file() {
                return Err(ApiError::not_found("图片不存在"));
            }
            return Ok(serve_file(&canon, None));
        }
        if !re_image_name().is_match(&name) {
            return Err(ApiError::not_found("图片不存在"));
        }
        let res_root = folder.join("数据").join("资源");
        let file = res_root.join(&name);
        let canon =
            canonical_inside(&file, &res_root).ok_or_else(|| ApiError::not_found("图片不存在"))?;
        if !canon.is_file() {
            return Err(ApiError::not_found("图片不存在"));
        }
        Ok(serve_file(&canon, None))
    })
    .await;
    match res {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("读取图片失败")),
    }
}

pub async fn get_offline_book(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(key): AxumPath<String>,
) -> Response {
    if state.direct {
        return api_error_response(ApiError::not_found("直读模式不支持离线清单"));
    }
    let st = state.clone();
    // Match the legacy snapshot contract: serialize against mutations during hashing.
    let res = tokio::task::spawn_blocking(move || {
        let _guard = st.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (folder, meta) = resolve_book(&st, peer, &headers, &key, None, Action::Read)?;
        if !meta.public || meta.local || meta.id != key {
            return Err(ApiError::not_found("此书不可离线保存"));
        }
        build_offline_manifest(&folder, &meta, &st.image_registry)
    })
    .await;
    match res {
        Ok(Ok(manifest)) => (StatusCode::OK, Json(manifest)).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("生成离线清单失败")),
    }
}

// ---------- Admin & Edit Routes ----------

#[derive(Deserialize)]
pub struct VisibilityRequest {
    pub public: bool,
}

pub async fn put_visibility(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(key): AxumPath<String>,
    Json(body): Json<VisibilityRequest>,
) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _guard = st.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (folder, mut meta) = resolve_book(&st, peer, &headers, &key, None, Action::Publish)?;
        if st.direct || meta.local {
            return Err(ApiError::forbidden("只允许更改站内副本公开状态"));
        }
        let book_json = folder.join("book.json");
        let mut raw = load_json_typed::<serde_json::Map<String, Value>>(&book_json)
            .map_err(|_| ApiError::internal("读取站内书目失败"))?;
        raw.insert("public".to_string(), Value::Bool(body.public));
        atomic_write_json(&book_json, &raw)
            .map_err(|e| ApiError::internal(format!("保存公开状态失败：{}", e)))?;
        meta.public = body.public;
        Ok::<BookMeta, ApiError>(meta)
    })
    .await;
    match res {
        Ok(Ok(meta)) => (StatusCode::OK, Json(public_meta_value(&meta))).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("更新可见性失败")),
    }
}

pub async fn patch_chapter_edit(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((key, cid)): AxumPath<(String, String)>,
    Json(body): Json<EditPayload>,
) -> Response {
    if body.text.chars().count() > 100_000 {
        return api_error_response(ApiError::bad_request("段落内容过长"));
    }
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _guard = st.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (folder, meta) = resolve_book(&st, peer, &headers, &key, None, Action::Edit)?;
        if st.direct || meta.local {
            return Err(ApiError::forbidden("只允许编辑站内副本"));
        }
        let (rows, path, mut tr) =
            load_chapter_blocks(&folder, &meta, &cid, st.direct, &st.image_registry)?;
        let Some(row) = rows.iter().find(|r| r.id == body.id) else {
            return Err(ApiError::bad_request("段落不可编辑"));
        };
        if row.kind == "figure" || row.kind == "gap" {
            return Err(ApiError::bad_request("段落不可编辑"));
        }
        let current = tr.get(&body.id).map(|s| s.as_str()).unwrap_or("");
        if current != body.previous {
            return Err(ApiError::conflict("此段已有更新，请保留输入并刷新对照"));
        }
        if let Err(err) = validate_single_edit(row, &body.text) {
            return Err(ApiError::bad_request(err));
        }
        tr.insert(body.id, body.text);
        atomic_write_json(&path, &tr)
            .map_err(|e| ApiError::internal(format!("保存译文失败：{}", e)))?;
        Ok::<(), ApiError>(())
    })
    .await;
    match res {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("保存段落失败")),
    }
}

#[derive(Deserialize)]
pub struct ContributionApplyRequest {
    pub edition: String,
    pub selected: Vec<EditPayload>,
}

#[derive(Deserialize)]
pub struct ContributionUndoRequest {
    pub edition: String,
    pub transaction: String,
}

#[derive(Serialize, Deserialize)]
struct UndoJournal {
    book: String,
    chapter: String,
    edition: String,
    after: String,
    previous: BTreeMap<String, String>,
    #[serde(rename = "hadFile")]
    had_file: bool,
}

pub async fn patch_contributions_apply(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((key, cid)): AxumPath<(String, String)>,
    Json(body): Json<ContributionApplyRequest>,
) -> Response {
    if body.edition.is_empty()
        || body.edition.chars().count() > 120
        || body.selected.is_empty()
        || body.selected.len() > 50
    {
        return api_error_response(ApiError::bad_request("改稿请求参数无效"));
    }
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _guard = st.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (folder, meta) = resolve_book(&st, peer, &headers, &key, None, Action::Edit)?;
        if st.direct || meta.local {
            return Err(ApiError::forbidden("只允许在站内副本合入"));
        }
        if meta.edition != body.edition {
            return Err(ApiError::conflict("站内底本已变化，请重新预检"));
        }
        let (rows, path, translated) =
            load_chapter_blocks(&folder, &meta, &cid, st.direct, &st.image_registry)?;
        if is_symlink(&path) {
            return Err(ApiError::conflict("站内译文路径异常"));
        }
        let after = plan_contribution(&rows, &translated, &body.selected).map_err(|err| {
            if err.stale {
                ApiError::conflict(err.message)
            } else {
                ApiError::bad_request(err.message)
            }
        })?;

        let mut handle_bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut handle_bytes);
        let handle = hex::encode(handle_bytes);

        let journal = UndoJournal {
            book: key,
            chapter: cid,
            edition: body.edition,
            after: chapter_revision(&after),
            previous: translated,
            had_file: path.is_file(),
        };
        let journal_path = st
            .data_dir
            .join("contribution-undo")
            .join(format!("{}.json", handle));
        atomic_write_json(&journal_path, &journal)
            .map_err(|e| ApiError::internal(format!("写入撤销记录失败：{}", e)))?;
        atomic_write_json(&path, &after)
            .map_err(|e| ApiError::internal(format!("写入合入译文失败：{}", e)))?;
        Ok::<String, ApiError>(handle)
    })
    .await;

    match res {
        Ok(Ok(handle)) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "transaction": handle })),
        )
            .into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("合入改稿失败")),
    }
}

pub async fn patch_contributions_undo(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath((key, cid)): AxumPath<(String, String)>,
    Json(body): Json<ContributionUndoRequest>,
) -> Response {
    static RE_TXN: OnceLock<Regex> = OnceLock::new();
    let re_txn = RE_TXN.get_or_init(|| Regex::new(r"^[a-f0-9]{32}$").unwrap());
    if body.edition.is_empty() || body.edition.chars().count() > 120 || !re_txn.is_match(&body.transaction) {
        return api_error_response(ApiError::bad_request("撤销参数无效"));
    }
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _guard = st.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (folder, meta) = resolve_book(&st, peer, &headers, &key, None, Action::Edit)?;
        if st.direct || meta.local {
            return Err(ApiError::forbidden("只允许在站内副本合入"));
        }
        if meta.edition != body.edition {
            return Err(ApiError::conflict("站内底本已变化，请重新预检"));
        }
        let (_, path, translated) =
            load_chapter_blocks(&folder, &meta, &cid, st.direct, &st.image_registry)?;
        let journal_path = st
            .data_dir
            .join("contribution-undo")
            .join(format!("{}.json", body.transaction));
        if !journal_path.is_file() || is_symlink(&journal_path) {
            return Err(ApiError::not_found("找不到撤销记录"));
        }
        let undo = load_json_typed::<UndoJournal>(&journal_path)
            .map_err(|_| ApiError::not_found("撤销记录损坏"))?;
        if undo.book != key || undo.chapter != cid || undo.edition != body.edition {
            return Err(ApiError::not_found("撤销记录不属于本章"));
        }
        if chapter_revision(&translated) != undo.after {
            return Err(ApiError::conflict("本章在合入后又有修改，不能自动撤销"));
        }
        if undo.had_file {
            atomic_write_json(&path, &undo.previous)
                .map_err(|e| ApiError::internal(format!("恢复译文失败：{}", e)))?;
        } else if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| ApiError::internal(format!("恢复译文失败：{}", e)))?;
        }
        let _ = fs::remove_file(&journal_path);
        Ok::<(), ApiError>(())
    })
    .await;

    match res {
        Ok(Ok(())) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("撤销合入失败")),
    }
}

// ---------- Cross-Book Search Routes ----------

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
    pub mode: Option<String>,
    pub field: Option<String>,
    #[serde(default)]
    pub tags: String,
    pub shelf: Option<String>,
    pub limit: Option<usize>,
}

pub async fn get_search_status(State(state): State<Arc<AppState>>) -> Response {
    if state.shared_library_addr.is_some() {
        return (StatusCode::OK, Json(json!({
            "enabled": false, "ready": false, "indexing": false, "readonly": true
        }))).into_response();
    }
    let status = state.vector_engine.status();
    // Never return configuration, paths or provider error text to an anonymous caller.
    (StatusCode::OK, Json(json!({
        "enabled": state.vector_engine.enabled(),
        "ready": status.ready,
        "indexing": status.indexing,
        "readonly": status.readonly,
    }))).into_response()
}

pub async fn get_search(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Response {
    let mode = query
        .mode
        .as_deref()
        .unwrap_or("exact")
        .trim()
        .to_ascii_lowercase();
    if mode != "semantic" && mode != "exact" {
        return api_error_response(ApiError::bad_request(
            "不支持的搜索模式，请使用 semantic 或 exact",
        ));
    }
    if state.shared_library_addr.is_some() && mode == "semantic" {
        return api_error_response(ApiError::forbidden("局域网共享书库仅支持精确检索"));
    }
    if query.q.chars().count() > 500 {
        return api_error_response(ApiError::bad_request("搜索词过长"));
    }
    let exact_field = if mode == "exact" {
        match ExactSearchField::parse(query.field.as_deref()) {
            Ok(f) => Some(f),
            Err(e) => return api_error_response(e),
        }
    } else {
        None
    };

    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let (_, candidates) = collect_visible_books(&st, peer, &headers, exact_field.is_some());
        let tags: Vec<String> = query
            .tags
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let shelf = query
            .shelf
            .as_deref()
            .filter(|s| *s == "local" || *s == "site");
        if let Some(field) = exact_field {
            let exact = st.exact_search.search(
                &candidates,
                &query.q,
                field,
                &tags,
                shelf,
                query.limit,
            );
            Ok::<Value, ApiError>(serde_json::to_value::<ExactSearchResponse>(exact).unwrap())
        } else {
            // Defense in depth: semantic providers never receive workspace/direct
            // books or private site drafts, even when the request is from an admin.
            let content_only = query.field.as_deref()
                .is_some_and(|field| field.trim().eq_ignore_ascii_case("content"));
            let public_site = candidates.into_iter()
                .filter(|(_, book)| !st.direct && book.public && !book.local)
                .collect::<Vec<_>>();
            if st.vector_engine.enabled() {
                st.vector_engine.trigger_sync_all(public_site.clone());
            }
            let sem = st
                .vector_engine
                .search(&public_site, &query.q, &tags, shelf, query.limit, content_only)?;
            Ok::<Value, ApiError>(serde_json::to_value::<VectorSearchResponse>(sem).unwrap())
        }
    })
    .await;
    match res {
        Ok(Ok(val)) => (StatusCode::OK, Json(val)).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("搜索服务执行失败")),
    }
}

// ---------- BYOK AI Companion & NotebookLM Deep Research Routes ----------

fn rate_limit_client_ip(peer: SocketAddr, _headers: &HeaderMap) -> IpAddr {
    peer.ip()
}

// Local-model mode is only for administrators or an unproxied local browser.
// Never trust a caller-supplied forwarding header for this authorization.
fn ai_private_access_allowed(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    is_admin_req(state, headers)
        || (state.ai_private_local_mode && is_loopback_ip(peer.ip())
            && matches!(host_header_hostname(headers).as_deref(), Some("127.0.0.1") | Some("localhost") | Some("::1"))
            && !["forwarded", "x-forwarded-for", "x-forwarded-host", "cf-connecting-ip", "x-real-ip"].iter().any(|h| headers.contains_key(*h)))
}

fn ai_local_access_allowed(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    !crate::ai::allow_local_llm_env() || ai_private_access_allowed(state, peer, headers)
}

fn ai_permit(state: &AppState) -> Result<tokio::sync::OwnedSemaphorePermit, ApiError> {
    state.ai_inflight.clone().try_acquire_owned()
        .map_err(|_| ApiError::new(StatusCode::TOO_MANY_REQUESTS, "AI 请求过多，请稍后重试"))
}

pub async fn post_ai_test(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<crate::ai::AiTestRequest>,
) -> Response {
    if !ai_local_access_allowed(&state, peer, &headers) {
        return api_error_response(ApiError::forbidden("本地模型模式只允许管理员或本机直连"));
    }
    let permit = match ai_permit(&state) {
        Ok(p) => p,
        Err(e) => return api_error_response(e),
    };
    let ip = rate_limit_client_ip(peer, &headers);
    if let Err(e) = state
        .ai_rate_limiter
        .check_and_record(crate::ai::AiRateBucket::TestConn, ip)
    {
        return api_error_response(e);
    }
    let _permit = permit;
    match crate::ai::test_llm_connection(&req.llm).await {
        Ok(val) => (StatusCode::OK, Json(val)).into_response(),
        Err(e) => api_error_response(e),
    }
}

#[derive(Deserialize)]
pub struct AiExtractQuery {
    pub filename: Option<String>,
}

pub async fn post_ai_extract_file(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<AiExtractQuery>,
    body: axum::body::Bytes,
) -> Response {
    if !ai_private_access_allowed(&state, peer, &headers) {
        return api_error_response(ApiError::forbidden("文档解析与生成仅供管理员或显式本机独立部署使用"));
    }
    let permit = match ai_permit(&state) {
        Ok(p) => p,
        Err(e) => return api_error_response(e),
    };
    let ip = rate_limit_client_ip(peer, &headers);
    if let Err(e) = state
        .ai_rate_limiter
        .check_and_record(crate::ai::AiRateBucket::DocIo, ip)
    {
        return api_error_response(e);
    }

    let raw_name = query
        .filename
        .or_else(|| {
            headers
                .get("x-file-name")
                .or_else(|| headers.get("x-upload-filename"))
                .and_then(|v| v.to_str().ok())
                .map(|s| {
                    percent_encoding::percent_decode_str(s)
                        .decode_utf8_lossy()
                        .into_owned()
                })
        })
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return api_error_response(ApiError::bad_request(
            "缺少文件名参数（filename 或 X-File-Name）",
        ));
    }

    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::doc_io::extract_document_bytes(&raw_name, &body)
    })
    .await;

    match res {
        Ok(Ok(doc)) => (StatusCode::OK, Json(doc)).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("文档解析执行失败")),
    }
}

pub async fn post_ai_export(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<crate::ai::AiExportRequest>,
) -> Response {
    if !ai_private_access_allowed(&state, peer, &headers) {
        return api_error_response(ApiError::forbidden("文档解析与生成仅供管理员或显式本机独立部署使用"));
    }
    let permit = match ai_permit(&state) {
        Ok(p) => p,
        Err(e) => return api_error_response(e),
    };
    let ip = rate_limit_client_ip(peer, &headers);
    if let Err(e) = state
        .ai_rate_limiter
        .check_and_record(crate::ai::AiRateBucket::DocIo, ip)
    {
        return api_error_response(e);
    }
    if req.markdown_content.trim().is_empty() {
        return api_error_response(ApiError::bad_request("导出内容不能为空"));
    }

    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let (bytes, mime, ext) =
            crate::doc_io::generate_file_bytes(&req.format, &req.title, &req.markdown_content)?;
        let safe_name = crate::doc_io::sanitize_download_filename(&req.filename, ext);
        st.ai_files
            .insert(safe_name, ext.to_string(), mime, bytes)
    })
    .await;

    match res {
        Ok(Ok(meta)) => (StatusCode::OK, Json(meta)).into_response(),
        Ok(Err(e)) => api_error_response(e),
        Err(_) => api_error_response(ApiError::internal("导出文档生成失败")),
    }
}

pub async fn get_ai_download(
    State(state): State<Arc<AppState>>,
    AxumPath(token): AxumPath<String>,
) -> Response {
    let Some(file) = state.ai_files.get(&token) else {
        return api_error_response(ApiError::not_found("导出文件不存在或已超过 15 分钟有效期"));
    };
    let encoded_name = percent_encoding::utf8_percent_encode(
        &file.filename,
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string();
    let ascii_fallback: String = file
        .filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let disp = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        ascii_fallback, encoded_name
    );

    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, HeaderValue::from_static(file.mime))],
        file.bytes,
    )
        .into_response();
    if let Ok(val) = HeaderValue::from_str(&disp) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
    }
    resp
}

pub async fn post_ai_chat(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<crate::ai::AiChatRequest>,
) -> Response {
    if !ai_local_access_allowed(&state, peer, &headers) {
        return api_error_response(ApiError::forbidden("本地模型模式只允许管理员或本机直连"));
    }
    let permit = match ai_permit(&state) {
        Ok(p) => p,
        Err(e) => return api_error_response(e),
    };
    let ip = rate_limit_client_ip(peer, &headers);
    if let Err(e) = state
        .ai_rate_limiter
        .check_and_record(crate::ai::AiRateBucket::Chat, ip)
    {
        return api_error_response(e);
    }

    #[cfg(feature = "mobile-ipc")]
    if state.context_only {
        return match crate::ai::companion_turn(req).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(e) => api_error_response(e),
        };
    }
    let st_vis = state.clone();
    let hdr_vis = headers.clone();
    let visible = match tokio::task::spawn_blocking(move || {
        let (_, candidates) = collect_visible_books(&st_vis, peer, &hdr_vis, false);
        candidates
    })
    .await
    {
        Ok(v) => v,
        Err(_) => return api_error_response(ApiError::internal("获取可见书目失败")),
    };

    let _permit = permit;
    match crate::ai::run_ai_chat(state, visible, req).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(e) => api_error_response(e),
    }
}

pub async fn post_ai_deep_research(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<crate::ai::DeepResearchRequest>,
) -> Response {
    if !ai_local_access_allowed(&state, peer, &headers) {
        return api_error_response(ApiError::forbidden("本地模型模式只允许管理员或本机直连"));
    }
    let permit = match ai_permit(&state) {
        Ok(p) => p,
        Err(e) => return api_error_response(e),
    };
    let ip = rate_limit_client_ip(peer, &headers);
    if let Err(e) = state
        .ai_rate_limiter
        .check_and_record(crate::ai::AiRateBucket::DeepResearch, ip)
    {
        return api_error_response(e);
    }

    let wants_sse = req.stream
        || headers
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.contains("text/event-stream"));

    let st_vis = state.clone();
    let hdr_vis = headers.clone();
    let visible = match tokio::task::spawn_blocking(move || {
        let (_, candidates) = collect_visible_books(&st_vis, peer, &hdr_vis, false);
        candidates
    })
    .await
    {
        Ok(v) => v,
        Err(_) => return api_error_response(ApiError::internal("获取可见书目失败")),
    };

    if !wants_sse {
        return match crate::ai::run_deep_research(state, visible, req, None).await {
            Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
            Err(e) => api_error_response(e),
        };
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<crate::ai::DeepResearchEvent>();
    let st_run = state.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let closed = tx.clone();
        tokio::select! {
            _ = crate::ai::run_deep_research(st_run, visible, req, Some(tx)) => {},
            _ = closed.closed() => {},
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let ev = rx.recv().await?;
        let event_name = match &ev {
            crate::ai::DeepResearchEvent::Stage { .. } => "stage",
            crate::ai::DeepResearchEvent::Complete(_) => "complete",
            crate::ai::DeepResearchEvent::Error { .. } => "error",
        };
        let payload = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
        let sse_ev = axum::response::sse::Event::default()
            .event(event_name)
            .data(payload);
        Some((Ok::<_, std::convert::Infallible>(sse_ev), rx))
    });

    let mut resp = axum::response::sse::Sse::new(stream)
        .keep_alive(axum::response::sse::KeepAlive::default())
        .into_response();
    resp.headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

#[cfg(test)]
mod shared_library_access_tests {
    use super::*;
    fn addr(s: &str) -> SocketAddr { s.parse().unwrap() }
    fn headers(host: &'static str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static(host));
        h
    }
    #[test]
    fn shared_library_root_distinguishes_empty_from_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let empty = root.path().join("empty");
        fs::create_dir(&empty).unwrap();
        assert!(check_shared_library_root(&empty).is_ok());
        let file = root.path().join("not-a-directory");
        fs::write(&file, b"test").unwrap();
        let missing = root.path().join("missing");
        for path in [&file, &missing] {
            match check_shared_library_root(path) {
                Err(error) => {
                    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
                    assert_eq!(error.detail, "共享书库目录暂不可用");
                }
                Ok(_) => panic!("unavailable shared root returned healthy"),
            }
        }
    }

    #[test]
    fn shared_library_is_direct_same_origin_same_subnet_only() {
        let listener = addr("10.42.17.1:8787");
        let peer = addr("10.42.17.42:50000");
        let valid = headers("10.42.17.1:8787");
        assert!(is_shared_library_request(listener, peer, &valid, false));
        for other in ["10.42.18.42:50000", "8.8.8.8:50000", "127.0.0.1:50000", "[::1]:50000"] {
            assert!(!is_shared_library_request(listener, addr(other), &valid, false));
        }
        assert!(!is_shared_library_request(addr("0.0.0.0:8787"), peer, &valid, false));
        assert!(!is_shared_library_request(listener, peer, &headers("10.42.17.1"), false));
        assert!(!is_shared_library_request(listener, peer, &headers("localhost:8787"), false));
        for key in ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-forwarded-port", "x-real-ip"] {
            let mut h = valid.clone();
            h.insert(key, HeaderValue::from_static("ignored"));
            assert!(!is_shared_library_request(listener, peer, &h, false));
        }
        for site in ["cross-site", "same-site"] {
            let mut h = valid.clone();
            h.insert("sec-fetch-site", HeaderValue::from_static(site));
            assert!(!is_shared_library_request(listener, peer, &h, false));
        }
        let mut origin = valid.clone();
        origin.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        origin.insert(header::ORIGIN, HeaderValue::from_static("http://10.42.17.1:8787"));
        assert!(is_shared_library_request(listener, peer, &origin, false));
        // The actual TLS listener accepts only HTTPS Origin, never HTTP or forwarded scheme.
        assert!(!is_shared_library_request(listener, peer, &origin, true));
        origin.insert(header::ORIGIN, HeaderValue::from_static("https://example.org"));
        assert!(!is_shared_library_request(listener, peer, &origin, true));
        assert!(!is_shared_library_request(listener, peer, &origin, false));
        origin.insert(header::ORIGIN, HeaderValue::from_static("https://10.42.17.1:8787"));
        assert!(is_shared_library_request(listener, peer, &origin, true));
        assert!(!is_shared_library_request(listener, peer, &origin, false));
        let default_tls = addr("10.42.17.1:443");
        let mut bare = headers("10.42.17.1");
        bare.insert(header::ORIGIN, HeaderValue::from_static("https://10.42.17.1"));
        assert!(is_shared_library_request(default_tls, peer, &bare, true));
        assert!(!is_shared_library_request(default_tls, peer, &bare, false));
        bare.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(!is_shared_library_request(default_tls, peer, &bare, true));
    }
}
