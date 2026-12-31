//! Native-only read adapter. No listener, cookie, or browser transport fallback.
//! The native caller MUST enforce main-frame origin and trusted OS sandbox.
use crate::{build_router, mobile_sandbox::make_state, store::{re_local_key, re_site_key, re_chapter_id}};
use axum::{Router, body::Body, extract::ConnectInfo, http::{Method, Request, header}};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Limited};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, sync::{Mutex, OnceLock}, net::SocketAddr, time::Duration, ffi::{CStr, CString, c_char}};
use tower::ServiceExt;
use tokio::runtime::Runtime;

const MAX_INPUT: usize = 1024 * 1024;
const MAX_BODY: usize = 512 * 1024;
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const CSP: &str = "default-src 'self'; connect-src 'self'; img-src 'self' blob: data:; frame-src 'none'; worker-src 'none'; form-action 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Verb { Get, Head }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IpcRequest { method: Verb, path: Vec<String>, edition: Option<String>, body_b64: Option<String> }
#[derive(Serialize)]
struct IpcResponse { status: u16, headers: BTreeMap<String, String>, body_b64: String }

fn segment(s: &str) -> bool {
    !s.is_empty() && s.len() <= 180 && s != "." && s != ".." &&
        !s.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | '%' | '?' | '#'))
}
fn asset(s: &str) -> bool {
    segment(s) && s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !s.starts_with('.') && s != "offline-worker.js"
}
fn book(s: &str) -> bool { re_local_key().is_match(s) || re_site_key().is_match(s) }
fn request_for(v: IpcRequest) -> Result<Request<Body>, String> {
    if v.path.len() > 5 || !v.path.iter().all(|s| segment(s)) { return Err("invalid path".into()) }
    let path: Vec<&str> = v.path.iter().map(String::as_str).collect();
    let book_route = match path.as_slice() {
        ["api", "book", id] => book(id),
        ["api", "book", id, "chapter", cid] => book(id) && re_chapter_id().is_match(cid),
        ["api", "book", id, "cover"] => book(id),
        ["api", "book", id, "image", name] => book(id) && segment(name),
        _ => false,
    };
    if !book_route && !matches!(path.as_slice(), [] | ["api", "books"]) && !matches!(path.as_slice(), ["web", name] if asset(name)) {
        return Err("route not allowed".into())
    }
    if let Some(s) = v.body_b64.as_deref() {
        if s.len() > MAX_BODY.div_ceil(3) * 4 { return Err("body too large".into()) }
        let data = STANDARD.decode(s).map_err(|_| "invalid base64")?;
        if data.len() > MAX_BODY || !data.is_empty() { return Err("body not permitted on read route".into()) }
    }
    let mut uri = format!("/{}", v.path.iter().map(|s| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()).collect::<Vec<_>>().join("/"));
    if let Some(ed) = v.edition.as_deref() {
        if !matches!(path.as_slice(), ["api", "book", _] | ["api", "book", _, "chapter", _]) || !segment(ed) { return Err("invalid edition query".into()) }
        uri.push_str("?edition="); uri.push_str(&utf8_percent_encode(ed, NON_ALPHANUMERIC).to_string());
    }
    let method = match v.method { Verb::Get => Method::GET, Verb::Head => Method::HEAD };
    // This in-process adapter supplies the authority. JS cannot set the peer,
    // headers, arbitrary URI, write method, or another storage root.
    let mut req = Request::builder().method(method).uri(uri).header(header::HOST, "127.0.0.1")
        .header("X-OBL", "1").body(Body::empty()).map_err(|_| "invalid request")?;
    req.extensions_mut().insert(ConnectInfo("127.0.0.1:1".parse::<SocketAddr>().expect("literal")));
    Ok(req)
}
async fn dispatch(router: Router, input: &[u8]) -> Result<IpcResponse, String> {
    if input.len() > MAX_INPUT { return Err("request too large".into()) }
    let req = request_for(serde_json::from_slice(input).map_err(|_| "invalid request JSON")?)?;
    let result = tokio::time::timeout(Duration::from_secs(8), async move {
        let res = router.oneshot(req).await.map_err(|_| "router failed")?;
        let (parts, body) = res.into_parts();
        let bytes = Limited::new(body, MAX_OUTPUT).collect().await.map_err(|_| "response too large or interrupted")?.to_bytes();
        let mut headers = BTreeMap::new();
        for key in ["content-type", "content-security-policy", "cache-control", "referrer-policy", "x-content-type-options", "content-disposition", "x-chapter-revision"] {
            let vals: Vec<&str> = parts.headers.get_all(key).iter().filter_map(|v| v.to_str().ok()).collect();
            if !vals.is_empty() { headers.insert(key.to_string(), vals.join(", ")); }
        }
        headers.entry("content-security-policy".into()).and_modify(|v| { v.push_str(", "); v.push_str(CSP) }).or_insert_with(|| CSP.into());
        headers.insert("cache-control".into(), "no-store".into());
        headers.insert("referrer-policy".into(), "no-referrer".into());
        Ok::<_, &str>(IpcResponse { status: parts.status.as_u16(), headers, body_b64: STANDARD.encode(bytes) })
    }).await.map_err(|_| "local request timeout")?;
    result.map_err(str::to_string)
}
struct Running { rt: Runtime, router: Router }
static RUNNING: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
fn running() -> &'static Mutex<Option<Running>> { RUNNING.get_or_init(|| Mutex::new(None)) }
fn c_json(value: serde_json::Value) -> *mut c_char { CString::new(value.to_string()).expect("JSON escapes NUL").into_raw() }
fn ffi_result(result: Result<Result<serde_json::Value, String>, Box<dyn std::any::Any + Send>>) -> *mut c_char {
    c_json(match result {
        Ok(Ok(v)) => serde_json::json!({"ok":true,"result":v}),
        Ok(Err(e)) => serde_json::json!({"ok":false,"error":e}),
        Err(_) => serde_json::json!({"ok":false,"error":"native adapter panic"}),
    })
}
/// Native non-Tokio thread only. Caller supplies a valid UTF-8 NUL-terminated OS app sandbox path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_ipc_start(root: *const c_char) -> *mut c_char {
    ffi_result(std::panic::catch_unwind(|| {
        if root.is_null() { return Err("missing sandbox".into()) }
        let root = Path::new(unsafe { CStr::from_ptr(root) }.to_str().map_err(|_| "invalid UTF8 sandbox")?);
        if !root.is_absolute() { return Err("sandbox must be absolute".into()) }
        let mut slot = running().lock().map_err(|_| "adapter unavailable")?;
        if slot.is_some() { return Err("adapter already started".into()) }
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().map_err(|_| "runtime startup failed")?;
        let state = make_state(root).map_err(|_| "sandbox init failed")?;
        *slot = Some(Running { rt, router: build_router(state) });
        Ok(serde_json::json!({"transport":"native-ipc","protocol":1}))
    }))
}
/// ptr must point to len readable bytes. Offload from native UI thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_ipc_request(ptr: *const u8, len: usize) -> *mut c_char {
    ffi_result(std::panic::catch_unwind(|| {
        if ptr.is_null() || len > MAX_INPUT { return Err("request too large or missing".into()) }
        let input = unsafe { std::slice::from_raw_parts(ptr, len) };
        let slot = running().lock().map_err(|_| "adapter unavailable")?;
        let r = slot.as_ref().ok_or("adapter not started")?;
        let out = r.rt.block_on(dispatch(r.router.clone(), input))?;
        serde_json::to_value(out).map_err(|_| "response serialization failed".into())
    }))
}
#[unsafe(no_mangle)]
pub extern "C" fn ob_ipc_health() -> bool {
    std::panic::catch_unwind(|| running().lock().map(|s| s.is_some()).unwrap_or(false)).unwrap_or(false)
}
#[unsafe(no_mangle)]
pub extern "C" fn ob_ipc_stop() -> bool {
    std::panic::catch_unwind(|| {
        let Ok(mut slot) = running().lock() else { return false };
        if let Some(Running { rt, router }) = slot.take() { drop(router); rt.shutdown_timeout(Duration::from_secs(2)); }
        true
    }).unwrap_or(false)
}
/// Free once, only a pointer returned by one of the two owned-result ABI functions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_ipc_string_free(v: *mut c_char) {
    if !v.is_null() { drop(unsafe { CString::from_raw(v) }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap(); let root = d.path();
        fs::create_dir(root.join("web")).unwrap();
        fs::write(root.join("web/index.html"), "<title>IPC fixture</title>").unwrap();
        fs::write(root.join("web/app.js"), "/* fixture */").unwrap();
        let book = root.join("books/Private/数据"); fs::create_dir_all(book.join("原文")).unwrap();
        fs::write(book.join("项目.json"), r#"{"title":"PRIVATE-MOBILE-IPC-FIXTURE","source_language":"en"}"#).unwrap();
        fs::write(book.join("原文/C001.json"), r#"{"blocks":[{"id":"a","kind":"paragraph","text":"content"}]}"#).unwrap(); d
    }
    async fn invoke(router: &Router, input: serde_json::Value) -> Result<IpcResponse, String> {
        dispatch(router.clone(), &serde_json::to_vec(&input).unwrap()).await
    }
    #[tokio::test]
    async fn in_process_real_api_ignores_socket() {
        // A hostile process can occupy the old port; typed IPC doesn't bind it.
        let hostile = std::net::TcpListener::bind("127.0.0.1:18787").unwrap();
        let dir = fixture(); let router = build_router(make_state(dir.path()).unwrap());
        let r = invoke(&router, serde_json::json!({"method":"GET","path":["api","books"]})).await.unwrap();
        assert_eq!(r.status, 200); assert_eq!(r.headers["cache-control"], "no-store");
        let data: serde_json::Value = serde_json::from_slice(&STANDARD.decode(r.body_b64).unwrap()).unwrap();
        assert_eq!(data["personal_local"], true); assert!(data.to_string().contains("PRIVATE-MOBILE-IPC-FIXTURE"));
        let id = data["books"][0]["id"].as_str().unwrap();
        for path in [serde_json::json!([]), serde_json::json!(["web","app.js"]), serde_json::json!(["api","book",id]), serde_json::json!(["api","book",id,"chapter","C001"])] {
            let r = invoke(&router, serde_json::json!({"method":"GET","path":path})).await.unwrap(); assert_eq!(r.status, 200);
        }
        drop(hostile);
    }
    #[tokio::test]
    async fn typed_paths_and_limits_are_fail_closed() {
        let dir = fixture(); let router = build_router(make_state(dir.path()).unwrap());
        for q in [
            serde_json::json!({"method":"GET","path":["api","books"],"host":"evil"}),
            serde_json::json!({"method":"GET","path":["api","books"],"headers":{"X-OBL":"1"}}),
            serde_json::json!({"method":"GET","path":["api","books"],"edition":"V1"}),
            serde_json::json!({"method":"GET","path":["https://evil.example/"]}),
            serde_json::json!({"method":"GET","path":["web",".."]}),
            serde_json::json!({"method":"GET","path":["web","%2e%2e"]}),
            serde_json::json!({"method":"GET","path":["web","offline-worker.js"]}),
            serde_json::json!({"method":"GET","path":["api","review","info"]}),
            serde_json::json!({"method":"POST","path":["api","ai","chat"]}),
            serde_json::json!({"method":"GET","path":["api","books"],"body_b64":"eA=="}),
            serde_json::json!({"method":"GET","path":["api","books"],"body_b64":"!"}),
        ] { assert!(invoke(&router, q).await.is_err()); }
        let large = vec![b' '; MAX_INPUT + 1]; assert!(dispatch(router.clone(), &large).await.is_err());
        let r = invoke(&router, serde_json::json!({"method":"GET","path":["web","missing.js"]})).await.unwrap(); assert_eq!(r.status, 404);
        fs::write(dir.path().join("web/oversized.bin"), vec![0u8; MAX_OUTPUT + 1]).unwrap();
        assert!(invoke(&router, serde_json::json!({"method":"GET","path":["web","oversized.bin"]})).await.is_err());
    }
    #[cfg(unix)]
    #[test]
    fn sandbox_symlink_rejected() {
        use std::os::unix::fs::symlink; let root = fixture(); let other = tempfile::tempdir().unwrap();
        symlink(other.path(), root.path().join("web/escape")).unwrap(); assert!(make_state(root.path()).is_err());
    }
}
