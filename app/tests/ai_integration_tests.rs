use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, State as AxumState};
use axum::http::{HeaderValue, Method, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::post;
use http_body_util::BodyExt;
use openbook_server::auth::set_password;
use openbook_server::store::{atomic_write_json, import_site_book};
use openbook_server::vector::{Embedder, EmbedderInfo, l2_normalize, slugify_model};
use openbook_server::{AppConfig, AppState, build_router};
use serde_json::{Value, json};
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tower::ServiceExt;

/// Serializes tests that toggle `OBL_ALLOW_LOCAL_LLM` in process environment.
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvLocalGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev: Option<String>,
}

impl EnvLocalGuard {
    fn set(val: Option<&str>) -> Self {
        let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var("OBL_ALLOW_LOCAL_LLM").ok();
        match val {
            Some(v) => unsafe { std::env::set_var("OBL_ALLOW_LOCAL_LLM", v) },
            None => unsafe { std::env::remove_var("OBL_ALLOW_LOCAL_LLM") },
        }
        Self { _lock: lock, prev }
    }
}

impl Drop for EnvLocalGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => unsafe { std::env::set_var("OBL_ALLOW_LOCAL_LLM", v) },
            None => unsafe { std::env::remove_var("OBL_ALLOW_LOCAL_LLM") },
        }
    }
}

struct MockEmbedder;

impl MockEmbedder {
    fn vec_for(text: &str) -> Vec<f32> {
        let low = text.to_lowercase();
        let mut v = if low.contains("辩证") || low.contains("黑格尔") || low.contains("dialectic") {
            vec![1.0, 0.0, 0.0, 0.0]
        } else if low.contains("一致性") || low.contains("consensus") || low.contains("raft") {
            vec![0.0, 1.0, 0.0, 0.0]
        } else if low.contains("secret_unpublished") || low.contains("机密草稿") {
            vec![0.0, 0.0, 1.0, 0.0]
        } else {
            vec![0.5, 0.5, 0.0, 0.0]
        };
        l2_normalize(&mut v);
        v
    }
}

impl Embedder for MockEmbedder {
    fn info(&self) -> EmbedderInfo {
        EmbedderInfo {
            provider: "mock".to_string(),
            model: "ai-test-embed".to_string(),
            model_slug: slugify_model("mock", "ai-test-embed"),
            dimensions: 4,
        }
    }
    fn min_score(&self) -> f32 {
        0.3
    }
    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts.iter().map(|t| Self::vec_for(t)).collect())
    }
    fn embed_query(&self, query: &str) -> Result<Vec<f32>, String> {
        Ok(Self::vec_for(query))
    }
}

struct AiTestEnv {
    _tmp: TempDir,
    data_dir: PathBuf,
    books_dir: PathBuf,
    workspace_dir: PathBuf,
    web_dir: PathBuf,
}

impl AiTestEnv {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let data_dir = root.join("data");
        let books_dir = data_dir.join("books");
        let workspace_dir = root.join("openbook-library");
        let web_dir = root.join("web");
        fs::create_dir_all(&books_dir).unwrap();
        fs::create_dir_all(&workspace_dir).unwrap();
        fs::create_dir_all(&web_dir).unwrap();
        fs::write(web_dir.join("index.html"), "<!doctype html><title>OpenBook</title>").unwrap();
        fs::write(web_dir.join("offline-worker.js"), "// sw").unwrap();
        Self {
            _tmp: tmp,
            data_dir,
            books_dir,
            workspace_dir,
            web_dir,
        }
    }

    fn state(&self, site_only: bool) -> Arc<AppState> {
        let mut state = AppState::from_config(AppConfig {
            app_root: self._tmp.path().to_path_buf(),
            web_dir: self.web_dir.clone(),
            data_dir: self.data_dir.clone(),
            books_dir: self.books_dir.clone(),
            workspace: if site_only {
                None
            } else {
                Some(self.workspace_dir.clone())
            },
            direct: false,
            embedder: Some(Arc::new(MockEmbedder)),
            vector_readonly: false,
        });
        let config = Arc::get_mut(&mut state).unwrap();
        config.ai_enabled = true;
        config.ai_private_local_mode = true;
        state
    }

    fn add_local_book(
        &self,
        folder_name: &str,
        project_json: Value,
        chapters: &[(&str, Value)],
        translations: &[(&str, &str, Value)],
    ) -> PathBuf {
        let dir = self.workspace_dir.join(folder_name);
        let orig_dir = dir.join("数据").join("原文");
        fs::create_dir_all(&orig_dir).unwrap();
        atomic_write_json(&dir.join("数据").join("项目.json"), &project_json).unwrap();
        for (cid, blocks) in chapters {
            atomic_write_json(&orig_dir.join(format!("{}.json", cid)), blocks).unwrap();
        }
        for (ed, cid, tr) in translations {
            let ed_dir = dir.join("数据/译文/zh").join(ed);
            fs::create_dir_all(&ed_dir).unwrap();
            atomic_write_json(&ed_dir.join(format!("{}.json", cid)), tr).unwrap();
        }
        dir
    }
}

async fn send_req(
    app: &Router,
    method: Method,
    uri: &str,
    body: Body,
    content_type: Option<&str>,
    extra_headers: &[(&str, &str)],
    peer: SocketAddr,
) -> (StatusCode, Vec<u8>) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, if peer.ip().is_loopback() { "127.0.0.1:8797" } else { "openbook.example.com" });
    if let Some(ct) = content_type {
        b = b.header(header::CONTENT_TYPE, ct);
    }
    b = b.header("x-obl", "1");
    for (k, v) in extra_headers {
        b = b.header(*k, *v);
    }
    let mut req = b.body(body).unwrap();
    req.extensions_mut().insert(ConnectInfo(peer));
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, bytes)
}

async fn req_json(
    app: &Router,
    method: Method,
    uri: &str,
    payload: Option<Value>,
    extra_headers: &[(&str, &str)],
    peer: SocketAddr,
) -> (StatusCode, Value) {
    let body = match payload {
        Some(v) => Body::from(serde_json::to_vec(&v).unwrap()),
        None => Body::empty(),
    };
    let (st, bytes) = send_req(
        app,
        method,
        uri,
        body,
        Some("application/json"),
        extra_headers,
        peer,
    )
    .await;
    let val = serde_json::from_slice(&bytes).unwrap_or(json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (st, val)
}

fn local_peer() -> SocketAddr {
    "127.0.0.1:41234".parse().unwrap()
}

fn remote_peer() -> SocketAddr {
    "203.0.113.42:51234".parse().unwrap()
}

#[tokio::test]
async fn test_ai_routes_disabled_by_default() {
    let env = AiTestEnv::new();
    let mut state = env.state(true);
    Arc::get_mut(&mut state).unwrap().ai_enabled = false;
    let app = build_router(state);
    let (status, _) = req_json(&app, Method::POST, "/api/ai/test", Some(json!({})), &[], remote_peer()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send_req(&app, Method::GET, "/api/ai/download/token", Body::empty(), None, &[], remote_peer()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_ai_public_document_requests_refused() {
    let env = AiTestEnv::new();
    let mut state = env.state(true);
    Arc::get_mut(&mut state).unwrap().ai_private_local_mode = false;
    let app = build_router(state);
    let (status, _) = send_req(&app, Method::POST, "/api/ai/extract-file?filename=x.pdf", Body::from("bad pdf"), None, &[], local_peer()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = req_json(&app, Method::POST, "/api/ai/export", Some(json!({"format":"md","title":"t","markdown_content":"x","filename":"x"})), &[], remote_peer()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_ai_ssrf_blocks_private_loopback_metadata_and_http_redirects() {
    let env = AiTestEnv::new();
    let app = build_router(env.state(true));

    // Part 1: Without OBL_ALLOW_LOCAL_LLM, all loopback / private / metadata / plain-HTTP targets are blocked.
    {
        let _guard = EnvLocalGuard::set(None);
        for target in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:11434/v1",
            "http://169.254.169.254/latest/meta-data",
            "https://10.0.0.1/v1",
            "https://192.168.1.1/v1",
            "https://172.16.0.1/v1",
            "https://[::ffff:127.0.0.1]/v1",
            "http://api.openai.com/v1",
        ] {
            let (st, body) = req_json(
                &app,
                Method::POST,
                "/api/ai/test",
                Some(json!({
                    "llm": {
                        "base_url": target,
                        "api_key": "sk-test-ssrf",
                        "model": "test-model"
                    }
                })),
                &[],
                remote_peer(),
            )
            .await;
            assert!(
                st == StatusCode::FORBIDDEN || st == StatusCode::BAD_REQUEST,
                "Expected SSRF rejection for {}, got {} {:?}",
                target,
                st,
                body
            );
        }
    }

    // Part 2: Even when OBL_ALLOW_LOCAL_LLM=1, HTTP 302 redirects are NEVER followed.
    {
        let _guard = EnvLocalGuard::set(Some("1"));
        let redirect_app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                (
                    StatusCode::FOUND,
                    [(header::LOCATION, HeaderValue::from_static("http://169.254.169.254/latest/meta-data"))],
                )
                    .into_response()
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, redirect_app).await;
        });

        let (st, body) = req_json(
            &app,
            Method::POST,
            "/api/ai/test",
            Some(json!({
                "llm": {
                    "base_url": format!("http://{}/v1", addr),
                    "api_key": "sk-redirect",
                    "model": "mock"
                }
            })),
            &[],
            local_peer(),
        )
        .await;
        srv.abort();
        assert_eq!(st, StatusCode::FORBIDDEN, "302 redirect must be blocked: {:?}", body);
        let detail = body["detail"].as_str().unwrap_or("");
        assert!(detail.contains("重定向"), "Expected Chinese redirect refusal, got: {}", detail);
    }
}

#[tokio::test]
async fn test_ai_doc_io_export_download_and_extract_roundtrip() {
    let env = AiTestEnv::new();
    let app = build_router(env.state(true));
    let md_body = "# 开放书库研究笔记\n\n## 核心概念\n\n辩证法探讨存在与虚无的统一（Dialectics & Synthesis）。\n\n- 论点一：历史脉络清晰\n- 论点二：中英双语对照准确\n";

    // 1. Export & download .md, .docx, .pdf
    for (fmt, expected_ext) in [("md", "md"), ("docx", "docx"), ("pdf", "pdf")] {
        let (st, meta) = req_json(
            &app,
            Method::POST,
            "/api/ai/export",
            Some(json!({
                "filename": "研究笔记",
                "format": fmt,
                "title": "开放书库研究笔记",
                "markdown_content": md_body
            })),
            &[],
            local_peer(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "export {} failed: {:?}", fmt, meta);
        assert_eq!(meta["format"], expected_ext);
        let dl_url = meta["download_url"].as_str().unwrap();
        assert!(dl_url.starts_with("/api/ai/download/"));

        let (dl_st, dl_bytes) = send_req(
            &app,
            Method::GET,
            dl_url,
            Body::empty(),
            None,
            &[],
            local_peer(),
        )
        .await;
        assert_eq!(dl_st, StatusCode::OK);
        assert!(!dl_bytes.is_empty());

        if fmt == "pdf" {
            assert!(dl_bytes.starts_with(b"%PDF-"));
        } else if fmt == "docx" {
            assert!(dl_bytes.starts_with(b"PK\x03\x04"));
        }

        // Roundtrip extraction via POST /api/ai/extract-file
        let (ext_st, ext_raw) = send_req(
            &app,
            Method::POST,
            &format!("/api/ai/extract-file?filename=roundtrip.{}", expected_ext),
            Body::from(dl_bytes),
            Some("application/octet-stream"),
            &[],
            local_peer(),
        )
        .await;
        let ext_json: Value = serde_json::from_slice(&ext_raw).unwrap();
        assert_eq!(ext_st, StatusCode::OK, "extract {} failed: {:?}", fmt, ext_json);
        let extracted = ext_json["text"].as_str().unwrap();
        assert!(
            extracted.contains("辩证法") && extracted.contains("Dialectics"),
            "Roundtrip {} text missing Chinese/English content: {}",
            fmt,
            extracted
        );
    }

    // 1b. /api/ai/extract alias accepts plain UTF-8 Markdown too
    let (alias_st, alias_raw) = send_req(
        &app,
        Method::POST,
        "/api/ai/extract?filename=alias.md",
        Body::from("# 别名测试

支持 extract 路由。"),
        Some("application/octet-stream"),
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(alias_st, StatusCode::OK);
    let alias_json: Value = serde_json::from_slice(&alias_raw).unwrap();
    assert!(alias_json["text"].as_str().unwrap_or("").contains("别名测试"));

    // 2. Unknown download token -> 404
    let (st_404, _) = send_req(
        &app,
        Method::GET,
        "/api/ai/download/nonexistent-token-12345",
        Body::empty(),
        None,
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);

    // 3. Scanned/empty-text PDF -> 400 with Chinese OCR guidance
    let empty_pdf = b"%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer << /Size 4 /Root 1 0 R >>\nstartxref\n186\n%%EOF\n";
    let (st_scan, scan_raw) = send_req(
        &app,
        Method::POST,
        "/api/ai/extract-file?filename=scan.pdf",
        Body::from(empty_pdf.as_slice()),
        Some("application/octet-stream"),
        &[],
        local_peer(),
    )
    .await;
    let scan_json: Value = serde_json::from_slice(&scan_raw).unwrap();
    assert_eq!(st_scan, StatusCode::BAD_REQUEST);
    assert!(scan_json["detail"].as_str().unwrap_or("").contains("OCR"));
}

#[derive(Default)]
struct MockAiState {
    chat_requests: Mutex<Vec<Value>>,
    tavily_calls: AtomicUsize,
}

async fn spawn_mock_openai_and_tavily() -> (SocketAddr, Arc<MockAiState>, tokio::task::JoinHandle<()>) {
    let st = Arc::new(MockAiState::default());

    let mock_router = Router::new()
        .route(
            "/v1/chat/completions",
            post(|AxumState(st): AxumState<Arc<MockAiState>>, axum::Json(body): axum::Json<Value>| async move {
                let mut log = st.chat_requests.lock().unwrap();
                log.push(body.clone());
                drop(log);

                let msgs = body["messages"].as_array().cloned().unwrap_or_default();
                let last_role = msgs.last().and_then(|m| m["role"].as_str()).unwrap_or("");
                let user_text = msgs
                    .iter()
                    .find(|m| m["role"] == "user")
                    .and_then(|m| m["content"].as_str())
                    .unwrap_or("");

                // 1. Connection test probe
                if user_text == "Reply with OK only." {
                    return axum::Json(json!({
                        "choices": [{ "message": { "role": "assistant", "content": "OK" } }]
                    }));
                }

                // 2. Deep research stages (identified by system/user prompt structure)
                let sys_text = msgs
                    .first()
                    .and_then(|m| m["content"].as_str())
                    .unwrap_or("");
                if sys_text.contains("学术研究规划专家") {
                    return axum::Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": r#"{"sub_questions":[{"question":"辩证法的历史起点是什么？","queries":["辩证法","黑格尔"]},{"question":"对立面统一的逻辑结构是什么？","queries":["对立面","Dialectic"]}]}"#
                            }
                        }]
                    }));
                }
                if sys_text.contains("学术审稿人") {
                    return axum::Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": r#"{"gaps":[{"reason":"补充英文原文引证","queries":["Dialectic"]}]}"#
                            }
                        }]
                    }));
                }
                if sys_text.contains("NotebookLM") || sys_text.contains("长文深度研究报告") {
                    // Extract first real citation marker present in prompt to echo a verified citation!
                    let cite = user_text
                        .find("[[cite:")
                        .and_then(|s| user_text[s..].find("]]").map(|e| &user_text[s..s + e + 2]))
                        .unwrap_or("");
                    return axum::Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": format!("## 深度研究综述\n\n结合所选书库原文与参考附件，核心证据表明思想脉络相互呼应 {}。\n\n### 核心发现\n\n1. 原文与译文保持概念一致 {}。\n2. 附件材料进一步补充了历史背景。", cite, cite)
                            }
                        }]
                    }));
                }

                // 3. Companion Chat multi-turn tool loop
                let has_tools = body["tools"].as_array().is_some_and(|a| !a.is_empty());
                if user_text.contains("FULL_TOOL_LOOP") && has_tools && last_role == "user" {
                    let mut calls = vec![
                        json!({
                            "id": "call_1",
                            "type": "function",
                            "function": {
                                "name": "search_book",
                                "arguments": r#"{"query":"辩证法","mode":"exact","limit":4}"#
                            }
                        }),
                        json!({
                            "id": "call_2",
                            "type": "function",
                            "function": {
                                "name": "create_file",
                                "arguments": r##"{"filename":"辩证法伴读摘要","format":"docx","title":"辩证法伴读摘要","markdown_content":"# 辩证法摘要\n\n辩证法强调对立面的统一。"}"##
                            }
                        }),
                    ];
                    // If web_search tool was offered, invoke it too!
                    let web_offered = body["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["function"]["name"] == "web_search");
                    if web_offered {
                        calls.push(json!({
                            "id": "call_3",
                            "type": "function",
                            "function": {
                                "name": "web_search",
                                "arguments": r#"{"query":"Hegel dialectics overview","max_results":2}"#
                            }
                        }));
                    }
                    return axum::Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": null,
                                "tool_calls": calls
                            }
                        }]
                    }));
                }

                // Visibility isolation test trigger
                if user_text.contains("CHECK_VISIBILITY") && has_tools && last_role == "user" {
                    return axum::Json(json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": null,
                                "tool_calls": [
                                    {
                                        "id": "vis_1",
                                        "type": "function",
                                        "function": {
                                            "name": "list_books",
                                            "arguments": "{}"
                                        }
                                    },
                                    {
                                        "id": "vis_2",
                                        "type": "function",
                                        "function": {
                                            "name": "search_book",
                                            "arguments": r#"{"query":"TOP_SECRET_UNPUBLISHED_MARKER_42","mode":"exact"}"#
                                        }
                                    }
                                ]
                            }
                        }]
                    }));
                }

                // Second round after tool results -> echo tool summary + verified citation if present
                let tool_outputs: String = msgs
                    .iter()
                    .filter(|m| m["role"] == "tool")
                    .filter_map(|m| m["content"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let cite = tool_outputs
                    .find("[[cite:")
                    .and_then(|s| tool_outputs[s..].find("]]").map(|e| &tool_outputs[s..s + e + 2]))
                    .unwrap_or("");
                axum::Json(json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": format!("已完成检索与整理 {}。\n\n工具回执摘要：{}", cite, tool_outputs.chars().take(260).collect::<String>())
                        }
                    }]
                }))
            }),
        )
        .route(
            "/search",
            post(|AxumState(st): AxumState<Arc<MockAiState>>, axum::Json(_body): axum::Json<Value>| async move {
                st.tavily_calls.fetch_add(1, Ordering::SeqCst);
                axum::Json(json!({
                    "results": [
                        {
                            "title": "Stanford Encyclopedia: Hegel's Dialectics",
                            "url": "https://plato.stanford.edu/entries/hegel-dialectics/",
                            "content": "Hegel's dialectics refers to the particular dialectical method of argument."
                        }
                    ]
                }))
            }),
        )
        .with_state(st.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });
    (addr, st, handle)
}

#[tokio::test]
async fn structured_reading_context_keeps_exact_fields_and_rejects_oversize() {
    let _guard = EnvLocalGuard::set(Some("1"));
    let (mock_addr, mock_state, mock_srv) = spawn_mock_openai_and_tavily().await;
    let env = AiTestEnv::new();
    env.add_local_book(
        "context-book",
        json!({"title":"context-book","author":"Test","tags":[], "source_language":"en", "edition_languages":{"V1":"zh", "V2":"zh"}}),
        &[("C001", json!([{"id":"C001-B0001","kind":"paragraph","text":"Full original secret"}]))],
        &[("V1","C001",json!({"C001-B0001":"完整的当前译文"})),
          ("V2","C001",json!({"C001-B0001":"另一中文版本的对应段"}))],
    );
    let app = build_router(env.state(false));
    let (status, books)=req_json(&app,Method::GET,"/api/books",None,&[],local_peer()).await;
    assert_eq!(status,StatusCode::OK);
    let book_id=books.as_array().and_then(|b| b.first()).and_then(|b| b["id"].as_str())
        .or_else(|| books["books"].as_array().and_then(|b| b.first()).and_then(|b| b["id"].as_str()))
        .expect("visible fixture book");
    let base = json!({
        "llm":{"base_url":format!("http://{}/v1",mock_addr),"api_key":"sk-test","model":"mock"},
        "book_id":book_id,"chapter_id":"C001",
        "selected_text":"LEGACY_MUST_NOT_APPEAR",
        "messages":[{"role":"user","content":"简单打个招呼"}],
        "context":{"edition":"V1","selection":"部分译文","selection_language":"translation","blocks":[
            {"chapter_id":"C001","block_id":"C001-B0001","language":"translation","edition":"V1","paragraph":"完整的当前译文","reference":"Full original secret"}
        ]}
    });
    for mask in 0..8 {
        let mut req=base.clone();
        if mask & 1 == 0 {
            let obj=req["context"].as_object_mut().unwrap();obj.remove("selection");obj.remove("selection_language");
        }
        for (bit,key) in [(2,"paragraph"),(4,"reference")] {
            if mask & bit == 0 {
                req["context"]["blocks"][0].as_object_mut().unwrap().remove(key);
            }
        }
        let expected=req["context"].clone();
        let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(req),&[],local_peer()).await;
        assert_eq!(status,StatusCode::OK,"{:?}",body);
        let calls=mock_state.chat_requests.lock().unwrap();
        let sys=calls.last().unwrap()["messages"][0]["content"].as_str().unwrap();
        assert!(sys.contains("C001-B0001"));
        assert!(!sys.contains("LEGACY_MUST_NOT_APPEAR"));
        let actual:Value=serde_json::from_str(sys.lines().last().unwrap()).unwrap();
        assert_eq!(actual,expected,"mask {mask}");
    }
    // Reference is a reading-version choice, not necessarily a different language.
    // Its metadata describes only the reference text that is actually attached.
    let mut same_language=base.clone();
    same_language["context"]["blocks"][0]["reference"]=json!("另一中文版本的对应段");
    same_language["context"]["blocks"][0]["reference_edition"]=json!("V2");
    let expected=same_language["context"].clone();
    let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(same_language.clone()),&[],local_peer()).await;
    assert_eq!(status,StatusCode::OK,"{:?}",body);
    {
        let calls=mock_state.chat_requests.lock().unwrap();
        let sys=calls.last().unwrap()["messages"][0]["content"].as_str().unwrap();
        assert!(sys.contains("不一定是另一语言") && sys.contains("reference_edition"));
        assert!(!sys.contains("Full original secret"));
        let actual:Value=serde_json::from_str(sys.lines().last().unwrap()).unwrap();
        assert_eq!(actual,expected);
    }
    let before=mock_state.chat_requests.lock().unwrap().len();
    let mut invalid=same_language.clone();
    invalid["context"]["blocks"][0]["reference_edition"]=json!("译".repeat(257));
    let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(invalid),&[],local_peer()).await;
    assert_eq!(status,StatusCode::BAD_REQUEST,"{:?}",body);
    same_language["context"]["blocks"][0].as_object_mut().unwrap().remove("reference");
    let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(same_language),&[],local_peer()).await;
    assert_eq!(status,StatusCode::BAD_REQUEST,"{:?}",body);
    assert_eq!(before,mock_state.chat_requests.lock().unwrap().len());

    let mut legacy=base.clone();
    legacy.as_object_mut().unwrap().remove("context");
    let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(legacy),&[],local_peer()).await;
    assert_eq!(status,StatusCode::OK,"{:?}",body);
    assert!(mock_state.chat_requests.lock().unwrap().last().unwrap()["messages"][0]["content"].as_str().unwrap().contains("LEGACY_MUST_NOT_APPEAR"));
    let mut long=base.clone();
    long["context"]["blocks"][0]["paragraph"]=json!(format!("{}PARAGRAPH_END","甲".repeat(3000)));
    long["context"]["blocks"][0]["reference"]=json!(format!("{}REFERENCE_END","乙".repeat(3000)));
    let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(long),&[],local_peer()).await;
    assert_eq!(status,StatusCode::OK,"{:?}",body);
    {
        let calls=mock_state.chat_requests.lock().unwrap();
        let sys=calls.last().unwrap()["messages"][0]["content"].as_str().unwrap();
        assert!(sys.contains("PARAGRAPH_END") && sys.contains("REFERENCE_END"));
    }
    let before=mock_state.chat_requests.lock().unwrap().len();
    let mut too_big=base;
    too_big["context"]["blocks"][0]["reference"]=json!("甲".repeat(16001));
    let (status, body)=req_json(&app,Method::POST,"/api/ai/chat",Some(too_big),&[],local_peer()).await;
    assert_eq!(status,StatusCode::BAD_REQUEST,"{:?}",body);
    assert_eq!(before,mock_state.chat_requests.lock().unwrap().len());
    mock_srv.abort();
}

#[tokio::test]
async fn test_ai_companion_multiturn_tools_search_and_file_creation() {
    let _guard = EnvLocalGuard::set(Some("1"));
    let (mock_addr, mock_state, mock_srv) = spawn_mock_openai_and_tavily().await;

    let env = AiTestEnv::new();
    env.add_local_book(
        "辩证法导论",
        json!({"title": "辩证法导论", "author": "黑格尔", "tags": ["哲学"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Chapter 1: Dialectics"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Dialectics reconciles being and nothingness into becoming."}
            ]),
        )],
        &[(
            "V1",
            "C001",
            json!({
                "C001-B0001": "第一章 辩证法",
                "C001-B0002": "辩证法将存在与虚无统一于变易之中。"
            }),
        )],
    );
    let app = build_router(env.state(false));

    // 1. /api/ai/test works against mock LLM
    let (st_test, body_test) = req_json(
        &app,
        Method::POST,
        "/api/ai/test",
        Some(json!({
            "llm": {
                "base_url": format!("http://{}/v1", mock_addr),
                "api_key": "sk-mock-secret",
                "model": "mock-gpt",
                "native_web_search": "qwen"
            }
        })),
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(st_test, StatusCode::OK, "test failed: {:?}", body_test);
    assert_eq!(body_test["ok"], true);

    // 2. Chat WITHOUT search.api_key: web_search tool MUST NOT be sent to LLM; native qwen preset injects enable_search
    let (st_no_web, body_no_web) = req_json(
        &app,
        Method::POST,
        "/api/ai/chat",
        Some(json!({
            "llm": {
                "base_url": format!("http://{}/v1", mock_addr),
                "api_key": "sk-mock-secret",
                "model": "qwen-plus",
                "native_web_search": "qwen"
            },
            "messages": [{"role": "user", "content": "简单打个招呼"}]
        })),
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(st_no_web, StatusCode::OK, "{:?}", body_no_web);
    {
        let reqs = mock_state.chat_requests.lock().unwrap();
        let last = reqs.last().unwrap();
        assert_eq!(last["enable_search"], true, "qwen preset must inject enable_search");
        let tool_names: Vec<&str> = last["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        assert!(!tool_names.contains(&"web_search"), "web_search must NOT be offered without Search API Key");
    }

    // 3. Chat WITH search.api_key -> full multi-turn loop: search_book + web_search + create_file + citations!
    let (st_chat, body_chat) = req_json(
        &app,
        Method::POST,
        "/api/ai/chat",
        Some(json!({
            "llm": {
                "base_url": format!("http://{}/v1", mock_addr),
                "api_key": "sk-mock-secret",
                "model": "mock-gpt"
            },
            "search": {
                "provider": "tavily",
                "api_key": "tvly-mock-key",
                "base_url": format!("http://{}/search", mock_addr)
            },
            "messages": [{"role": "user", "content": "FULL_TOOL_LOOP 请检索辩证法并生成 Word 摘要"}]
        })),
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(st_chat, StatusCode::OK, "chat failed: {:?}", body_chat);
    assert_eq!(mock_state.tavily_calls.load(Ordering::SeqCst), 1, "mock Tavily should be called once");
    assert!(!body_chat["citations"].as_array().unwrap().is_empty(), "verified citations expected: {:?}", body_chat);
    let cited_bid = body_chat["citations"][0]["block_id"].as_str().unwrap_or("");
    assert!(cited_bid == "C001-B0001" || cited_bid == "C001-B0002", "unexpected cited block: {}", cited_bid);
    assert!(body_chat["tool_trace"].as_array().unwrap().len() >= 3);

    // Download generated .docx from create_file tool!
    let gen_files = body_chat["generated_files"].as_array().unwrap();
    assert_eq!(gen_files.len(), 1);
    let dl_url = gen_files[0]["download_url"].as_str().unwrap();
    let (dl_st, dl_bytes) = send_req(&app, Method::GET, dl_url, Body::empty(), None, &[], local_peer()).await;
    assert_eq!(dl_st, StatusCode::OK);
    assert!(dl_bytes.starts_with(b"PK\x03\x04"), "generated docx should be valid ZIP");

    mock_srv.abort();
}

#[tokio::test]
async fn test_ai_book_visibility_isolation_unpublished_draft_blocked() {
    let _guard = EnvLocalGuard::set(Some("1"));
    let (mock_addr, _mock_state, mock_srv) = spawn_mock_openai_and_tavily().await;

    let env = AiTestEnv::new();
    // Create 1 public site book and 1 unpublished draft site book
    let pub_src = env.add_local_book(
        "公开之书",
        json!({"title": "公开之书", "author": "公开作者", "tags": ["哲学"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "paragraph", "text": "Public readable philosophy paragraph."}
            ]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "这是一段公开可读的哲学段落。"}))],
    );
    let secret_src = env.add_local_book(
        "未上架机密草稿",
        json!({"title": "未上架机密草稿", "author": "内部", "tags": ["哲学"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "paragraph", "text": "TOP_SECRET_UNPUBLISHED_MARKER_42 confidential text"}
            ]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "TOP_SECRET_UNPUBLISHED_MARKER_42 机密未公开译文"}))],
    );

    import_site_book(
        &pub_src,
        &env.books_dir,
        &env.data_dir,
        "pub-book",
        "公开之书",
        "公开作者",
        "V1",
        "C001",
        0,
        true,
    )
    .unwrap();
    import_site_book(
        &secret_src,
        &env.books_dir,
        &env.data_dir,
        "secret-draft",
        "未上架机密草稿",
        "内部",
        "V1",
        "C001",
        1,
        false,
    )
    .unwrap();

    // Configure admin password for site-only server
    set_password(&env.data_dir.join("account.json"), "AdminPass123!").unwrap();
    let app = build_router(env.state(true));

    // 1. Visitor (unauthenticated) MUST NOT see secret-draft or its text!
    let (st_vis, body_vis) = req_json(
        &app,
        Method::POST,
        "/api/ai/chat",
        Some(json!({
            "llm": {
                "base_url": format!("http://{}/v1", mock_addr),
                "api_key": "sk-mock",
                "model": "mock-gpt"
            },
            "messages": [{"role": "user", "content": "CHECK_VISIBILITY"}]
        })),
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(st_vis, StatusCode::OK, "{:?}", body_vis);
    let vis_ans = body_vis["answer"].as_str().unwrap_or("");
    assert!(!vis_ans.contains("TOP_SECRET_UNPUBLISHED_MARKER_42"), "Unpublished text leaked to visitor: {}", vis_ans);
    assert!(!vis_ans.contains("未上架机密草稿"), "Unpublished book title leaked to visitor: {}", vis_ans);
    assert!(vis_ans.contains("公开之书"), "Public book should still be visible: {}", vis_ans);

    // 2. Admin login -> cookie -> admin CAN see secret-draft!
    let mut login_req = Request::builder()
        .method(Method::POST)
        .uri("/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-obl", "1")
        .body(Body::from(serde_json::to_vec(&json!({"password": "AdminPass123!"})).unwrap()))
        .unwrap();
    login_req.extensions_mut().insert(ConnectInfo(remote_peer()));
    let login_resp = app.clone().oneshot(login_req).await.unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let set_cookie = login_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let (st_adm, body_adm) = req_json(
        &app,
        Method::POST,
        "/api/ai/chat",
        Some(json!({
            "llm": {
                "base_url": format!("http://{}/v1", mock_addr),
                "api_key": "sk-mock",
                "model": "mock-gpt"
            },
            "messages": [{"role": "user", "content": "CHECK_VISIBILITY"}]
        })),
        &[("cookie", &set_cookie)],
        remote_peer(),
    )
    .await;
    assert_eq!(st_adm, StatusCode::OK, "{:?}", body_adm);
    let adm_ans = body_adm["answer"].as_str().unwrap_or("");
    assert!(adm_ans.contains("未上架机密草稿"), "Admin should see draft book: {}", adm_ans);

    mock_srv.abort();
}

#[tokio::test]
async fn test_ai_deep_research_four_stages_sse_and_json_with_attachments() {
    let _guard = EnvLocalGuard::set(Some("1"));
    let (mock_addr, _mock_state, mock_srv) = spawn_mock_openai_and_tavily().await;

    let env = AiTestEnv::new();
    env.add_local_book(
        "辩证法简论",
        json!({"title": "辩证法简论", "author": "黑格尔", "tags": ["哲学"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Introduction"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Dialectic reveals unity of opposites."}
            ]),
        )],
        &[(
            "V1",
            "C001",
            json!({"C001-B0001": "导论", "C001-B0002": "辩证法揭示对立面的统一。"}),
        )],
    );
    let app = build_router(env.state(false));

    let req_body = json!({
        "llm": {
            "base_url": format!("http://{}/v1", mock_addr),
            "api_key": "sk-mock",
            "model": "mock-gpt"
        },
        "topic": "辩证法与系统一致性的思想比较",
        "template": "concept_trace",
        "book_ids": [],
        "attachments": [
            {
                "filename": "课堂讲义.md",
                "text": "讲义补充说明：辩证法的历史起点可追溯至古希腊并经由黑格尔系统化，与现代一致性理论形成对照。"
            }
        ],
        "use_web_search": false,
        "stream": true
    });

    // 1. SSE Streaming mode
    let (sse_st, sse_bytes) = send_req(
        &app,
        Method::POST,
        "/api/ai/deep-research",
        Body::from(serde_json::to_vec(&req_body).unwrap()),
        Some("application/json"),
        &[("accept", "text/event-stream")],
        local_peer(),
    )
    .await;
    assert_eq!(sse_st, StatusCode::OK);
    let sse_text = String::from_utf8(sse_bytes).unwrap();
    for expected in ["\"stage\":\"planning\"", "\"stage\":\"retrieving\"", "\"stage\":\"gap_check\"", "\"stage\":\"synthesizing\"", "event: complete"] {
        assert!(sse_text.contains(expected), "SSE stream missing {}: {}", expected, sse_text);
    }

    // 2. Non-streaming JSON mode
    let mut json_body = req_body.clone();
    json_body["stream"] = json!(false);
    let (js_st, js_res) = req_json(
        &app,
        Method::POST,
        "/api/ai/deep-research",
        Some(json_body),
        &[],
        local_peer(),
    )
    .await;
    assert_eq!(js_st, StatusCode::OK, "{:?}", js_res);
    assert_eq!(js_res["stages"].as_array().unwrap().len(), 4);
    assert!(js_res["evidence_stats"]["book_passages"].as_u64().unwrap() >= 1);
    assert!(js_res["evidence_stats"]["attachment_chunks"].as_u64().unwrap() >= 1);
    assert!(!js_res["citations"].as_array().unwrap().is_empty());
    assert!(js_res["report"].as_str().unwrap().contains("深度研究综述"));

    mock_srv.abort();
}
