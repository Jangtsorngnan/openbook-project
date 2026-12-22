use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderValue, Method, Request, StatusCode, header};
use encoding_rs::GB18030;
use http_body_util::BodyExt;
use openbook_server::auth::set_password;
use openbook_server::catalog::normalize_tags;
use openbook_server::store::{atomic_write_json, import_site_book};
use openbook_server::upload::{CmdOutput, CommandRunner, validate_static_svg};
use openbook_server::{AppConfig, AppState, build_router};
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tower::ServiceExt;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use openbook_server::vector::{
    Embedder, EmbedderInfo, l2_normalize, slugify_model,
};
#[cfg(feature = "semantic-local")]
use openbook_server::vector::{LocalOnnxEmbedder, default_model_cache_dir, dot_product};
#[cfg(feature = "semantic-cloud")]
use openbook_server::vector::OpenAiCompatEmbedder;
use std::sync::atomic::{AtomicUsize, Ordering};

struct MockConceptEmbedder {
    model_name: String,
    passage_calls: AtomicUsize,
}

impl MockConceptEmbedder {
    fn new(model_name: &str) -> Arc<Self> {
        Arc::new(Self {
            model_name: model_name.to_string(),
            passage_calls: AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.passage_calls.load(Ordering::SeqCst)
    }

    fn vec_for(text: &str) -> Vec<f32> {
        let lower = text.to_lowercase();
        let mut v = if lower.contains("concept_alpha_philosophy")
            || lower.contains("辩证")
            || lower.contains("phenomenology")
            || lower.contains("hegel")
            || lower.contains("黑格尔")
        {
            vec![1.0, 0.0, 0.0, 0.0]
        } else if lower.contains("concept_beta_finance")
            || lower.contains("央行")
            || lower.contains("liquidity")
            || lower.contains("货币金融")
        {
            vec![0.0, 1.0, 0.0, 0.0]
        } else if lower.contains("concept_gamma_secret")
            || lower.contains("secret_unpublished_token_999")
            || lower.contains("机密未公开")
        {
            vec![0.0, 0.0, 1.0, 0.0]
        } else {
            vec![0.0, 0.0, 0.0, 1.0]
        };
        l2_normalize(&mut v);
        v
    }
}

impl Embedder for MockConceptEmbedder {
    fn info(&self) -> EmbedderInfo {
        EmbedderInfo {
            provider: "mock".to_string(),
            model: self.model_name.clone(),
            model_slug: slugify_model("mock", &self.model_name),
            dimensions: 4,
        }
    }

    fn min_score(&self) -> f32 {
        0.5
    }

    fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.passage_calls.fetch_add(1, Ordering::SeqCst);
        Ok(texts.iter().map(|t| Self::vec_for(t)).collect())
    }

    fn embed_query(&self, query: &str) -> Result<Vec<f32>, String> {
        Ok(Self::vec_for(query))
    }
}
fn valid_png_bytes() -> Vec<u8> {
    // Minimal valid 1x1 PNG header + chunks
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ]
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    buf.into_inner()
}

struct MockRunner {
    authenticated: bool,
    upstream_has_folder: Option<String>,
    calls: Mutex<Vec<String>>,
}

impl MockRunner {
    fn new(authenticated: bool, upstream_has_folder: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            authenticated,
            upstream_has_folder: upstream_has_folder.map(String::from),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn recorded(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl CommandRunner for MockRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: Option<&Path>) -> Result<CmdOutput, String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{} {}", program, args.join(" ")));

        if program == "gh" && args.first() == Some(&"auth") {
            if self.authenticated {
                return Ok(CmdOutput {
                    success: true,
                    status_code: Some(0),
                    stdout: "github.com\n  ✓ Logged in to github.com account mock-user (keyring)\n"
                        .to_string(),
                    stderr: String::new(),
                });
            }
            return Ok(CmdOutput {
                success: false,
                status_code: Some(1),
                stdout: String::new(),
                stderr: "not logged in".to_string(),
            });
        }

        if program == "gh" && args.starts_with(&["repo", "clone"]) {
            // args[3] is target clone directory
            let target = PathBuf::from(args[3]);
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            if let Some(existing) = &self.upstream_has_folder {
                fs::create_dir_all(target.join(existing)).map_err(|e| e.to_string())?;
            }
            return Ok(CmdOutput {
                success: true,
                status_code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            });
        }

        if program == "gh" && args.starts_with(&["pr", "create"]) {
            return Ok(CmdOutput {
                success: true,
                status_code: Some(0),
                stdout: "https://github.com/Jangtsorngnan/openbook-library/pull/999\n".to_string(),
                stderr: String::new(),
            });
        }

        Ok(CmdOutput {
            success: true,
            status_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }
}

struct TestEnv {
    _tmp: TempDir,
    data_dir: PathBuf,
    books_dir: PathBuf,
    workspace_dir: PathBuf,
    web_dir: PathBuf,
}

impl TestEnv {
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
        fs::write(web_dir.join("index.html"), "<!doctype html><title>OpenBook Project</title>")
            .unwrap();
        fs::write(web_dir.join("offline-worker.js"), "// worker").unwrap();
        Self {
            _tmp: tmp,
            data_dir,
            books_dir,
            workspace_dir,
            web_dir,
        }
    }

    fn state(&self, site_only: bool, runner: Option<Arc<dyn CommandRunner>>) -> Arc<AppState> {
        self.state_with_embedder(site_only, runner, Some(MockConceptEmbedder::new("default-mock")))
    }

    fn state_with_embedder(
        &self,
        site_only: bool,
        runner: Option<Arc<dyn CommandRunner>>,
        embedder: Option<Arc<dyn Embedder>>,
    ) -> Arc<AppState> {
        AppState::from_config(AppConfig {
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
            upstream_repo: "Jangtsorngnan/openbook-library".to_string(),
            command_runner: runner,
            embedder,
            vector_readonly: false,
        })
    }

    fn add_local_book(
        &self,
        folder_name: &str,
        project_json: Value,
        chapters: &[(&str, Value)],
        editions: &[(&str, &str, Value)],
    ) -> PathBuf {
        let dir = self.workspace_dir.join(folder_name);
        fs::create_dir_all(dir.join("数据").join("原文")).unwrap();
        atomic_write_json(&dir.join("数据").join("项目.json"), &project_json).unwrap();
        for (cid, blocks) in chapters {
            atomic_write_json(
                &dir.join("数据").join("原文").join(format!("{}.json", cid)),
                blocks,
            )
            .unwrap();
        }
        for (ed, cid, tr) in editions {
            let ed_dir = dir.join("数据").join(ed);
            fs::create_dir_all(&ed_dir).unwrap();
            atomic_write_json(&ed_dir.join(format!("{}.json", cid)), tr).unwrap();
        }
        dir
    }
}

async fn send_req(
    router: &axum::Router,
    method: Method,
    uri: &str,
    peer: SocketAddr,
    headers: Vec<(&str, &str)>,
    body: Body,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "127.0.0.1:8797");
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    let mut req = builder.body(body).unwrap();
    req.extensions_mut().insert(ConnectInfo(peer));
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, resp_headers, bytes)
}

async fn send_json(
    router: &axum::Router,
    method: Method,
    uri: &str,
    peer: SocketAddr,
    cookie: Option<&str>,
    payload: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut hdrs = vec![("x-obl", "1"), ("content-type", "application/json")];
    if let Some(c) = cookie {
        hdrs.push(("cookie", c));
    }
    let body = match payload {
        Some(v) => Body::from(serde_json::to_vec(&v).unwrap()),
        None => Body::empty(),
    };
    let (status, resp_headers, bytes) = send_req(router, method, uri, peer, hdrs, body).await;
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, resp_headers, val)
}

#[test]
fn test_unit_chapter_validation_and_folder_sanitization() {
    use openbook_server::chapter::{chapter_revision, validate_chapter};
    use openbook_server::upload::sanitize_book_folder_name;
    use std::collections::BTreeMap;

    // Duplicate IDs rejected
    let src = json!([
        {"id": "B1", "kind": "paragraph", "text": "One[^1]"},
        {"id": "B1", "kind": "paragraph", "text": "Two"}
    ]);
    let (errs, _) = validate_chapter(&src, &json!({}), false);
    assert!(!errs.is_empty());

    // Footnote mismatch: error in strict mode, warning in legacy import mode
    let src2 = json!([{"id": "B1", "kind": "paragraph", "text": "Text[^a][^b]"}]);
    let tr2 = json!({"B1": "译文[^b][^a]"});
    let (errs, _) = validate_chapter(&src2, &tr2, false);
    assert_eq!(errs.len(), 1);
    let (errs2, warns2) = validate_chapter(&src2, &tr2, true);
    assert!(errs2.is_empty());
    assert_eq!(warns2.len(), 1);

    // Canonical revision determinism
    let mut m = BTreeMap::new();
    m.insert("B2".to_string(), "测试".to_string());
    m.insert("B1".to_string(), "一".to_string());
    let r1 = chapter_revision(&m);
    assert_eq!(r1.len(), 64);

    // Folder sanitization blocks traversal, Windows reserved names, and leading dots
    assert!(sanitize_book_folder_name("../escape").is_err());
    assert!(sanitize_book_folder_name(".hidden").is_err());
    assert!(sanitize_book_folder_name("CON").is_err());
    assert!(sanitize_book_folder_name("a:b").is_err());
    assert_eq!(sanitize_book_folder_name("  黑格尔导论  ").unwrap(), "黑格尔导论");
}

fn loopback() -> SocketAddr {
    "127.0.0.1:54321".parse().unwrap()
}

#[tokio::test]
async fn test_core_reader_books_chapter_and_numeric_version_inheritance() {
    let env = TestEnv::new();
    env.add_local_book(
        "黑格尔导论",
        json!({"title": "黑格尔导论", "author": "测试作者", "public_tags": ["哲学", "历史"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Introduction"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Dialectic moves through negation."},
                {"id": "C001-B0003", "kind": "paragraph", "text": "Second paragraph kept from V1."}
            ]),
        )],
        &[
            (
                "V1",
                "C001",
                json!({
                    "C001-B0001": "导言",
                    "C001-B0002": "辩证法通过否定推进。",
                    "C001-B0003": "来自 V1 的第二段译文。"
                }),
            ),
            (
                "V2",
                "C001",
                json!({
                    "C001-B0002": "辩证法经由否定而展开（V2 修订）。"
                }),
            ),
        ],
    );
    // Source-only book with NO translation folder at all
    env.add_local_book(
        "纯原文书",
        json!({"title": "纯原文书", "public_tags": ["文学"]}),
        &[(
            "C001",
            json!([{"id": "C001-B0001", "kind": "paragraph", "text": "Only original English text."}]),
        )],
        &[],
    );

    let router = build_router(env.state(false, None));
    let (st, _, books_resp) = send_json(&router, Method::GET, "/api/books", loopback(), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(books_resp.get("preset_tags").is_none());

    let books = books_resp["books"].as_array().unwrap();
    assert_eq!(books.len(), 2);
    let hegel = books.iter().find(|b| b["title"] == "黑格尔导论").unwrap();
    assert_eq!(hegel["edition"], "V2");
    assert_eq!(hegel["local"], true);
    assert_eq!(hegel["public_tags"], json!(["哲学", "历史"]));
    assert!(hegel.get("tags").is_none());

    let hegel_id = hegel["id"].as_str().unwrap();
    let (st, _, meta) = send_json(
        &router,
        Method::GET,
        &format!("/api/book/{}?edition=V2", hegel_id),
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(meta["toc"][0]["title"], "导言");
    assert_eq!(meta["toc"][0]["id"], "C001");

    // Verify numeric version inheritance (V2 inherits B0001 & B0003 from V1!)
    let (st, ch_headers, ch) = send_json(
        &router,
        Method::GET,
        &format!("/api/book/{}/chapter/C001?edition=V2", hegel_id),
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(ch_headers.contains_key("x-chapter-revision"));
    let rows = ch.as_array().unwrap();
    assert_eq!(rows[0]["translated"], "导言");
    assert_eq!(rows[1]["translated"], "辩证法经由否定而展开（V2 修订）。");
    assert_eq!(rows[2]["translated"], "来自 V1 的第二段译文。");
    assert_eq!(rows[1]["versions"]["V1"], "辩证法通过否定推进。");

    // Source-only book must open cleanly without error
    let raw_book = books.iter().find(|b| b["title"] == "纯原文书").unwrap();
    let raw_id = raw_book["id"].as_str().unwrap();
    let (st, _, raw_ch) = send_json(
        &router,
        Method::GET,
        &format!("/api/book/{}/chapter/C001?edition=V1", raw_id),
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(raw_ch[0]["translated"], "");
    assert_eq!(raw_ch[0]["text"], "Only original English text.");
}

#[tokio::test]
async fn test_admin_login_rate_limit_edit_contributions_and_offline() {
    let env = TestEnv::new();
    let src_dir = env.add_local_book(
        "demo-src",
        json!({"title": "示例译本", "author": "编辑部", "tags": ["文学"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Title"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Body with note[^1]."}
            ]),
        )],
        &[(
            "V1",
            "C001",
            json!({"C001-B0001": "标题", "C001-B0002": "带注码正文[^1]。"}),
        )],
    );
    // Add static SVG cover
    fs::create_dir_all(src_dir.join("数据").join("资源")).unwrap();
    fs::write(
        src_dir.join("数据").join("资源").join("封面.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();

    import_site_book(
        &src_dir,
        &env.books_dir,
        &env.data_dir,
        "demo-site",
        "示例译本",
        "编辑部",
        "V1",
        "C001",
        1,
        false, // start unpublished
    )
    .unwrap();

    set_password(&env.data_dir.join("account.json"), "correct-admin-password-2026").unwrap();
    let router = build_router(env.state(true, None));

    // Unpublished book is hidden from guest
    let (st, _, _) = send_json(&router, Method::GET, "/api/book/demo-site", loopback(), None, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _, _) = send_json(
        &router,
        Method::GET,
        "/api/offline/book/demo-site",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Establish an admin session before consuming the global failure budget.
    let (st, login_hdrs, _) = send_json(
        &router,
        Method::POST,
        "/api/login",
        loopback(),
        None,
        Some(json!({"password": "correct-admin-password-2026"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let set_cookie = login_hdrs
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    let cookie = set_cookie.split(';').next().unwrap().to_string();

    // Python compatibility: eight failed attempts are a global budget across IPs.
    let bad_ip: SocketAddr = "127.0.0.2:40000".parse().unwrap();
    for _ in 0..8 {
        let (st, _, _) = send_json(
            &router,
            Method::POST,
            "/api/login",
            bad_ip,
            None,
            Some(json!({"password": "wrong-password-123"})),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    let (st, _, _) = send_json(
        &router,
        Method::POST,
        "/api/login",
        bad_ip,
        None,
        Some(json!({"password": "correct-admin-password-2026"})),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);

    let (st, _, _) = send_json(
        &router,
        Method::POST,
        "/api/login",
        loopback(),
        None,
        Some(json!({"password": "correct-admin-password-2026"})),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);

    // Publish via PUT /api/book/{key}/visibility
    let (st, _, vis) = send_json(
        &router,
        Method::PUT,
        "/api/book/demo-site",
        loopback(),
        Some(&cookie),
        Some(json!({"public": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(vis["public"], true);

    // Cover has sandbox CSP; path traversal on /asset is rejected
    let (st, cov_hdrs, _) = send_req(
        &router,
        Method::GET,
        "/api/book/demo-site/cover",
        loopback(),
        vec![],
        Body::empty(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        cov_hdrs.get(header::CONTENT_SECURITY_POLICY).unwrap(),
        &HeaderValue::from_static("sandbox; default-src 'none'; style-src 'unsafe-inline'")
    );
    let (st, _, _) = send_req(
        &router,
        Method::GET,
        "/api/book/demo-site/asset/..%2F..%2Fbook.json",
        loopback(),
        vec![],
        Body::empty(),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Offline manifest now works and includes book meta, chapter, and cover
    let (st, _, manifest) = send_json(
        &router,
        Method::GET,
        "/api/offline/book/demo-site",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(manifest["files"]["/api/book/demo-site"].is_object());
    assert!(manifest["files"]["/api/book/demo-site/chapter/C001"].is_object());
    assert!(manifest["files"]["/api/book/demo-site/cover"].is_object());

    // Edit chapter: footnote mismatch -> 400; stale previous -> 409; valid -> 200
    let (st, _, _) = send_json(
        &router,
        Method::PATCH,
        "/api/book/demo-site/chapter/C001",
        loopback(),
        Some(&cookie),
        Some(json!({"id": "C001-B0002", "previous": "带注码正文[^1]。", "text": "丢失注码。"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = send_json(
        &router,
        Method::PATCH,
        "/api/book/demo-site/chapter/C001",
        loopback(),
        Some(&cookie),
        Some(json!({"id": "C001-B0002", "previous": "过期旧文", "text": "新文[^1]。"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Contribution apply + undo
    let (st, _, apply_resp) = send_json(
        &router,
        Method::PATCH,
        "/api/book/demo-site/chapter/C001/contributions",
        loopback(),
        Some(&cookie),
        Some(json!({
            "edition": "V1",
            "selected": [
                {"id": "C001-B0002", "previous": "带注码正文[^1]。", "text": "已校订正文[^1]。"}
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let txn = apply_resp["transaction"].as_str().unwrap().to_string();

    let (_, _, ch_after) = send_json(
        &router,
        Method::GET,
        "/api/book/demo-site/chapter/C001",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(ch_after[1]["translated"], "已校订正文[^1]。");

    let (st, _, _) = send_json(
        &router,
        Method::PATCH,
        "/api/book/demo-site/chapter/C001/contributions/undo",
        loopback(),
        Some(&cookie),
        Some(json!({"edition": "V1", "transaction": txn})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (_, _, ch_restored) = send_json(
        &router,
        Method::GET,
        "/api/book/demo-site/chapter/C001",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(ch_restored[1]["translated"], "带注码正文[^1]。");
}

#[tokio::test]
async fn test_security_middleware_csrf_and_streaming_body_limit() {
    let env = TestEnv::new();
    let router = build_router(env.state(false, None));

    // Missing X-OBL header -> 403
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/logout",
        loopback(),
        vec![],
        Body::empty(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Cross-site Sec-Fetch-Site -> 403
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/logout",
        loopback(),
        vec![("x-obl", "1"), ("sec-fetch-site", "cross-site")],
        Body::empty(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Mismatched Origin -> 403
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/logout",
        loopback(),
        vec![("x-obl", "1"), ("origin", "https://evil.example")],
        Body::empty(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Streaming body exceeding 512 KiB without Content-Length header -> 413
    let big = vec![b'a'; 600 * 1024];
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/login",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/json")],
        Body::from(big),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // The unpublished upload preview route must remain unmounted.
    let big_txt = "第一章 大文本测试\n\n".to_string() + &"这是一段测试正文。".repeat(30_000);
    assert!(big_txt.len() > 600 * 1024);
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=big.txt",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(big_txt),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_tags_and_cross_book_search_with_visibility_isolation() {
    assert_eq!(
        normalize_tags(&[
            "经济学".into(),
            "未知标签".into(),
            "历史".into(),
            "历史".into()
        ]),
        vec!["历史".to_string(), "经济学".to_string()]
    );

    let env = TestEnv::new();
    let phi = env.add_local_book(
        "辩证法讲义",
        json!({"title": "辩证法讲义", "author": "甲", "public_tags": ["哲学", "历史"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Hegel and Spirit"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Phenomenology of Spirit unfolds dialectically."}
            ]),
        )],
        &[(
            "V1",
            "C001",
            json!({
                "C001-B0001": "黑格尔与精神",
                "C001-B0002": "精神现象学在辩证运动中不断展开。"
            }),
        )],
    );
    let fin = env.add_local_book(
        "货币金融导论",
        json!({"title": "货币金融导论", "author": "乙", "public_tags": ["金融学", "经济学"]}),
        &[(
            "C001",
            json!([{"id": "C001-B0001", "kind": "paragraph", "text": "Central bank liquidity and interest rates."}]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "央行流动性与利率传导机制。"}))],
    );

    // Import published snapshots for semantic mode. Workspace sources remain
    // accessible to local exact search, never transmit/index them implicitly.
    for (src, key, title, author) in [(&phi, "public-phi", "辩证法讲义", "甲"),
                                      (&fin, "public-fin", "货币金融导论", "乙")] {
        import_site_book(src, &env.books_dir, &env.data_dir, key, title, author,
            "V1", "C001", 0, true).unwrap();
    }

    // Unpublished site draft book containing secret token
    let secret_src = env.add_local_book(
        "_hidden_src",
        json!({"title": "未上架草稿", "public_tags": ["密码学"]}),
        &[(
            "C001",
            json!([{"id": "C001-B0001", "kind": "paragraph", "text": "SECRET_UNPUBLISHED_TOKEN_999"}]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "机密未公开内容 SECRET_UNPUBLISHED_TOKEN_999"}))],
    );
    import_site_book(
        &secret_src,
        &env.books_dir,
        &env.data_dir,
        "draft-secret",
        "未上架草稿",
        "",
        "V1",
        "C001",
        0,
        false,
    )
    .unwrap();
    fs::remove_dir_all(&secret_src).unwrap();

    set_password(&env.data_dir.join("account.json"), "search-admin-password-2026").unwrap();
    let state = env.state(false, None);
    state.vector_engine.trigger_sync_all(state.all_indexable_books().into_iter()
        .filter(|(_, book)| book.public && !book.local).collect());
    state.vector_engine.wait_idle();
    let router = build_router(state.clone());

    // Verify /api/search/status reports ready index
    let (st, _, idx_status) = send_json(
        &router,
        Method::GET,
        "/api/search/status",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(idx_status["ready"], true);
    assert_eq!(idx_status["enabled"], true);
    assert!(idx_status.get("indexed_books").is_none());
    assert_eq!(state.vector_engine.status().indexed_books, 2);

    // Guest cannot find unpublished site book even via matching concept vector
    let (st, _, res) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=semantic&q=concept_gamma_secret",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["total_books"], 0);
    assert_eq!(res["total_hits"], 0);

    // Pure vector search with ZERO literal text overlap retrieves philosophy book by cosine similarity
    let (st, _, res) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=semantic&q=concept_alpha_philosophy&shelf=site",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["total_books"], 1);
    assert!(res["hits"][0]["score"].as_f64().unwrap() > 0.99);
    assert_eq!(res["hits"][0]["book_title"], "辩证法讲义");

    // Exact substring present in book ("利率传导机制") with orthogonal vector returns 0 (no exact fallback!)
    let (st, _, no_exact) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=semantic&q=%E5%88%A9%E7%8E%87%E4%BC%A0%E5%AF%BC%E6%9C%BA%E5%88%B6&shelf=site",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(no_exact["total_hits"], 0);

    // Combined tag + vector filtering
    let (st, _, res) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=semantic&q=concept_alpha_philosophy&tags=%E5%93%B2%E5%AD%A6,%E5%8E%86%E5%8F%B2&shelf=site",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["total_books"], 1);

    let (st, _, res_mismatch) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=semantic&q=concept_alpha_philosophy&tags=%E9%87%91%E8%9E%8D%E5%AD%A6&shelf=site",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res_mismatch["total_books"], 0);

    // Explicit local semantic requests return no books, even with injected mock.
    let (st, _, local_semantic) = send_json(&router, Method::GET,
        "/api/search?mode=semantic&q=concept_alpha_philosophy&shelf=local",
        loopback(), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(local_semantic["total_hits"], 0);

    // Default search is exact, reading the existing workspace without a vector model.
    let (st, _, exact) = send_json(&router, Method::GET,
        "/api/search?q=Dialectically&shelf=local", loopback(), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(exact["mode"], "exact");
    assert_eq!(exact["total_books"], 1);
    let (st, _, secret_exact) = send_json(&router, Method::GET,
        "/api/search?q=SECRET_UNPUBLISHED_TOKEN_999&shelf=site", loopback(), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(secret_exact["total_books"], 0);

    // The upstream-only tag editor is not mounted by the migration preview.
    let (_, _, books_resp) = send_json(&router, Method::GET, "/api/books", loopback(), None, None).await;
    let fin_id = books_resp["books"].as_array().unwrap().iter()
        .find(|b| b["title"] == "货币金融导论" && b["local"] == true).unwrap()["id"].as_str().unwrap();
    let info_path = env.workspace_dir.join("货币金融导论/数据/项目.json");
    let before = fs::read(&info_path).unwrap();
    let (st, _, _) = send_json(
        &router, Method::PUT, &format!("/api/book/{}/tags", fin_id), loopback(), None,
        Some(json!({"tags": ["经济学", "数学", "金融学"]})),
    ).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(before, fs::read(info_path).unwrap());

}

#[tokio::test]
#[ignore = "upstream PR adds routes not mounted by this compatibility preview"]
async fn test_upload_all_five_formats_and_security_rejections() {
    let env = TestEnv::new();
    let router = build_router(env.state(false, Some(MockRunner::new(true, None))));

    // 1a. TXT (GB18030 Chinese chapters)
    let zh_txt = "第一章 导论\n\n这是中文第一章正文。\n\n第二章 方法\n\n这是中文第二章正文。";
    let (gb_bytes, _, _) = GB18030.encode(zh_txt);
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=gb_book.txt",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(gb_bytes.into_owned()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["chapter_count"], 2);
    assert_eq!(v["preview"]["chapter_title"], "第一章 导论");

    // 1b. TXT (English chapters + no heading fallback)
    let en_txt = "Chapter 1 Dawn\n\nFirst line.\n\nCHAPTER 2 Noon\n\nSecond line.";
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=en_book.txt",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(en_txt),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["chapter_count"], 2);

    let plain_txt = "Paragraph one without chapter markers.\n\nParagraph two.";
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=plain.txt",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(plain_txt),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["chapter_count"], 1);

    // 2. Markdown with frontmatter, quote, list, and code fence containing `#`
    let md = "---\ntitle: 密码学笔记\nauthor: 测试作者\n---\n\n# 密码学笔记\n\n## 第一节 公钥\n\n> 安全来自数学困难性。\n\n- RSA\n- 椭圆曲线\n\n```python\n# not a heading\nx = 1\n```\n\n## 第二节 签名\n\n数字签名确保不可否认性。\n";
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=crypto.md",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(md),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["title"], "密码学笔记");
    assert_eq!(v["author"], "测试作者");
    assert_eq!(v["chapter_count"], 2);
    let kinds: Vec<&str> = v["preview"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"heading"));
    assert!(kinds.contains(&"quote"));
    assert!(kinds.contains(&"list"));
    assert!(kinds.contains(&"paragraph"));

    // 3. Synthetic EPUB with cover image and 2 spine chapters
    let png = valid_png_bytes();
    let container_xml = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let opf_xml = br#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>EPUB Synthetic</dc:title><dc:creator>Ada Lovelace</dc:creator></metadata><manifest><item id="cov" href="images/cover.png" media-type="image/png" properties="cover-image"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#;
    let ch1 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>Chapter One</h1><p>Hello &amp; welcome.</p><blockquote>A quote.</blockquote></body></html>"#;
    let ch2 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>Chapter Two</h1><ul><li>Item A</li></ul></body></html>"#;
    let epub_bytes = make_zip(&[
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", opf_xml),
        ("OEBPS/images/cover.png", &png),
        ("OEBPS/ch1.xhtml", ch1),
        ("OEBPS/ch2.xhtml", ch2),
    ]);
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=sample.epub",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(epub_bytes),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["title"], "EPUB Synthetic");
    assert_eq!(v["author"], "Ada Lovelace");
    assert_eq!(v["has_cover"], true);
    assert_eq!(v["chapter_count"], 2);
    assert_eq!(v["preview"]["blocks"][1]["text"], "Hello & welcome.");

    // 4. Synthetic DOCX with core.xml + styles.xml + Heading1 + list + paragraph
    let core_xml = br#"<?xml version="1.0" encoding="UTF-8"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>DOCX Study</dc:title><dc:creator>Alan Turing</dc:creator></cp:coreProperties>"#;
    let styles_xml = br#"<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="CustomH1"><w:name w:val="heading 1"/></w:style></w:styles>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="CustomH1"/></w:pPr><w:r><w:t>First Part</w:t></w:r></w:p><w:p><w:r><w:t>Computability matters.</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>List point</w:t></w:r></w:p><w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Second Part</w:t></w:r></w:p><w:p><w:r><w:t>Closing note.</w:t></w:r></w:p></w:body></w:document>"#;
    let docx_bytes = make_zip(&[
        ("docProps/core.xml", core_xml),
        ("word/styles.xml", styles_xml),
        ("word/document.xml", doc_xml),
    ]);
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=study.docx",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(docx_bytes),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["title"], "DOCX Study");
    assert_eq!(v["author"], "Alan Turing");
    assert_eq!(v["chapter_count"], 2);
    assert_eq!(v["preview"]["blocks"][2]["kind"], "list");

    // 5a. Valid OpenBook ZIP (nested folder + __MACOSX ignored + valid PNG & static SVG)
    let good_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect width="100" height="100"/></svg>"#;
    let good_zip = make_zip(&[
        ("__MACOSX/._junk", b"ignore me"),
        ("测试书/数据/项目.json", r#"{"title":"标准归档书","author":"原著者","tags":["哲学"]}"#.as_bytes()),
        ("测试书/数据/原文/C001.json", r#"[{"id":"C001-B0001","kind":"heading","level":1,"text":"Hello"},{"id":"C001-B0002","kind":"paragraph","text":"World"}]"#.as_bytes()),
        ("测试书/数据/V1/C001.json", r#"{"C001-B0001":"你好","C001-B0002":"世界"}"#.as_bytes()),
        ("测试书/数据/资源/封面.svg", good_svg),
        ("测试书/数据/资源/fig.png", &png),
    ]);
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=archive.zip",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(good_zip),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["title"], "标准归档书");
    assert_eq!(v["has_cover"], true);
    assert_eq!(v["has_translation"], true);

    // 5b. Zip-slip rejected
    let slip_zip = make_zip(&[("../evil.txt", b"boom")]);
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=slip.zip",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(slip_zip),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 5c. Zip-bomb (20 MiB zero file compressed to ~20 KiB) rejected with 413
    let huge_zeros = vec![0u8; 18 * 1024 * 1024];
    let bomb_zip = make_zip(&[("数据/原文/C001.json", &huge_zeros)]);
    assert!(bomb_zip.len() < 100 * 1024);
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=bomb.zip",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(bomb_zip),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // 5d. Malicious SVG & fake PNG magic rejected
    assert!(validate_static_svg(br#"<svg><script>alert(1)</script></svg>"#).is_err());
    assert!(validate_static_svg(br#"<svg onload="alert(1)"></svg>"#).is_err());
    assert!(validate_static_svg(br#"<!DOCTYPE svg [<!ENTITY xxe "bad">]><svg/>"#).is_err());

    let bad_svg_zip = make_zip(&[
        ("数据/原文/C001.json", br#"[{"id":"C001-B0001","kind":"paragraph","text":"Hi"}]"#),
        ("数据/资源/封面.svg", br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#),
    ]);
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=badsvg.zip",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(bad_svg_zip),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let fake_png_zip = make_zip(&[
        ("数据/原文/C001.json", br#"[{"id":"C001-B0001","kind":"paragraph","text":"Hi"}]"#),
        ("数据/资源/封面.png", b"NOT A PNG FILE"),
    ]);
    let (st, _, _) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=fakepng.zip",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(fake_png_zip),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[ignore = "upstream PR adds routes not mounted by this compatibility preview"]
async fn test_upload_submit_local_mock_pr_conflicts_and_site_only_isolation() {
    let env = TestEnv::new();

    // Site-only mode disables upload
    let site_only_router = build_router(env.state(true, Some(MockRunner::new(true, None))));
    let (st, _, status_val) = send_json(
        &site_only_router,
        Method::GET,
        "/api/library/upload/status",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_val["enabled"], false);
    let (st, _, _) = send_req(
        &site_only_router,
        Method::POST,
        "/api/library/upload/preview?filename=a.txt",
        loopback(),
        vec![("x-obl", "1")],
        Body::from("hello"),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Workspace mode with mock gh/git runner
    let mock = MockRunner::new(true, None);
    let router = build_router(env.state(false, Some(mock.clone())));

    let (st, _, up_status) = send_json(
        &router,
        Method::GET,
        "/api/library/upload/status",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(up_status["enabled"], true);
    assert_eq!(up_status["gh"]["authenticated"], true);
    assert_eq!(up_status["gh"]["username"], "mock-user");

    // Preview a markdown book
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=ai_primer.md",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from("# AI Primer\n\nNeural networks learn representations."),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let prev: Value = serde_json::from_slice(&body).unwrap();
    let stage_id = prev["stage_id"].as_str().unwrap().to_string();

    // Missing rights_confirmed when submit_pr=true -> 400
    let (st, _, _) = send_json(
        &router,
        Method::POST,
        "/api/library/upload/submit",
        loopback(),
        None,
        Some(json!({
            "stage_id": stage_id,
            "title": "人工智能导论测试",
            "author": "测试",
            "edition": "V1",
            "tags": ["人工智能", "数学"],
            "rights_confirmed": false,
            "submit_pr": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Valid submit with mock PR workflow -> 200 + PR URL + book immediately on shelf
    let (st, _, sub) = send_json(
        &router,
        Method::POST,
        "/api/library/upload/submit",
        loopback(),
        None,
        Some(json!({
            "stage_id": stage_id,
            "title": "人工智能导论测试",
            "author": "测试",
            "edition": "V1",
            "tags": ["人工智能", "数学"],
            "rights_confirmed": true,
            "submit_pr": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        sub["pr_url"],
        "https://github.com/Jangtsorngnan/openbook-library/pull/999"
    );
    assert_eq!(sub["fork_repo"], "mock-user/openbook-library");
    assert!(sub["branch"].as_str().unwrap().starts_with("add-book/"));
    assert_eq!(sub["tags"], json!(["数学", "人工智能"]));

    let cmds = mock.recorded();
    assert!(cmds.iter().any(|c| c.starts_with("gh repo fork ")));
    assert!(cmds.iter().any(|c| c.starts_with("gh repo clone ")));
    assert!(cmds.iter().any(|c| c.starts_with("git checkout -b add-book/")));
    assert!(cmds.iter().any(|c| c.starts_with("git push -u fork ")));
    assert!(cmds.iter().any(|c| c.starts_with("gh pr create ")));

    // Duplicate book name rejected with 409
    let (_, _, body2) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=dup.md",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from("# 人工智能导论测试\n\nDuplicate body."),
    )
    .await;
    let prev2: Value = serde_json::from_slice(&body2).unwrap();
    assert_eq!(prev2["conflict"], true);
    let (st, _, _) = send_json(
        &router,
        Method::POST,
        "/api/library/upload/submit",
        loopback(),
        None,
        Some(json!({
            "stage_id": prev2["stage_id"].as_str().unwrap(),
            "title": "人工智能导论测试",
            "author": "",
            "edition": "V1",
            "tags": [],
            "rights_confirmed": false,
            "submit_pr": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Upstream conflict test: mock upstream already has "上游已有书"
    let conflict_mock = MockRunner::new(true, Some("上游已有书"));
    let conflict_router = build_router(env.state(false, Some(conflict_mock)));
    let (_, _, body3) = send_req(
        &conflict_router,
        Method::POST,
        "/api/library/upload/preview?filename=up.md",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from("# 上游已有书\n\nBody."),
    )
    .await;
    let prev3: Value = serde_json::from_slice(&body3).unwrap();
    let (st, _, _) = send_json(
        &conflict_router,
        Method::POST,
        "/api/library/upload/submit",
        loopback(),
        None,
        Some(json!({
            "stage_id": prev3["stage_id"].as_str().unwrap(),
            "title": "上游已有书",
            "author": "",
            "edition": "V1",
            "tags": [],
            "rights_confirmed": true,
            "submit_pr": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(!env.workspace_dir.join("上游已有书").exists());
}

#[tokio::test]
async fn test_real_tcp_chunked_streaming_body_limit() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let env = TestEnv::new();
    let router = build_router(env.state(false, None));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    // Send a Transfer-Encoding: chunked request exceeding 512 KiB to /api/login
    // Reading concurrently prevents Windows TCP RST when the server returns 413 mid-stream.
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut rx, mut tx) = stream.into_split();
    let reader = tokio::spawn(async move {
        let mut resp = Vec::new();
        let _ = rx.read_to_end(&mut resp).await;
        resp
    });
    let headers = format!(
        "POST /api/login HTTP/1.1\r\nHost: {}\r\nX-OBL: 1\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        addr
    );
    tx.write_all(headers.as_bytes()).await.unwrap();
    let chunk_data = vec![b'x'; 64 * 1024];
    let chunk_hdr = format!("{:x}\r\n", chunk_data.len());
    for _ in 0..10 {
        if tx.write_all(chunk_hdr.as_bytes()).await.is_err() {
            break;
        }
        if tx.write_all(&chunk_data).await.is_err() {
            break;
        }
        if tx.write_all(b"\r\n").await.is_err() {
            break;
        }
        let _ = tx.flush().await;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let _ = tx.write_all(b"0\r\n\r\n").await;
    drop(tx);

    let resp = reader.await.unwrap();
    let resp_text = String::from_utf8_lossy(&resp);
    assert!(
        resp_text.starts_with("HTTP/1.1 413"),
        "expected HTTP 413 on oversized chunked request, got: {}",
        resp_text.lines().next().unwrap_or("")
    );
    server.abort();
}

#[test]
fn test_cli_version_and_password_command() {
    let bin = env!("CARGO_BIN_EXE_openbook-server");
    let out = std::process::Command::new(bin)
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("OpenBook Project"));

    let tmp = TempDir::new().unwrap();
    let out = std::process::Command::new(bin)
        .arg("password")
        .env("OBL_DATA", tmp.path())
        .env("OBL_ADMIN_PASSWORD", "cli-password-test-2026")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "password cmd failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.path().join("account.json").is_file());
}

#[tokio::test]
async fn test_vector_shard_persistence_invalidation_and_model_isolation() {
    let env = TestEnv::new();
    let book_dir = env.add_local_book(
        "黑格尔讲义",
        json!({"title": "黑格尔讲义", "author": "甲", "tags": ["哲学"]}),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Hegel"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Dialectic and spirit."}
            ]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "黑格尔", "C001-B0002": "辩证运动与精神展开。"}))],
    );

    let mock1 = MockConceptEmbedder::new("v1");
    let st1 = env.state_with_embedder(false, None, Some(mock1.clone()));
    let books = st1.all_indexable_books();
    let book_id = books[0].1.id.clone();
    st1.vector_engine.trigger_sync_all(books.clone());
    st1.vector_engine.wait_idle();

    assert_eq!(mock1.calls(), 1, "initial build should embed once");
    let shard_v1 = env
        .data_dir
        .join("vectors")
        .join("mock_v1")
        .join(format!("{}.bin", book_id));
    assert!(shard_v1.is_file(), "binary shard file should be persisted");

    // Restart with fresh engine using same model -> must load from .bin shard with ZERO embed calls!
    let mock1_reload = MockConceptEmbedder::new("v1");
    let st2 = env.state_with_embedder(false, None, Some(mock1_reload.clone()));
    st2.vector_engine.trigger_sync_all(st2.all_indexable_books());
    st2.vector_engine.wait_idle();
    assert_eq!(
        mock1_reload.calls(),
        0,
        "restarted engine should load unchanged shard from disk without re-embedding"
    );
    let status2 = st2.vector_engine.status();
    assert!(status2.ready);
    assert_eq!(status2.indexed_books, 1);
    assert!(status2.indexed_chunks >= 2);

    // Mutate chapter file size/content -> signature changes -> triggers incremental re-embed!
    atomic_write_json(
        &book_dir.join("数据").join("V1").join("C001.json"),
        &json!({
            "C001-B0001": "黑格尔修订版",
            "C001-B0002": "辩证运动与精神展开，以及新增的一段更长的补充说明文本。"
        }),
    )
    .unwrap();
    st2.vector_engine.trigger_sync_all(st2.all_indexable_books());
    st2.vector_engine.wait_idle();
    assert_eq!(
        mock1_reload.calls(),
        1,
        "modified chapter should invalidate content_sig and re-embed"
    );

    // Different model slug writes into isolated directory without touching mock_v1!
    let mock2 = MockConceptEmbedder::new("v2");
    let st3 = env.state_with_embedder(false, None, Some(mock2.clone()));
    st3.vector_engine.trigger_sync_all(st3.all_indexable_books());
    st3.vector_engine.wait_idle();
    assert_eq!(mock2.calls(), 1);
    assert!(
        env.data_dir
            .join("vectors")
            .join("mock_v2")
            .join(format!("{}.bin", book_id))
            .is_file()
    );
    assert!(shard_v1.is_file());
}

#[cfg(feature = "semantic-cloud")]
#[tokio::test]
async fn test_openai_compat_embedder_http_mock() {
    use axum::Json;
    use axum::routing::post;

    let seen_batches = Arc::new(Mutex::new(Vec::<usize>::new()));
    let batches_ref = seen_batches.clone();

    let mock_app = axum::Router::new().route(
        "/v1/embeddings",
        post(
            move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                let batches_ref = batches_ref.clone();
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != "Bearer test-secret-key" {
                        return (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"error": "invalid token"})),
                        );
                    }
                    let inputs = body["input"].as_array().unwrap();
                    batches_ref.lock().unwrap().push(inputs.len());
                    // Deliberately return items in reverse order to test index sorting + L2 norm.
                    let mut data = Vec::new();
                    for (idx, _) in inputs.iter().enumerate().rev() {
                        data.push(json!({
                            "index": idx,
                            "embedding": [3.0, 4.0, 0.0]
                        }));
                    }
                    (StatusCode::OK, Json(json!({ "data": data })))
                }
            },
        ),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock_app).await.unwrap();
    });

    let base_url = format!("http://{}/v1", addr);
    // Run blocking reqwest inside spawn_blocking so it never blocks Tokio worker threads.
    let (vecs, info_after, bad_err) = tokio::task::spawn_blocking(move || {
        let emb = OpenAiCompatEmbedder::new(
            base_url.clone(),
            "test-secret-key".to_string(),
            "custom-embed-model".to_string(),
            2,
        )
        .unwrap();
        let passages: Vec<String> = (0..5).map(|i| format!("passage {}", i)).collect();
        let vecs = emb.embed_passages(&passages).unwrap();
        let qv = emb.embed_query("hello").unwrap();
        assert_eq!(qv.len(), 3);
        let info_after = emb.info();

        let bad_emb = OpenAiCompatEmbedder::new(
            base_url,
            "wrong-key".to_string(),
            "custom-embed-model".to_string(),
            2,
        )
        .unwrap();
        let bad_err = bad_emb.embed_query("hello").unwrap_err();
        (vecs, info_after, bad_err)
    })
    .await
    .unwrap();

    assert_eq!(vecs.len(), 5);
    // [3, 4, 0] L2-normalized -> [0.6, 0.8, 0.0]
    assert!((vecs[0][0] - 0.6).abs() < 1e-5);
    assert!((vecs[0][1] - 0.8).abs() < 1e-5);
    assert_eq!(info_after.dimensions, 3);
    assert_eq!(info_after.provider, "openai-compat");
    assert_eq!(*seen_batches.lock().unwrap(), vec![2, 2, 1, 1]);
    assert!(bad_err.contains("401"));

    server.abort();
}

#[cfg(feature = "semantic-local")]
#[test]
#[ignore = "requires explicit provision of ONNX model files; no default model download"]
fn test_real_local_onnx_multilingual_semantic_retrieval() {
    let cache_dir = default_model_cache_dir(&std::env::temp_dir().join("openbook-server-test-data"));
    let emb = LocalOnnxEmbedder::load_or_download(&cache_dir)
        .expect("real LocalOnnxEmbedder should load/download intfloat/multilingual-e5-small qint8");

    let info = emb.info();
    assert_eq!(info.provider, "local-onnx");
    assert_eq!(info.dimensions, 384);

    let passages = vec![
        "阿尔都塞指出，意识形态通过国家机器的实践不断询唤个体，使其在无意识的认同中将自身体验为自由行动的主体。".to_string(),
        "林纳斯·托瓦兹在赫尔辛基大学读书期间，出于对个人电脑操作系统的浓厚兴趣，从零编写了一个自由共享的系统内核，并在网络社区协作下演变为 Linux。".to_string(),
        "Central banks adjust benchmark interest rates and open-market operations to manage market liquidity and keep inflation expectations anchored.".to_string(),
        "凛冬将至，北境的临冬城笼罩在皑皑白雪之中，守夜人在长城上警惕地注视着塞外森林的动静。".to_string(),
    ];
    let p_vecs = emb.embed_passages(&passages).unwrap();
    assert_eq!(p_vecs.len(), 4);
    assert_eq!(p_vecs[0].len(), 384);

    // Check L2 normalization
    let norm0: f32 = p_vecs[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm0 - 1.0).abs() < 1e-4, "expected unit norm, got {}", norm0);

    // 1. Chinese conceptual query with NO literal title overlap -> must pick passage 0 (Althusser/ideology)
    let q1 = emb.embed_query("为什么社会观念和制度会把个人塑造成服从体系的人").unwrap();
    let s1: Vec<f32> = p_vecs.iter().map(|v| dot_product(&q1, v)).collect();
    println!("Q1 (ZH concept -> Althusser) scores: {:?}", s1);
    assert!(s1[0] > s1[1] && s1[0] > s1[2] && s1[0] > s1[3], "Q1 scores: {:?}", s1);

    // 2. Cross-lingual EN -> ZH query -> must pick passage 1 (Linux origin)
    let q2 = emb
        .embed_query("how did an open source operating system kernel start as a student hobby")
        .unwrap();
    let s2: Vec<f32> = p_vecs.iter().map(|v| dot_product(&q2, v)).collect();
    println!("Q2 (EN -> ZH Linux) scores: {:?}", s2);
    assert!(s2[1] > s2[0] && s2[1] > s2[2] && s2[1] > s2[3], "Q2 scores: {:?}", s2);

    // 3. Cross-lingual ZH -> EN query -> must pick passage 2 (Central bank)
    let q3 = emb.embed_query("中央银行如何通过调整利率来控制通货膨胀和市场资金").unwrap();
    let s3: Vec<f32> = p_vecs.iter().map(|v| dot_product(&q3, v)).collect();
    println!("Q3 (ZH -> EN Central Bank) scores: {:?}", s3);
    assert!(s3[2] > s3[0] && s3[2] > s3[1] && s3[2] > s3[3], "Q3 scores: {:?}", s3);
}
#[test]
fn test_isbn_normalization_validation_and_epub_extraction() {
    use openbook_server::catalog::{extract_epub_isbn, normalize_isbn, validate_and_clean_isbn};

    assert_eq!(normalize_isbn("978-7-100-12345-6"), "9787100123456");
    assert_eq!(normalize_isbn("ISBN: 978 7 100 12345 6"), "9787100123456");
    assert_eq!(normalize_isbn("urn:isbn:0-8044-2957-x"), "080442957X");
    assert_eq!(normalize_isbn("ISBN：978-0-13-468599-1"), "9780134685991");

    assert_eq!(validate_and_clean_isbn("").unwrap(), "");
    assert_eq!(
        validate_and_clean_isbn("ISBN: 978-7-100-12345-6").unwrap(),
        "978-7-100-12345-6"
    );
    assert_eq!(
        validate_and_clean_isbn("0-8044-2957-x").unwrap(),
        "0-8044-2957-X"
    );
    assert!(validate_and_clean_isbn("978-ABC-123").is_err());
    assert!(validate_and_clean_isbn("0X04429571").is_err());
    assert!(validate_and_clean_isbn(&"9".repeat(40)).is_err());

    assert_eq!(
        extract_epub_isbn("urn:isbn:978-0-13-468599-1", false).as_deref(),
        Some("978-0-13-468599-1")
    );
    assert_eq!(
        extract_epub_isbn("0-8044-2957-x", false).as_deref(),
        Some("0-8044-2957-X")
    );
    assert_eq!(extract_epub_isbn("urn:uuid:550e8400-e29b-41d4-a716-446655440000", false), None);
}

#[tokio::test]
#[ignore = "upstream PR adds routes not mounted by this compatibility preview"]
async fn test_dual_mode_exact_search_and_metadata_editing() {
    let env = TestEnv::new();
    env.add_local_book(
        "精神现象学导读",
        json!({
            "title": "精神现象学导读",
            "author": "黑格尔研究社",
            "isbn": "978-7-100-12345-6",
            "tags": ["哲学", "历史"]
        }),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Absolute Spirit Chapter"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Dialectical negation transforms consciousness."}
            ]),
        )],
        &[(
            "V1",
            "C001",
            json!({
                "C001-B0001": "绝对精神导论",
                "C001-B0002": "辩证否定推动意识走向自我认识。"
            }),
        )],
    );
    env.add_local_book(
        "中央银行与流动性",
        json!({
            "title": "中央银行与流动性",
            "author": "Walter Bagehot",
            "isbn": "0-8044-2957-X",
            "tags": ["金融学", "经济学"]
        }),
        &[(
            "C001",
            json!([
                {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Lombard Street"},
                {"id": "C001-B0002", "kind": "paragraph", "text": "Lend freely at a high rate against good collateral."}
            ]),
        )],
        &[(
            "V1",
            "C001",
            json!({
                "C001-B0001": "伦巴第街",
                "C001-B0002": "在恐慌时期以高利率向合格抵押品充分放贷。"
            }),
        )],
    );

    // Public site book
    let pub_site_src = env.add_local_book(
        "_pub_site_src",
        json!({"title": "站内公开译本", "author": "开放译者", "isbn": "978-7-300-54321-0", "tags": ["文学"]}),
        &[(
            "C001",
            json!([{"id": "C001-B0001", "kind": "paragraph", "text": "Public site prose."}]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "站内公开散文片段。"}))],
    );
    import_site_book(
        &pub_site_src,
        &env.books_dir,
        &env.data_dir,
        "pub-site-book",
        "站内公开译本",
        "开放译者",
        "V1",
        "C001",
        1,
        true,
    )
    .unwrap();
    fs::remove_dir_all(&pub_site_src).unwrap();

    // Unpublished site draft with unique secret title, author, ISBN, and content
    let draft_src = env.add_local_book(
        "_draft_site_src",
        json!({"title": "机密草稿书名XYZ", "author": "秘密作者ABC", "isbn": "978-9-999-88888-7", "tags": ["密码学"]}),
        &[(
            "C001",
            json!([{"id": "C001-B0001", "kind": "paragraph", "text": "HIDDEN_DRAFT_CONTENT_777"}]),
        )],
        &[("V1", "C001", json!({"C001-B0001": "未上架正文秘密词 HIDDEN_DRAFT_CONTENT_777"}))],
    );
    import_site_book(
        &draft_src,
        &env.books_dir,
        &env.data_dir,
        "secret-draft-book",
        "机密草稿书名XYZ",
        "秘密作者ABC",
        "V1",
        "C001",
        0,
        false,
    )
    .unwrap();
    fs::remove_dir_all(&draft_src).unwrap();

    set_password(&env.data_dir.join("account.json"), "dual-search-admin-2026").unwrap();
    let state = env.state(false, None);
    state.vector_engine.trigger_sync_all(state.all_indexable_books());
    state.vector_engine.wait_idle();
    let router = build_router(state);

    // 1. Verify /api/books returns isbn
    let (st, _, books_resp) = send_json(&router, Method::GET, "/api/books", loopback(), None, None).await;
    assert_eq!(st, StatusCode::OK);
    let books = books_resp["books"].as_array().unwrap();
    let hegel = books.iter().find(|b| b["title"] == "精神现象学导读").unwrap();
    let hegel_id = hegel["id"].as_str().unwrap().to_string();
    assert_eq!(hegel["isbn"], "978-7-100-12345-6");

    // 2. Invalid mode / field rejected with 400
    let (st, _, _) = send_json(&router, Method::GET, "/api/search?mode=fuzzy&q=test", loopback(), None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _, _) = send_json(&router, Method::GET, "/api/search?mode=exact&field=bogus&q=test", loopback(), None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 3. Exact search by title
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=title&q=%E7%B2%BE%E7%A5%9E%E7%8E%B0%E8%B1%A1%E5%AD%A6&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["mode"], "exact");
    assert_eq!(r["field"], "title");
    assert_eq!(r["matched_book_ids"], json!([hegel_id]));
    assert_eq!(r["matched_books"][0]["match_fields"], json!(["书名"]));
    assert!(r["hits"].as_array().unwrap().is_empty());

    // 4. Exact search by author (case-insensitive) + field isolation
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=author&q=walter+bagehot&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["total_books"], 1);
    assert_eq!(r["matched_books"][0]["title"], "中央银行与流动性");
    assert_eq!(r["matched_books"][0]["match_fields"], json!(["作者"]));

    // Author query with field=title must NOT match
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=title&q=walter+bagehot&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["total_books"], 0);

    // 5. Exact search by ISBN (normalized: with hyphens, without hyphens, spaces, ISBN: prefix, ISBN-10 lowercase x)
    for q in [
        "978-7-100-12345-6",
        "9787100123456",
        "978%207%20100%2012345%206",
        "ISBN:978-7-100-12345-6",
        "100123456",
    ] {
        let (st, _, r) = send_json(
            &router,
            Method::GET,
            &format!("/api/search?mode=exact&field=isbn&q={}&shelf=local", q),
            loopback(),
            None,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "ISBN query failed: {}", q);
        assert_eq!(r["matched_book_ids"], json!([hegel_id]), "query={}", q);
        assert_eq!(r["matched_books"][0]["match_fields"], json!(["ISBN"]));
    }

    // ISBN-10 with lowercase x
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=all&q=080442957x&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["total_books"], 1);
    assert_eq!(r["matched_books"][0]["title"], "中央银行与流动性");
    assert_eq!(r["matched_books"][0]["match_fields"], json!(["ISBN"]));

    // 6. Exact search by bilingual content (Chinese translation, English original, chapter title)
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=content&q=%E8%BE%A9%E8%AF%81%E5%90%A6%E5%AE%9A&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["total_books"], 1);
    assert_eq!(r["hits"][0]["side"], "translation");
    assert_eq!(r["hits"][0]["block_id"], "C001-B0002");

    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=content&q=collateral&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["total_books"], 1);
    assert_eq!(r["hits"][0]["side"], "original");

    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=content&q=%E7%BB%9D%E5%AF%B9%E7%B2%BE%E7%A5%9E%E5%AF%BC%E8%AE%BA&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["hits"][0]["side"], "title");

    // 7. Tag + exact search intersection
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&q=%E8%BE%A9%E8%AF%81%E5%90%A6%E5%AE%9A&tags=%E9%87%91%E8%9E%8D%E5%AD%A6&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["total_books"], 0);

    // 8. Unpublished site book isolation: guest cannot find secret title, author, ISBN, or content
    for q in [
        "%E6%9C%BA%E5%AF%86%E8%8D%89%E7%A8%BF%E4%B9%A6%E5%90%8DXYZ",
        "%E7%A7%98%E5%AF%86%E4%BD%9C%E8%80%85ABC",
        "9789999888887",
        "HIDDEN_DRAFT_CONTENT_777",
    ] {
        let (st, _, r) = send_json(
            &router,
            Method::GET,
            &format!("/api/search?mode=exact&q={}&shelf=site", q),
            loopback(),
            None,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(r["total_books"], 0, "guest leaked draft for q={}", q);
    }

    // 9. PUT /api/book/{key}/metadata on local book + validation + PUT /tags backward compatibility
    let (st, _, _) = send_json(
        &router,
        Method::PUT,
        &format!("/api/book/{}/metadata", hegel_id),
        loopback(),
        None,
        Some(json!({"isbn": "BAD-ISBN-CHARS!!"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, upd) = send_json(
        &router,
        Method::PUT,
        &format!("/api/book/{}/metadata", hegel_id),
        loopback(),
        None,
        Some(json!({
            "author": "G. W. F. 黑格尔",
            "isbn": "978-7-100-99999-1",
            "tags": ["哲学"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(upd["author"], "G. W. F. 黑格尔");
    assert_eq!(upd["isbn"], "978-7-100-99999-1");
    assert_eq!(upd["tags"], json!(["哲学"]));

    // Immediately searchable by the new ISBN and author
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=isbn&q=9787100999991&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["matched_book_ids"], json!([hegel_id]));

    // Legacy PUT /api/book/{key}/tags preserves author & isbn
    let (st, _, t_upd) = send_json(
        &router,
        Method::PUT,
        &format!("/api/book/{}/tags", hegel_id),
        loopback(),
        None,
        Some(json!({"tags": ["历史", "哲学"]})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(t_upd["tags"], json!(["历史", "哲学"]));
    let (_, _, meta_after) = send_json(
        &router,
        Method::GET,
        &format!("/api/book/{}", hegel_id),
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(meta_after["author"], "G. W. F. 黑格尔");
    assert_eq!(meta_after["isbn"], "978-7-100-99999-1");

    // 10. Site metadata edit requires admin; after login admin can edit site metadata & search draft
    let (st, _, _) = send_json(
        &router,
        Method::PUT,
        "/api/book/pub-site-book/metadata",
        loopback(),
        None,
        Some(json!({"isbn": "978-7-300-11111-2"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, login_hdrs, _) = send_json(
        &router,
        Method::POST,
        "/api/login",
        loopback(),
        None,
        Some(json!({"password": "dual-search-admin-2026"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let cookie = login_hdrs
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let (st, _, site_upd) = send_json(
        &router,
        Method::PUT,
        "/api/book/pub-site-book/metadata",
        loopback(),
        Some(&cookie),
        Some(json!({"author": "开放书库编委会", "isbn": "978-7-300-11111-2"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(site_upd["author"], "开放书库编委会");
    assert_eq!(site_upd["isbn"], "978-7-300-11111-2");

    // Admin can exact-search unpublished draft by ISBN
    let (st, _, r) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=isbn&q=9789999888887&shelf=site",
        loopback(),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["matched_book_ids"], json!(["secret-draft-book"]));

    // 11. Pure semantic mode explicitly returns mode="semantic" and has no exact fallback
    let (st, _, sem) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=semantic&q=concept_alpha_philosophy&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sem["mode"], "semantic");
    assert_eq!(sem["matched_book_ids"], json!([hegel_id]));
}

#[tokio::test]
#[ignore = "upstream PR adds routes not mounted by this compatibility preview"]
async fn test_upload_epub_and_zip_isbn_extraction_and_submit() {
    let env = TestEnv::new();
    let router = build_router(env.state(false, Some(MockRunner::new(false, None))));

    // EPUB with both a UUID identifier and an ISBN identifier -> must extract ISBN cleanly
    let container_xml = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let opf_xml = br#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" xmlns:opf="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Effective Rust Guide</dc:title><dc:creator>Jane Systems</dc:creator><dc:identifier>urn:uuid:11111111-2222-3333-4444-555555555555</dc:identifier><dc:identifier opf:scheme="ISBN">urn:isbn:978-0-13-468599-1</dc:identifier></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
    let ch1 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>Chapter 1</h1><p>Ownership guarantees memory safety.</p></body></html>"#;
    let epub_bytes = make_zip(&[
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", opf_xml),
        ("OEBPS/ch1.xhtml", ch1),
    ]);

    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=rust_guide.epub",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(epub_bytes),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let prev: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(prev["isbn"], "978-0-13-468599-1");

    // Submit and verify ISBN is persisted and immediately exact-searchable
    let (st, _, sub) = send_json(
        &router,
        Method::POST,
        "/api/library/upload/submit",
        loopback(),
        None,
        Some(json!({
            "stage_id": prev["stage_id"].as_str().unwrap(),
            "title": "Effective Rust Guide",
            "author": "Jane Systems",
            "isbn": prev["isbn"].as_str().unwrap(),
            "edition": "V1",
            "tags": ["人工智能"],
            "rights_confirmed": false,
            "submit_pr": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sub["isbn"], "978-0-13-468599-1");

    let (st, _, exact) = send_json(
        &router,
        Method::GET,
        "/api/search?mode=exact&field=isbn&q=9780134685991&shelf=local",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(exact["total_books"], 1);
    assert_eq!(exact["matched_books"][0]["title"], "Effective Rust Guide");

    // Standard OpenBook ZIP preserves isbn from 数据/项目.json
    let zip_with_isbn = make_zip(&[
        (
            "归档测试/数据/项目.json",
            r#"{"title":"归档带ISBN书","author":"编者","isbn":"978-7-100-09999-8","tags":["历史"]}"#.as_bytes(),
        ),
        (
            "归档测试/数据/原文/C001.json",
            r#"[{"id":"C001-B0001","kind":"paragraph","text":"Archive content."}]"#.as_bytes(),
        ),
    ]);
    let (st, _, body) = send_req(
        &router,
        Method::POST,
        "/api/library/upload/preview?filename=with_isbn.zip",
        loopback(),
        vec![("x-obl", "1"), ("content-type", "application/octet-stream")],
        Body::from(zip_with_isbn),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let prev_zip: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(prev_zip["isbn"], "978-7-100-09999-8");
}
#[tokio::test]
async fn test_query_only_vector_mode_and_status_readonly_flag() {
    let env = TestEnv::new();
    let src_dir = env._tmp.path().join("ro-pub-src");
    fs::create_dir_all(src_dir.join("数据").join("原文")).unwrap();
    fs::create_dir_all(src_dir.join("数据").join("V1")).unwrap();
    atomic_write_json(
        &src_dir.join("数据").join("原文").join("C001.json"),
        &json!([
            {"id": "C001-B0001", "kind": "heading", "level": 1, "text": "Philosophy"},
            {"id": "C001-B0002", "kind": "paragraph", "text": "Dialectical movement of spirit."}
        ]),
    )
    .unwrap();
    atomic_write_json(
        &src_dir.join("数据").join("V1").join("C001.json"),
        &json!({
            "C001-B0001": "哲学导论",
            "C001-B0002": "辩证运动与精神现象学的展开。"
        }),
    )
    .unwrap();
    import_site_book(
        &src_dir,
        &env.books_dir,
        &env.data_dir,
        "ro-site-book",
        "只读分片哲学书",
        "作者甲",
        "V1",
        "C001",
        0,
        true,
    )
    .unwrap();
    fs::remove_dir_all(&src_dir).unwrap();

    // Step 1: Build shard normally using MockConceptEmbedder("ro-v1")
    let mock_build = MockConceptEmbedder::new("ro-v1");
    let st_build = env.state_with_embedder(true, None, Some(mock_build.clone()));
    let books = st_build.all_indexable_books();
    st_build.vector_engine.trigger_sync_all(books.clone());
    st_build.vector_engine.wait_idle();
    assert_eq!(mock_build.calls(), 1);

    let router_rw = build_router(st_build);
    let (code, _, st_json) =
        send_json(&router_rw, Method::GET, "/api/search/status", loopback(), None, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(st_json["readonly"], false);

    // Step 2: Simulate transfer mtime drift on the imported chapter file
    std::thread::sleep(std::time::Duration::from_millis(20));
    let ch_file = env.books_dir.join("ro-site-book").join("数据").join("V1").join("C001.json");
    let mut raw = fs::read(&ch_file).unwrap();
    raw.push(b'\n');
    fs::write(&ch_file, &raw).unwrap();

    // Step 3: Start read-only AppState and verify /api/search/status + semantic query with 0 passage embeds
    let mock_ro = MockConceptEmbedder::new("ro-v1");
    let st_ro = AppState::from_config(AppConfig {
        app_root: env._tmp.path().to_path_buf(),
        web_dir: env.web_dir.clone(),
        data_dir: env.data_dir.clone(),
        books_dir: env.books_dir.clone(),
        workspace: None,
        direct: false,
        upstream_repo: "Jangtsorngnan/openbook-library".to_string(),
        command_runner: None,
        embedder: Some(mock_ro.clone()),
        vector_readonly: true,
    });
    let router_ro = build_router(st_ro.clone());

    let (code, _, sem) = send_json(
        &router_ro,
        Method::GET,
        "/api/search?mode=semantic&q=concept_alpha_philosophy",
        loopback(),
        None,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(sem["mode"], "semantic");
    assert_eq!(sem["matched_book_ids"], json!(["ro-site-book"]));
    assert_eq!(mock_ro.calls(), 0, "readonly mode must never embed passages");

    let (code, _, ro_status) =
        send_json(&router_ro, Method::GET, "/api/search/status", loopback(), None, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(ro_status["enabled"], true);
    assert_eq!(ro_status["ready"], true);
    assert_eq!(ro_status["indexing"], false);
    assert_eq!(ro_status["readonly"], true);
}
