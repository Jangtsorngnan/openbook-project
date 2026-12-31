//! Read-only mobile embedding experiment; native caller supplies its trusted app sandbox.
use crate::{AppConfig, AppState, build_router};
use axum::{Router, extract::{ConnectInfo, Request, State}, http::{HeaderMap, HeaderValue, Method, StatusCode, header}, middleware::{self, Next}, response::{IntoResponse, Response}, routing::get};
use std::{fs, io, net::{IpAddr, Ipv4Addr, SocketAddr}, path::{Path, PathBuf}, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}, ffi::{CStr,CString,c_char}};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, runtime::Runtime};

const PORT: u16 = 18787;
const COOKIE: &str = "obl_mobile_session";
const BOOT_PATH: &str = "/__mobile/bootstrap";
const BOOT_HEADER: &str = "x-openbook-bootstrap";
const CSP: &str = "default-src 'self'; connect-src 'self'; img-src 'self' blob: data:; frame-src 'none'; worker-src 'none'; form-action 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
fn invalid(s: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidInput, s) }
fn token() -> String { hex::encode(rand::random::<[u8;32]>()) }
fn secure_eq(a: &str, b: &str) -> bool { a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes())) }
fn one<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let first = values.next().map(|v| v.to_str().map_err(|_| ())).transpose()?;
    if values.next().is_some() { return Err(()) }
    Ok(first)
}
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
fn make_state(root: &Path) -> io::Result<Arc<AppState>> {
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
struct Gate { host: String, origin: String, boot: String, session: String, created: Instant, claimed: AtomicBool }
impl Gate {
    fn new(port: u16) -> Self {
        let host = format!("127.0.0.1:{port}");
        Self { origin: format!("http://{host}"), host, boot: token(), session: token(), created: Instant::now(), claimed: AtomicBool::new(false) }
    }
}
fn lock_response(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r.headers_mut().append(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    r.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    r
}
fn denied() -> Response { lock_response((StatusCode::FORBIDDEN, "Forbidden").into_response()) }
fn cookie_ok(headers: &HeaderMap, expected: &str) -> bool {
    let mut found = None;
    for h in headers.get_all(header::COOKIE).iter() {
        let Ok(s) = h.to_str() else { return false };
        for item in s.split(';') {
            if let Some((name, value)) = item.trim().split_once('=') {
                if name == COOKIE {
                    if found.is_some() { return false }
                    found = Some(value);
                }
            }
        }
    }
    found.is_some_and(|v| secure_eq(v, expected))
}
async fn gate(State(g): State<Arc<Gate>>, req: Request, next: Next) -> Response {
    let h = req.headers();
    let peer_ok = req.extensions().get::<ConnectInfo<SocketAddr>>().is_some_and(|p| p.0.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST));
    if !peer_ok || req.uri().scheme().is_some() || req.uri().authority().is_some()
        || one(h, "host") != Ok(Some(g.host.as_str()))
        || ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip"].iter().any(|name| h.contains_key(*name)) { return denied() }
    if !matches!(one(h,"origin"), Ok(None)) && one(h,"origin") != Ok(Some(g.origin.as_str())) { return denied() }
    if !matches!(one(h,"sec-fetch-site"), Ok(None) | Ok(Some("none")) | Ok(Some("same-origin"))) { return denied() }
    let path = req.uri().path();
    if path == BOOT_PATH {
        if req.method() != Method::GET || req.uri().query().is_some() || g.created.elapsed() > Duration::from_secs(60)
            || !one(h, BOOT_HEADER).ok().flatten().is_some_and(|v| secure_eq(v, &g.boot))
            || g.claimed.swap(true, Ordering::AcqRel) { return denied() }
        let mut res = (StatusCode::SEE_OTHER, [(header::LOCATION, "/")]).into_response();
        let cookie = format!("{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict", g.session);
        res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("hex cookie"));
        return lock_response(res)
    }
    if !g.claimed.load(Ordering::Acquire) || !cookie_ok(h, &g.session) { return denied() }
    if req.method() != Method::GET && req.method() != Method::HEAD { return denied() }
    if h.contains_key("service-worker") || path.ends_with("/offline-worker.js") { return denied() }
    // No remote subscription, writes, AI, service worker or administration.
    if !(matches!(path, "/" | "/api/books") || path.starts_with("/web/") || path.starts_with("/api/book/")) { return denied() }
    lock_response(next.run(req).await)
}
fn router(state: Arc<AppState>, g: Arc<Gate>) -> Router {
    build_router(state).route(BOOT_PATH, get(|| async { StatusCode::FORBIDDEN })).layer(middleware::from_fn_with_state(g, gate))
}
struct MobileServer { origin: String, bootstrap: String, stop: oneshot::Sender<()>, task: JoinHandle<io::Result<()>> }
impl MobileServer {
    async fn start(root: &Path, port: u16) -> io::Result<Self> {
        // Bind first; if occupied, do not change origin or touch storage.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let bound = listener.local_addr()?;
        let state = make_state(root)?;
        let g = Arc::new(Gate::new(bound.port()));
        let (stop, rx) = oneshot::channel();
        let origin = g.origin.clone(); let bootstrap = g.boot.clone();
        let app = router(state, g);
        let task = tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async move { let _ = rx.await; }).await });
        Ok(Self { origin, bootstrap, stop, task })
    }
    fn healthy(&self) -> bool { !self.task.is_finished() }
    async fn shutdown(self) -> bool {
        let Self { stop, mut task, .. } = self;
        let _ = stop.send(());
        match tokio::time::timeout(Duration::from_secs(2), &mut task).await {
            Ok(Ok(Ok(()))) => true,
            Ok(_) => false,
            Err(_) => { task.abort(); let _ = task.await; false }
        }
    }
}
struct Running { rt: Runtime, server: MobileServer }
static RUNNING: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
fn running() -> &'static Mutex<Option<Running>> { RUNNING.get_or_init(|| Mutex::new(None)) }
fn start_native(root: &Path) -> Result<(String, String), String> {
    let mut slot = running().lock().map_err(|_| "mobile server unavailable".to_string())?;
    if slot.is_some() { return Err("mobile server already started".into()) }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().map_err(|_| "runtime unavailable".to_string())?;
    let server = rt.block_on(MobileServer::start(root, PORT)).map_err(|_| "mobile server failed to bind or initialize sandbox".to_string())?;
    let result = (server.origin.clone(), server.bootstrap.clone());
    *slot = Some(Running { rt, server }); Ok(result)
}
fn into_c_json(value: serde_json::Value) -> *mut c_char { CString::new(value.to_string()).expect("json has no raw NUL").into_raw() }
/// Native thread, not a Tokio worker. Input is a valid NUL-terminated UTF8 path
/// obtained from the app's OS sandbox, never supplied by web content.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_mobile_start(root: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        if root.is_null() { return Err("missing sandbox".to_string()) }
        let root = unsafe { CStr::from_ptr(root) }.to_str().map_err(|_| "invalid UTF8 sandbox".to_string())?;
        if !Path::new(root).is_absolute() { return Err("sandbox must be absolute".into()) }
        start_native(Path::new(root))
    });
    match result {
        Ok(Ok((origin, bootstrap))) => into_c_json(serde_json::json!({"ok":true,"origin":origin,"bootstrap":bootstrap})),
        Ok(Err(error)) => into_c_json(serde_json::json!({"ok":false,"error":error})),
        Err(_) => into_c_json(serde_json::json!({"ok":false,"error":"mobile server panic"})),
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ob_mobile_health() -> bool {
    std::panic::catch_unwind(|| running().lock().map(|s| s.as_ref().is_some_and(|r| r.server.healthy())).unwrap_or(false)).unwrap_or(false)
}
#[unsafe(no_mangle)]
pub extern "C" fn ob_mobile_stop() -> bool {
    std::panic::catch_unwind(|| {
        let Ok(mut slot) = running().lock() else { return false };
        let Some(Running { rt, server }) = slot.take() else { return true };
        let stopped = rt.block_on(server.shutdown()); rt.shutdown_timeout(Duration::from_secs(2)); stopped
    }).unwrap_or(false)
}
/// Pass only a pointer returned by ob_mobile_start, exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_mobile_string_free(value: *mut c_char) {
    if !value.is_null() { drop(unsafe { CString::from_raw(value) }); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap(); let web = root.path().join("web"); fs::create_dir(&web).unwrap();
        fs::write(web.join("index.html"), "<title>Mobile shell fixture</title>").unwrap();
        let book = root.path().join("books/Private/数据"); fs::create_dir_all(book.join("原文")).unwrap();
        fs::write(book.join("项目.json"), r#"{"title":"PRIVATE-MOBILE-FIXTURE","source_language":"en"}"#).unwrap();
        fs::write(book.join("原文/C001.json"), r#"{"blocks":[{"id":"a","kind":"paragraph","text":"content"}]}"#).unwrap(); root
    }
    #[tokio::test]
    async fn gate_requires_peer_host_origin_single_use_ticket_and_cookie() {
        let dir = fixture(); let g = Arc::new(Gate::new(PORT)); let app = router(make_state(dir.path()).unwrap(), g.clone());
        let call = |path: &str, peer: &str, host: &str, origin: Option<&str>, boot: Option<&str>, cookie: Option<&str>, method: Method| {
            let mut b = Request::builder().method(method).uri(path).header(header::HOST, host);
            if let Some(v) = origin { b = b.header(header::ORIGIN, v) } if let Some(v) = boot { b = b.header(BOOT_HEADER, v) } if let Some(v) = cookie { b = b.header(header::COOKIE, v) }
            let mut r = b.body(Body::empty()).unwrap(); r.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap())); app.clone().oneshot(r)
        };
        let peer = "127.0.0.1:40000"; let forged = "192.0.2.5:40000";
        let req = call("/api/books", peer, &g.host, None, None, None, Method::GET).await.unwrap(); assert_eq!(req.status(), StatusCode::FORBIDDEN);
        for (ip, host, origin) in [(forged, g.host.as_str(), None), (peer, "other:18787", None), (peer, g.host.as_str(), Some("https://evil.example"))] {
            let r = call(BOOT_PATH, ip, host, origin, Some(&g.boot), None, Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::FORBIDDEN)
        }
        let r = call(BOOT_PATH, peer, &g.host, None, Some("wrong"), None, Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = call(BOOT_PATH, peer, &g.host, None, Some(&g.boot), None, Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::SEE_OTHER); assert_eq!(r.headers()[header::LOCATION], "/");
        let set = r.headers()[header::SET_COOKIE].to_str().unwrap(); assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict")); let cookie = set.split(';').next().unwrap();
        let r = call(BOOT_PATH, peer, &g.host, None, Some(&g.boot), None, Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::FORBIDDEN);
        for (ip, host, origin) in [(forged, g.host.as_str(), None), (peer, "other:18787", None), (peer, g.host.as_str(), Some("https://evil.example"))] {
            let r = call("/api/books", ip, host, origin, None, Some(cookie), Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::FORBIDDEN)
        }
        let duplicate = format!("{cookie}; {cookie}"); let r = call("/api/books", peer, &g.host, None, None, Some(&duplicate), Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = call("/api/books", peer, &g.host, Some(&g.origin), None, Some(cookie), Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
        let data: serde_json::Value = serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(data["personal_local"], true); assert!(data.to_string().contains("PRIVATE-MOBILE-FIXTURE"));
        let id = data["books"][0]["id"].as_str().unwrap();
        for path in [format!("/api/book/{id}"), format!("/api/book/{id}/chapter/C001")] {
            let r = call(&path, peer, &g.host, None, None, Some(cookie), Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::OK);
        }
        let r = call("/", peer, &g.host, None, None, Some(cookie), Method::GET).await.unwrap(); assert_eq!(r.status(), StatusCode::OK);
        assert!(r.headers().get_all(header::CONTENT_SECURITY_POLICY).iter().any(|v| v == CSP));
        for (path, method) in [("/api/books", Method::POST), ("/api/review/info", Method::GET), ("/api/ai/chat", Method::POST), ("/api/public-sources/manage", Method::GET), ("/api/login", Method::POST), ("/offline-worker.js", Method::GET), ("/web/offline-worker.js", Method::GET)] {
            let r = call(path, peer, &g.host, Some(&g.origin), None, Some(cookie), method).await.unwrap(); assert_eq!(r.status(), StatusCode::FORBIDDEN)
        }
        let newer = Gate::new(PORT); assert!(!secure_eq(&g.session, &newer.session));
        let mut h = HeaderMap::new(); h.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap()); assert!(!cookie_ok(&h, &newer.session));
    }
    #[cfg(unix)]
    #[test]
    fn symlink_sandbox_escape_refused() {
        use std::os::unix::fs::symlink; let root = fixture(); let other = tempfile::tempdir().unwrap(); symlink(other.path(), root.path().join("web/escape")).unwrap(); assert!(make_state(root.path()).is_err());
    }
    #[tokio::test]
    async fn actual_loopback_bind_bootstrap_and_shutdown() {
        let dir = fixture(); let s = MobileServer::start(dir.path(), 0).await.unwrap(); assert!(s.healthy());
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let denied = client.get(format!("{}/api/books", s.origin)).send().await.unwrap(); assert_eq!(denied.status(), StatusCode::FORBIDDEN); drop(denied);
        let b = client.get(format!("{}{}", s.origin, BOOT_PATH)).header(BOOT_HEADER, &s.bootstrap).send().await.unwrap(); assert_eq!(b.status(), StatusCode::SEE_OTHER); let cookie = b.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string(); drop(b);
        let ok = client.get(format!("{}/api/books", s.origin)).header(header::COOKIE, cookie).send().await.unwrap(); assert_eq!(ok.status(), StatusCode::OK); let _ = ok.bytes().await.unwrap(); drop(client); assert!(s.shutdown().await);
    }
}
