//! Native-only typed adapter. No listener, cookie, or browser transport fallback.
//! The native caller MUST enforce main-frame origin and trusted OS sandbox.
use crate::{build_router, mobile_sandbox::{make_state, make_catalog_state}, store::{re_local_key, re_site_key, re_chapter_id}};
use axum::{Router, body::Body, extract::ConnectInfo, http::{Method, Request, header}};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Limited};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, sync::{Mutex, OnceLock, RwLock}, net::SocketAddr, time::Duration, ffi::{CStr, CString, c_char}};
use tower::ServiceExt;
use tokio::runtime::Runtime;

const MAX_INPUT: usize = 1024 * 1024;
const MAX_BODY: usize = 512 * 1024;
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const CSP: &str = "default-src 'self'; connect-src 'self'; img-src 'self' blob: data:; frame-src 'none'; worker-src 'none'; form-action 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Verb { Get, Head, Post, Delete }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IpcRequest { method: Verb, path: Vec<String>, edition: Option<String>, body_b64: Option<String>, query: Option<BTreeMap<String, String>> }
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
fn book(s: &str, mode: Mode) -> bool { re_local_key().is_match(s) || re_site_key().is_match(s) || mode == Mode::Catalog && crate::library::Library::is_copy_key(s) }
fn digest(s: &str) -> bool { s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) }
fn simple(s: &str) -> bool { segment(s) && s.len() <= 120 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Sample, Catalog }
fn request_for(v: IpcRequest, mode: Mode, allow_mutation: bool) -> Result<(Request<Body>, Duration), String> {
    if v.path.len() > 6 || !v.path.iter().all(|s| segment(s)) { return Err("invalid path".into()) }
    let path: Vec<&str> = v.path.iter().map(String::as_str).collect();
    let method = match v.method { Verb::Get => Method::GET, Verb::Head => Method::HEAD, Verb::Post => Method::POST, Verb::Delete => Method::DELETE };
    let read = matches!(v.method, Verb::Get | Verb::Head);
    let book_route = match path.as_slice() {
        ["api", "book", id] => book(id, mode),
        ["api", "book", id, "chapter", cid] => book(id, mode) && re_chapter_id().is_match(cid),
        ["api", "book", id, "cover"] => book(id, mode),
        ["api", "book", id, "image", name] => book(id, mode) && segment(name),
        _ => false,
    };
    let ordinary = read && (book_route || matches!(path.as_slice(), [] | ["api", "books"]) ||
        matches!(path.as_slice(), ["web", name] if asset(name)));
    let catalog_read = read && match path.as_slice() {
        ["api", "libraries"] | ["api", "search"] | ["api", "search", "status"] => true,
        ["api", "libraries", source, "catalog"] => digest(source),
        ["api", "libraries", source, "books", id, "cover"] => digest(source) && simple(id),
        _ => false,
    };
    let companion = method == Method::POST && matches!(path.as_slice(), ["api","ai","test" | "chat"]);
    let catalog_write = companion || match (v.method, path.as_slice()) {
        (Verb::Post, ["api", "libraries"]) => true,
        (Verb::Post, ["api", "libraries", source, "catalog"]) => digest(source),
        (Verb::Post, ["api", "libraries", source, "books", id]) => digest(source) && simple(id),
        (Verb::Delete, ["api", "libraries", "catalogs"]) => true,
        (Verb::Delete, ["api", "libraries", "copies", id]) => crate::library::Library::is_copy_key(id),
        (Verb::Delete, ["api", "libraries", source]) | (Verb::Delete, ["api", "libraries", source, "catalog"]) => digest(source),
        _ => false,
    };
    if !(if allow_mutation { mode == Mode::Catalog && catalog_write } else { ordinary || mode == Mode::Catalog && catalog_read }) {
        return Err("route not allowed".into())
    }
    let body = match v.body_b64.as_deref() {
        None => Vec::new(),
        Some(s) => {
            if s.len() > MAX_BODY.div_ceil(3) * 4 { return Err("body too large".into()) }
            let data = STANDARD.decode(s).map_err(|_| "invalid base64")?;
            if data.len() > MAX_BODY { return Err("body too large".into()) }
            data
        }
    };
    let json_body = method == Method::POST && matches!(path.as_slice(), ["api","libraries"] | ["api","libraries",_,"books",_]);
    if companion {
        // Parse the same typed payload as the handler, including duplicate-key rejection.
        let llm = if path[2] == "test" {
            serde_json::from_slice::<crate::ai::AiTestRequest>(&body).map_err(|_|"invalid settings")?.llm
        } else {
            serde_json::from_slice::<crate::ai::AiChatRequest>(&body).map_err(|_|"invalid chat")?.llm
        };
        let url = reqwest::Url::parse(&llm.base_url).map_err(|_|"invalid provider")?;
        if url.scheme()!="https" || !url.username().is_empty() || url.password().is_some() ||
            url.query().is_some() || url.fragment().is_some() || llm.base_url.contains('\\') ||
            !llm.base_url.is_ascii() || llm.base_url.bytes().any(|b|b<=32) ||
            llm.extra_body.is_some() || !matches!(llm.native_web_search.as_deref(), None | Some("none")) ||
            crate::ai::allow_local_llm_env() {return Err("invalid provider".into());}
    } else if json_body {
        let value: serde_json::Value = serde_json::from_slice(&body).map_err(|_| "invalid JSON body")?;
        let object = value.as_object().ok_or("invalid JSON body")?;
        let valid = match path.as_slice() {
            ["api", "libraries"] => object.len() == 2 &&
                object.get("name").and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty() && v.chars().count() <= 120 && !v.chars().any(char::is_control)) &&
                object.get("url").and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty() && v.len() <= 1024),
            ["api", "libraries", _, "books", _] => object.len() == 1 &&
                object.get("revision").and_then(|v| v.as_str()).is_some_and(digest),
            _ => false,
        };
        if !valid { return Err("invalid JSON fields".into()) }
    } else if !body.is_empty() { return Err("body not permitted on route".into()) }
    let mut uri = format!("/{}", v.path.iter().map(|s| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()).collect::<Vec<_>>().join("/"));
    let mut query = v.query.unwrap_or_default();
    if let Some(ed) = v.edition {
        if query.insert("edition".into(), ed).is_some() { return Err("duplicate edition query".into()) }
    }
    for (key, val) in &query {
        let allowed = if read && matches!(path.as_slice(), ["api","book",_] | ["api","book",_,"chapter",_]) {
            key == "edition" && segment(val)
        } else if mode == Mode::Catalog && read && matches!(path.as_slice(), ["api","libraries",_,"catalog"]) {
            match key.as_str() {
                "q" => val.chars().count() <= 500,
                "field" | "language" => val.len() <= 80,
                "page" => val.parse::<usize>().is_ok_and(|n| n <= 10_000),
                _ => false,
            }
        } else if mode == Mode::Catalog && read && matches!(path.as_slice(), ["api","search"]) {
            match key.as_str() {
                "q" | "tags" => val.chars().count() <= 500,
                "field" | "shelf" => val.len() <= 80,
                "mode" => val == "exact",
                "limit" => val.parse::<usize>().is_ok_and(|n| n <= 500),
                _ => false,
            }
        } else { false };
        if !allowed || val.chars().any(char::is_control) { return Err("invalid query".into()) }
    }
    if !query.is_empty() {
        uri.push('?');
        uri.push_str(&query.iter().map(|(key,val)| format!("{}={}", utf8_percent_encode(key, NON_ALPHANUMERIC), utf8_percent_encode(val, NON_ALPHANUMERIC))).collect::<Vec<_>>().join("&"));
    }
    let timeout = if companion { Duration::from_secs(100) } else if allow_mutation && matches!(path.as_slice(), ["api","libraries",_,"books",_]) { Duration::from_secs(315) }
        else if catalog_read || catalog_write { Duration::from_secs(50) } else { Duration::from_secs(8) };
    // This in-process adapter supplies the authority. JS cannot set the peer,
    // headers, arbitrary URI, or another storage root.
    let mut req = Request::builder().method(method).uri(uri).header(header::HOST, "127.0.0.1")
        .header("X-OBL", "1").header(header::CONTENT_TYPE, "application/json").body(Body::from(body)).map_err(|_| "invalid request")?;
    req.extensions_mut().insert(ConnectInfo("127.0.0.1:1".parse::<SocketAddr>().expect("literal")));
    Ok((req, timeout))
}
async fn dispatch(router: Router, input: &[u8], mode: Mode, allow_mutation: bool) -> Result<IpcResponse, String> {
    if input.len() > MAX_INPUT { return Err("request too large".into()) }
    let (req, timeout) = request_for(serde_json::from_slice(input).map_err(|_| "invalid request JSON")?, mode, allow_mutation)?;
    let result = tokio::time::timeout(timeout, async move {
        let res = router.oneshot(req).await.map_err(|_| "router failed")?;
        let (parts, body) = res.into_parts();
        let bytes = Limited::new(body, MAX_OUTPUT).collect().await.map_err(|_| "response too large or interrupted")?.to_bytes();
        let mut headers = BTreeMap::new();
        for key in ["content-type", "content-security-policy", "cache-control", "referrer-policy", "x-content-type-options", "content-disposition", "x-chapter-revision", "x-openbook-registry", "x-openbook-registry-time"] {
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
// Test fixture uses the exact production dispatcher but substitutes only the
// remote catalog server in library tests; the mobile router has no listener.
#[cfg(test)]
pub(crate) async fn test_catalog_json(router: Router, input: serde_json::Value, mutation: bool) -> Result<(u16, serde_json::Value), String> {
    let response = dispatch(router, &serde_json::to_vec(&input).unwrap(), Mode::Catalog, mutation).await?;
    let body = STANDARD.decode(response.body_b64).map_err(|_| "invalid response body")?;
    let json = serde_json::from_slice(&body).map_err(|_| "invalid JSON response")?;
    Ok((response.status, json))
}

mod transfer;
struct Running { rt: Runtime, router: Router, mode: Mode, transfer: Option<Mutex<transfer::Transfer>> }
static RUNNING: OnceLock<RwLock<Option<Running>>> = OnceLock::new();
fn running() -> &'static RwLock<Option<Running>> { RUNNING.get_or_init(|| RwLock::new(None)) }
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
    start(root, Mode::Sample)
}
/// Native opt-in only; do not use until main-frame transport, consent and storage are verified.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_ipc_start_catalog(root: *const c_char) -> *mut c_char {
    start(root, Mode::Catalog)
}
fn start(root: *const c_char, mode: Mode) -> *mut c_char {
    ffi_result(std::panic::catch_unwind(|| {
        if root.is_null() { return Err("missing sandbox".into()) }
        let root = Path::new(unsafe { CStr::from_ptr(root) }.to_str().map_err(|_| "invalid UTF8 sandbox")?);
        if !root.is_absolute() { return Err("sandbox must be absolute".into()) }
        let mut slot = running().write().map_err(|_| "adapter unavailable")?;
        if slot.is_some() { return Err("adapter already started".into()) }
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().map_err(|_| "runtime startup failed")?;
        if mode == Mode::Catalog { crate::mobile_sandbox::install_web(root).map_err(|_| "bundled UI unavailable")?; }
        let state = (if mode == Mode::Catalog { make_catalog_state(root) } else { make_state(root) }).map_err(|_| "sandbox init failed")?;
        let transfer = if mode==Mode::Catalog {Some(Mutex::new(transfer::Transfer::new(root).map_err(|_| "staging unavailable")?))} else {None};
        *slot = Some(Running { rt, router: build_router(state), mode, transfer });
        Ok(serde_json::json!({"transport":"native-ipc","protocol":1,"catalog":mode == Mode::Catalog}))
    }))
}
/// ptr must point to len readable bytes. Offload from native UI thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_ipc_request(ptr: *const u8, len: usize) -> *mut c_char {
    request(ptr, len, false)
}
/// Native consent-gated mutation entry point, NEVER a generic WebView URL handler.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ob_ipc_mutation(ptr: *const u8, len: usize) -> *mut c_char {
    request(ptr, len, true)
}
fn request(ptr: *const u8, len: usize, allow_mutation: bool) -> *mut c_char {
    ffi_result(std::panic::catch_unwind(|| {
        if ptr.is_null() || len > MAX_INPUT { return Err("request too large or missing".into()) }
        let input = unsafe { std::slice::from_raw_parts(ptr, len) };
        let slot = running().read().map_err(|_| "adapter unavailable")?;
        let r = slot.as_ref().ok_or("adapter not started")?;
        if allow_mutation && let Some(transfer) = &r.transfer {
            let v: IpcRequest = serde_json::from_slice(input).map_err(|_| "invalid request")?;
            if v.path.get(1).is_some_and(|s|s=="transfer") {
                let out = transfer.lock().map_err(|_| "transfer unavailable")?.handle(v);
                return serde_json::to_value(out).map_err(|_| "response serialization failed".into());
            }
        }
        let out = r.rt.block_on(dispatch(r.router.clone(), input, r.mode, allow_mutation))?;
        serde_json::to_value(out).map_err(|_| "response serialization failed".into())
    }))
}
#[unsafe(no_mangle)]
pub extern "C" fn ob_ipc_health() -> bool {
    std::panic::catch_unwind(|| running().read().map(|s| s.is_some()).unwrap_or(false)).unwrap_or(false)
}
#[unsafe(no_mangle)]
pub extern "C" fn ob_ipc_stop() -> bool {
    std::panic::catch_unwind(|| {
        let Ok(mut slot) = running().write() else { return false };
        if let Some(Running { rt, router, .. }) = slot.take() { drop(router); rt.shutdown_timeout(Duration::from_secs(2)); }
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
        dispatch(router.clone(), &serde_json::to_vec(&input).unwrap(), Mode::Sample, false).await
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
        let large = vec![b' '; MAX_INPUT + 1]; assert!(dispatch(router.clone(), &large, Mode::Sample, false).await.is_err());
        let r = invoke(&router, serde_json::json!({"method":"GET","path":["web","missing.js"]})).await.unwrap(); assert_eq!(r.status, 404);
        fs::write(dir.path().join("web/oversized.bin"), vec![0u8; MAX_OUTPUT + 1]).unwrap();
        assert!(invoke(&router, serde_json::json!({"method":"GET","path":["web","oversized.bin"]})).await.is_err());
    }
    #[tokio::test]
    async fn catalog_opt_in_reuses_private_registry_and_consent_gate() {
        let dir = fixture();
        let state = make_catalog_state(dir.path()).unwrap();
        let router = build_router(state);
        let invoke = |input: serde_json::Value, mode, mutation| {
            let router = router.clone();
            async move { dispatch(router, &serde_json::to_vec(&input).unwrap(), mode, mutation).await }
        };
        let list = serde_json::json!({"method":"GET","path":["api","libraries"]});
        assert!(invoke(list.clone(), Mode::Sample, false).await.is_err());
        let before = invoke(list.clone(), Mode::Catalog, false).await.unwrap();
        assert_eq!(before.status, 200);
        let before: serde_json::Value = serde_json::from_slice(&STANDARD.decode(before.body_b64).unwrap()).unwrap();
        assert!(before["sources"].as_array().unwrap().iter().any(|source| source["kind"] == "official"));
        let input = serde_json::json!({"name":"Test catalog","url":"https://example.org/catalog.json"});
        let add = serde_json::json!({"method":"POST","path":["api","libraries"],"body_b64":STANDARD.encode(input.to_string())});
        assert!(invoke(add.clone(), Mode::Catalog, false).await.is_err());
        assert!(invoke(add.clone(), Mode::Sample, true).await.is_err());
        let added = invoke(add, Mode::Catalog, true).await.unwrap();
        assert_eq!(added.status, 200);
        let added: serde_json::Value = serde_json::from_slice(&STANDARD.decode(added.body_b64).unwrap()).unwrap();
        let id = added["id"].as_str().unwrap();
        let query = serde_json::json!({"method":"GET","path":["api","libraries",id,"catalog"],"query":{"q":"中文 & ?","page":"0"}});
        let catalog = invoke(query, Mode::Catalog, false).await.unwrap();
        assert_eq!(catalog.status, 200);
        let listing = invoke(list.clone(), Mode::Catalog, false).await.unwrap();
        let listing: serde_json::Value = serde_json::from_slice(&STANDARD.decode(listing.body_b64).unwrap()).unwrap();
        assert!(listing["sources"].as_array().unwrap().iter().any(|source| source["id"] == id));
        let remove = serde_json::json!({"method":"DELETE","path":["api","libraries",id]});
        assert!(invoke(remove.clone(), Mode::Catalog, false).await.is_err());
        assert_eq!(invoke(remove, Mode::Catalog, true).await.unwrap().status, 200);
        let after = invoke(list, Mode::Catalog, false).await.unwrap();
        let after: serde_json::Value = serde_json::from_slice(&STANDARD.decode(after.body_b64).unwrap()).unwrap();
        assert!(after["sources"].as_array().unwrap().iter().any(|source| source["kind"] == "official"));
        assert!(!after["sources"].as_array().unwrap().iter().any(|source| source["id"] == id));
    }
    #[test]
    fn catalog_rejects_noncontract_paths_queries_and_payloads() {
        let id = "a".repeat(64);
        for (v, mutation) in [
            (serde_json::json!({"method":"POST","path":["api","login"],"body_b64":"e30="}), true),
            (serde_json::json!({"method":"GET","path":["api","public-library","catalog.json"]}), false),
            (serde_json::json!({"method":"GET","path":["api","search"],"query":{"mode":"semantic"}}), false),
            (serde_json::json!({"method":"GET","path":["api","libraries",id,"catalog"],"query":{"url":"https://evil.org"}}), false),
            (serde_json::json!({"method":"GET","path":["api","libraries",id,"catalog"],"query":{"page":"10001"}}), false),
            (serde_json::json!({"method":"POST","path":["api","libraries",id,"catalog"],"body_b64":"e30="}), true),
            (serde_json::json!({"method":"POST","path":["api","libraries"],"body_b64":"e30="}), true),
            (serde_json::json!({"method":"POST","path":["api","libraries",id,"books","book"],"body_b64":"e30="}), true),
            (serde_json::json!({"method":"DELETE","path":["api","libraries","copies","book"]}), true),
            (serde_json::json!({"method":"DELETE","path":["api","book","sample"]}), true),
        ] { assert!(request_for(serde_json::from_value(v).unwrap(), Mode::Catalog, mutation).is_err()); }
    }
    #[tokio::test]
    async fn mobile_companion_is_consent_only_and_rejects_tool_inputs_before_network() {
        use serde_json::json;
        let payload=|url:&str|json!({
            "llm":{"base_url":url,"api_key":"fixture","model":"fixture"},
            "messages":[{"role":"user","content":"question"}]
        });
        let packet=|operation:&str, body:serde_json::Value|json!({
            "method":"POST","path":["api","ai",operation],"body_b64":STANDARD.encode(body.to_string())
        });
        let good=payload("https://example.invalid/v1");
        for (op,body,mode,consent) in [
            ("chat",good.clone(),Mode::Sample,true),
            ("chat",good.clone(),Mode::Catalog,false),
            ("deep-research",good.clone(),Mode::Catalog,true),
            ("chat",payload("http://localhost"),Mode::Catalog,true),
            ("test",payload("https://user@example.org"),Mode::Catalog,true),
            ("test",payload("https://example.org/?token=forbidden"),Mode::Catalog,true),
        ] {
            assert!(request_for(serde_json::from_value(packet(op,body)).unwrap(),mode,consent).is_err());
        }
        let dir=fixture();
        let router=build_router(make_catalog_state(dir.path()).unwrap());
        let mut with_search=good;
        with_search["search"]=json!({"provider":"fixture","api_key":"fixture"});
        let (status,data)=test_catalog_json(router,packet("chat",with_search),true).await.unwrap();
        assert_eq!(status,400);
        assert!(data["detail"].as_str().unwrap().contains("所选阅读上下文"));
    }
    #[cfg(unix)]
    #[test]
    fn sandbox_symlink_rejected() {
        use std::os::unix::fs::symlink; let root = fixture(); let other = tempfile::tempdir().unwrap();
        symlink(other.path(), root.path().join("web/escape")).unwrap(); assert!(make_state(root.path()).is_err());
    }
}
