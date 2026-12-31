use super::*;
use crate::{AppConfig, build_router};
use axum::Router;
use axum::extract::{OriginalUri, State};
use axum::http::StatusCode;
use std::sync::Mutex;

#[derive(Default)]
struct Remote {
    paths: Mutex<Vec<String>>,
    content: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl Remote {
    fn publish(&self, source: &str, text: &str, broken: bool) {
        self.publish_chapter(
            source,
            text,
            broken,
            json!([{"id":"p01","kind":"paragraph","text":"Original"}]),
        );
    }

    fn publish_chapter(&self, source: &str, text: &str, broken: bool, original: Value) {
        let mut files = self.content.lock().unwrap();
        let mut books = Vec::new();
        for id in ["shared", "other"] {
            let book = "同名书".to_string() + if id == "other" { "二" } else { "" };
            let mut specs = Vec::new();
            let mut size = 0;
            let original = serde_json::to_vec(&original).unwrap();
            let translation = serde_json::to_vec(&json!({"p01":text})).unwrap();
            let project = serde_json::to_vec(&json!({"title":book,"author":"Author","edition":"V1","source_language":"en","target_language":"zh"})).unwrap();
            for (path, bytes) in [
                ("数据/原文/C001.json", original),
                ("数据/译文/zh/V1/C001.json", translation),
                ("数据/项目.json", project),
            ] {
                size += bytes.len();
                specs.push(json!({"path":path,"bytes":bytes.len(),"sha256":digest(&bytes)}));
                let key = format!("/{source}/{book}/{path}");
                files.insert(
                    key,
                    if broken && path.contains("/V1/") {
                        vec![b'x'; bytes.len()]
                    } else {
                        bytes
                    },
                );
            }
            let manifest = serde_json::to_vec(&json!({"schema":1,"id":id,"bytes":size,"edition":"V1","chapters":["C001"],"files":specs})).unwrap();
            files.insert(format!("/{source}/{book}/manifest.json"), manifest.clone());
            files.insert(format!("/{source}/{book}/数据/资源/封面.svg"), b"<svg/>".to_vec());
            books.push(json!({"cover":if id=="shared" {"数据/资源/封面.svg"} else {"数据/原文/C001.json"},"id":id,"path":book,"title":book,"author":"Author","source_language":"en",
                "target_language":"zh","bytes":size,"locator":{"kind":"repo-relative","manifest":format!("{book}/manifest.json"),
                    "sha256":digest(&manifest)}}));
        }
        files.insert(
            format!("/{source}/catalog.json"),
            serde_json::to_vec(&json!({"schema":1,"books":books})).unwrap(),
        );
    }

    fn seen(&self) -> Vec<String> {
        std::mem::take(&mut *self.paths.lock().unwrap())
    }
}

async fn fixture_file(
    State(remote): State<Arc<Remote>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = percent_encoding::percent_decode_str(uri.path())
        .decode_utf8_lossy()
        .into_owned();
    remote.paths.lock().unwrap().push(path.clone());
    match remote.content.lock().unwrap().get(&path) {
        Some(data) => data.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn start(router: Router) -> (reqwest::Url, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = reqwest::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (base, task)
}

struct Api {
    base: reqwest::Url,
    client: reqwest::Client,
}

impl Api {
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Value,
        expected: StatusCode,
    ) -> Value {
        let response = self
            .client
            .request(method, self.base.join(path).unwrap())
            .header("X-OBL", "1")
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let value: Value = response.json().await.unwrap();
        assert_eq!(status, expected, "{path}: {value}");
        value
    }

    async fn get(&self, path: &str) -> Value {
        self.request(reqwest::Method::GET, path, Value::Null, StatusCode::OK)
            .await
    }

    async fn post(&self, path: &str, body: Value, status: StatusCode) -> Value {
        self.request(reqwest::Method::POST, path, body, status)
            .await
    }

    async fn delete(&self, path: &str) {
        self.request(reqwest::Method::DELETE, path, Value::Null, StatusCode::OK)
            .await;
    }
}

#[tokio::test]
async fn catalog_copy_lifecycle_through_reader_routes() {
    let root = tempfile::tempdir().unwrap();
    let remote = Arc::new(Remote::default());
    remote.publish("A", "甲", false);
    remote.publish("B", "乙", false);
    let (fixture, server) = start(
        Router::new()
            .fallback(fixture_file)
            .with_state(remote.clone()),
    )
    .await;
    let mut state = AppState::from_config(AppConfig {
        app_root: root.path().into(),
        web_dir: root.path().into(),
        data_dir: root.path().join("data"),
        books_dir: root.path().join("site"),
        workspace: None,
        direct: false,
        embedder: None,
        vector_readonly: true,
    });
    atomic_write_json(&state.data_dir.join("library-sources.json"), &json!([
        {"name":"登记的社区来源","url":"https://library.example/curated/catalog.json","kind":"community"}
    ])).unwrap();
    let mut library = Library::new(&state.data_dir);
    library.fixture = Some(fixture);
    let official = Source::builtin().unwrap();
    let mut legacy_registry = Registry::default();
    legacy_registry.hidden.insert(official.id.clone());
    library.save(&legacy_registry).unwrap();
    Arc::get_mut(&mut state).unwrap().library = Some(library);
    let (base, app) = start(build_router(state.clone())).await;
    let api = Api {
        base,
        client: reqwest::Client::builder().no_proxy().build().unwrap(),
    };
    assert_eq!(api.get("/api/books").await["library_downloads"], true);
    let listed = api.get("/api/libraries").await;
    assert_eq!(listed["sources"][0]["id"], official.id);
    assert_eq!(listed["sources"][0]["removable"], false);
    api.request(reqwest::Method::DELETE, &format!("/api/libraries/{}", official.id),
        Value::Null, StatusCode::BAD_REQUEST).await;
    assert_eq!(api.get("/api/libraries").await["sources"][0]["id"], official.id);

    let mut sources = Vec::new();
    let mut ids = Vec::new();
    for (name, kind) in [("A", "community"), ("B", "custom")] {
        let source = api.post("/api/libraries", json!({"name":name,"url":format!("https://library.example/{name}/catalog.json"),"kind":kind}), StatusCode::OK).await;
        let registered = api.get("/api/libraries").await;
        let listed_sources = registered["sources"].as_array().unwrap();
        assert!(
            listed_sources
                .iter()
                .any(|entry| entry["id"] == source["id"] && entry["kind"] == "custom")
        );
        assert!(
            listed_sources
                .iter()
                .any(|entry| entry["name"] == "登记的社区来源" && entry["kind"] == "community")
        );
        let prefix = format!("/api/libraries/{}", source["id"].as_str().unwrap());
        api.post(&format!("{prefix}/catalog"), Value::Null, StatusCode::OK)
            .await;
        let result = api.get(&format!("{prefix}/catalog")).await;
        assert_eq!(result["total"], 2);
        assert_eq!(remote.seen(), [format!("/{name}/catalog.json")]);
        assert_eq!(result["languages"], json!(["en", "zh"]));
        assert_eq!(api.get(&format!("{prefix}/catalog?field=title&q=author")).await["total"], 0);
        assert_eq!(api.get(&format!("{prefix}/catalog?field=author&q=author&language=zh")).await["total"], 2);
        assert_eq!(api.get(&format!("{prefix}/catalog?language=ja")).await["total"], 0);
        assert_eq!(result["books"][0]["cover"], true);
        assert_eq!(result["books"][1]["cover"], false);
        let path = format!("{prefix}/books/shared/cover");
        let response = api.client.get(api.base.join(&path).unwrap()).send().await.unwrap();
        assert_eq!(response.headers()["content-type"], "image/svg+xml");
        assert_eq!(response.headers()["content-security-policy"], crate::routes::SANDBOX_SVG_CSP);
        assert_eq!(response.text().await.unwrap(), "<svg/>");
        assert_eq!(remote.seen(), [format!("/{name}/同名书/数据/资源/封面.svg")]);
        api.request(reqwest::Method::GET, &format!("{prefix}/books/other/cover"), Value::Null, StatusCode::NOT_FOUND).await;
        let foreign = api.client.get(api.base.join(&path).unwrap()).header("sec-fetch-site","cross-site").send().await.unwrap();
        assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
        assert!(remote.seen().is_empty());
        remote.content.lock().unwrap().insert(format!("/{name}/同名书/数据/资源/封面.svg"),vec![0; 512*1024+1]);
        api.request(reqwest::Method::GET, &path, Value::Null, StatusCode::PAYLOAD_TOO_LARGE).await;
        assert_eq!(remote.seen().len(), 1);
        let revision = &result["books"][0]["revision"];
        let downloaded = api
            .post(
                &format!("{prefix}/books/shared"),
                json!({"revision":revision}),
                StatusCode::OK,
            )
            .await;
        assert_eq!(remote.seen().len(), 4);
        ids.push(downloaded["id"].as_str().unwrap().to_owned());
        sources.push(prefix);
    }
    assert_ne!(ids[0], ids[1]);
    let paths: Vec<_> = ids
        .iter()
        .map(|id| format!("/api/book/{id}/chapter/C001?edition=V1"))
        .collect();
    assert!(api.get(&paths[0]).await.to_string().contains('甲'));
    assert!(api.get(&paths[1]).await.to_string().contains('乙'));
    assert_eq!(
        api.get("/api/books").await["books"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(remote.seen().is_empty());

    remote.publish("A", "新版", true);
    let prefix = &sources[0];
    api.post(&format!("{prefix}/catalog"), Value::Null, StatusCode::OK)
        .await;
    let book = &api.get(&format!("{prefix}/catalog")).await["books"][0];
    assert_eq!(book["update"], true);
    remote.seen();
    api.post(
        &format!("{prefix}/books/shared"),
        json!({"revision":book["revision"]}),
        StatusCode::BAD_GATEWAY,
    )
    .await;
    assert!(api.get(&paths[0]).await.to_string().contains('甲'));
    assert!(api.get(&paths[1]).await.to_string().contains('乙'));
    assert_eq!(
        remote.seen(),
        ["/A/同名书/manifest.json", "/A/同名书/数据/译文/zh/V1/C001.json"]
    );

    remote.publish("A", "新版", false);
    let downloaded = api
        .post(
            &format!("{prefix}/books/shared"),
            json!({"revision":book["revision"]}),
            StatusCode::OK,
        )
        .await;
    assert_eq!(downloaded["id"], ids[0]);
    assert!(api.get(&paths[0]).await.to_string().contains("新版"));
    assert_eq!(
        remote.seen(),
        ["/A/同名书/manifest.json", "/A/同名书/数据/译文/zh/V1/C001.json"]
    );
    for invalid in [
        json!([null]),
        json!([{"id":"p01","kind":"heading","level":"bad","text":"Broken"}]),
    ] {
        remote.publish_chapter("A", "损坏版", false, invalid);
        api.post(&format!("{prefix}/catalog"), Value::Null, StatusCode::OK)
            .await;
        let next = api.get(&format!("{prefix}/catalog")).await;
        api.post(
            &format!("{prefix}/books/shared"),
            json!({"revision":next["books"][0]["revision"]}),
            StatusCode::BAD_REQUEST,
        )
        .await;
        assert!(api.get(&paths[0]).await.to_string().contains("新版"));
        assert!(api.get(&paths[1]).await.to_string().contains('乙'));
    }
    api.delete(&format!("{prefix}/catalog")).await;
    api.delete(prefix).await;
    let library = state.library.as_ref().unwrap();
    let abandoned = library.copies_root().join(".stage-A1b2C3");
    fs::create_dir(&abandoned).unwrap();
    fs::write(abandoned.join("partial"), "download interrupted").unwrap();
    api.delete("/api/libraries/catalogs").await;
    assert!(!abandoned.exists());
    assert_eq!(
        api.get(&format!("{}/catalog", sources[1])).await["cached"],
        false
    );
    assert!(api.get(&paths[1]).await.to_string().contains('乙'));
    assert!(api.get(&paths[0]).await.to_string().contains("新版"));
    server.abort();
    let remove_path = format!("/api/libraries/copies/{}", ids[0]);
    let library = state.library.as_ref().unwrap();
    let registry = library.registry().unwrap();
    let snapshot = library.snapshot(&registry.copies[&ids[0]]).unwrap();
    let edit = snapshot.join("book/数据/个人校订.txt");
    fs::write(&edit, "keep").unwrap();
    api.request(
        reqwest::Method::DELETE,
        &remove_path,
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(fs::read_to_string(&edit).unwrap(), "keep");
    assert!(api.get(&paths[0]).await.to_string().contains("新版"));
    fs::remove_file(edit).unwrap();
    api.delete(&remove_path).await;
    assert!(!snapshot.exists());
    api.request(
        reqwest::Method::GET,
        &paths[0],
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert!(api.get(&paths[1]).await.to_string().contains('乙'));
    app.abort();
}

#[test]
fn source_links_match_shared_client_contract() {
    let fixture: Value = serde_json::from_str(include_str!("../../tests/fixtures/source-links.json")).unwrap();
    assert_eq!(
        catalog_url(OFFICIAL_URL).unwrap().as_str(),
        fixture["official_url"].as_str().unwrap()
    );
    for case in fixture["cases"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        match case["expected"].as_str() {
            Some(expected) => assert_eq!(catalog_url(input).unwrap().as_str(), expected, "{input}"),
            None => assert!(catalog_url(input).is_err(), "{input}"),
        }
    }
}

#[test]
fn rejects_invalid_catalog_locations() {
    let unsafe_locations = [
        "https://user:secret@example.com/catalog.json",
        "https://example.com/catalog.json?token=example",
        "http://example.com/catalog.json",
    ];
    for address in unsafe_locations {
        assert!(catalog_url(address).is_err());
    }
    let fixture = |path: &str, locator: &str| {
        serde_json::to_vec(&json!({"schema":1,"books":[{
            "id":"sample","path":path,"title":"Sample","bytes":1,
            "locator":{"kind":"repo-relative","manifest":locator,"sha256":"a".repeat(64)}
        }]}))
        .unwrap()
    };
    for (path, locator) in [
        ("../outside", "../outside/manifest.json"),
        ("book", "https://example.org/book/manifest.json"),
        ("book", "book/%2e%2e/manifest.json"),
        ("book\\outside", "book\\outside/manifest.json"),
    ] {
        assert!(parse_catalog(&fixture(path, locator)).is_err());
    }
}

#[tokio::test]
async fn rejects_nonlocal_download_access() {
    let root = tempfile::tempdir().unwrap();
    let mut state = AppState::from_config(AppConfig {
        app_root: root.path().into(),
        web_dir: root.path().into(),
        data_dir: root.path().into(),
        books_dir: root.path().join("site"),
        workspace: None,
        direct: false,
        embedder: None,
        vector_readonly: true,
    });
    Arc::get_mut(&mut state).unwrap().library = Some(Library::new(root.path()));
    let (base, app) = start(build_router(state)).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let target = base.join("/api/libraries").unwrap();
    for (header, value) in [
        ("Host", "public.example"),
        ("X-Forwarded-For", "203.0.113.10"),
        ("Sec-Fetch-Site", "cross-site"),
    ] {
        assert_eq!(
            client
                .get(target.clone())
                .header(header, value)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        client
            .post(target)
            .json(&json!({"name":"Book","url":"https://library.example/catalog.json"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    app.abort();
}


#[tokio::test]
async fn federated_registry_pause_keeps_private_copy_and_only_builtin_proxy() {
    let root = tempfile::tempdir().unwrap();
    let remote = Arc::new(Remote::default());
    remote.publish("A", "艺术分仓", false);
    remote.publish("B", "社科分仓", false);
    let (fixture, fixture_task) = start(
        Router::new().fallback(fixture_file).with_state(remote.clone())
    ).await;
    let mut state = AppState::from_config(AppConfig {
        app_root: root.path().into(), web_dir: root.path().into(),
        data_dir: root.path().join("data"), books_dir: root.path().join("site"),
        workspace: None, direct: false, embedder: None, vector_readonly: true,
    });
    let config = state.data_dir.join("library-sources.json");
    atomic_write_json(&config, &json!([
        {"name":"艺术","url":"https://library.example/A/catalog.json","kind":"official",
         "category":"艺术","description":"艺术公开分仓","extra":"keep"},
        {"name":"社科","url":"https://library.example/B/catalog.json","kind":"community",
         "category":"社科","status":"active"},
        {"name":"已停用","url":"https://library.example/C/catalog.json","kind":"official",
         "category":"杂库","status":"disabled"}
    ])).unwrap();
    crate::auth::set_password(state.auth.account_path(), "not-real-password").unwrap();
    let token = state.auth.login("127.0.0.1".parse().unwrap(), "not-real-password".into()).await.unwrap();
    let cookie = format!("{}={}", crate::auth::SESSION_COOKIE, token);
    let mut library = Library::new(&state.data_dir);
    library.fixture = Some(fixture);
    Arc::get_mut(&mut state).unwrap().library = Some(library);
    let (base, server_task) = start(build_router(state.clone())).await;
    let api = Api { base, client: reqwest::Client::builder().no_proxy().build().unwrap() };
    let listed = api.get("/api/public-sources").await;
    let entries = listed.as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries[0]["transport_url"].is_string());
    assert!(entries[1].get("transport_url").is_none());
    assert_eq!(entries[1]["category"], "艺术");
    assert_eq!(entries[1]["description"], "艺术公开分仓");
    assert_eq!(entries[1]["status"], "active");
    let a = entries[1]["id"].as_str().unwrap().to_owned();
    let b = entries[2]["id"].as_str().unwrap().to_owned();
    let prefix = format!("/api/libraries/{a}");
    assert!(remote.seen().is_empty(), "root index must not fetch any branch");
    api.post(&format!("{prefix}/catalog"), Value::Null, StatusCode::OK).await;
    assert_eq!(remote.seen(), ["/A/catalog.json"]);
    let one = api.get(&format!("{prefix}/catalog")).await["books"][0].clone();
    let copy = api.post(&format!("{prefix}/books/shared"),
        json!({"revision":one["revision"]}), StatusCode::OK).await;
    let local_id = copy["id"].as_str().unwrap();
    let read_path = format!("/api/book/{local_id}/chapter/C001?edition=V1");
    assert!(api.get(&read_path).await.to_string().contains("艺术分仓"));
    remote.seen();

    // Subscribe voluntarily while the same canonical source is still official.
    let custom = api.post("/api/libraries", json!({"name":"个人订阅","url":"https://library.example/A/catalog.json"}), StatusCode::OK).await;
    assert_eq!(custom["id"], a);
    let public_before = api.get("/api/public-sources").await;
    assert!(public_before.as_array().unwrap().iter().any(|s| s["id"]==a && s["kind"]=="official"));
    let subscriptions = state.library.as_ref().unwrap().registry().unwrap().custom;
    assert_eq!(subscriptions.len(), 1);
    assert_eq!(subscriptions[0].id, a);
    assert!(remote.seen().is_empty());
    api.request(reqwest::Method::GET, "/api/public-sources/manage", Value::Null, StatusCode::FORBIDDEN).await;
    api.request(reqwest::Method::PUT, "/api/public-sources/manage",
        json!({"id":a,"status":"disabled"}), StatusCode::FORBIDDEN).await;
    let manage = api.client.get(api.base.join("/api/public-sources/manage").unwrap())
        .header("cookie",&cookie).send().await.unwrap();
    assert_eq!(manage.status(), StatusCode::OK);
    assert_eq!(manage.json::<Value>().await.unwrap()["sources"].as_array().unwrap().len(), 3);
    for (headers, body, status) in [
        (false, json!({"id":a,"status":"disabled"}), StatusCode::FORBIDDEN),
        (true, json!({"id":entries[0]["id"],"status":"disabled"}), StatusCode::BAD_REQUEST),
        (true, json!({"id":a,"status":"disabled"}), StatusCode::OK),
    ] {
        let mut request = api.client.put(api.base.join("/api/public-sources/manage").unwrap())
            .header("cookie",&cookie).json(&body);
        if headers { request = request.header("X-OBL","1"); }
        assert_eq!(request.send().await.unwrap().status(), status);
    }
    let after = api.get("/api/public-sources").await;
    assert!(!after.as_array().unwrap().iter().any(|s| s["id"] == a));
    assert!(after.as_array().unwrap().iter().any(|s| s["id"] == b));
    assert!(api.get(&read_path).await.to_string().contains("艺术分仓"));
    assert!(remote.seen().is_empty(), "pause itself must not refresh");
    let saved: Vec<Value> = read_default(&config).unwrap();
    assert_eq!(saved[0]["status"], "disabled");
    assert_eq!(saved[0]["extra"], "keep");

    // The pre-existing manual subscription survives and may fetch in the
    // private client, but must not re-enter the public registry.
    let visible = api.get("/api/libraries").await;
    assert!(visible["sources"].as_array().unwrap().iter().any(|s| s["id"]==a && s["kind"]=="custom"));
    assert!(!api.get("/api/public-sources").await.as_array().unwrap().iter().any(|s| s["id"]==a));
    api.post(&format!("{prefix}/catalog"), Value::Null, StatusCode::OK).await;
    assert_eq!(remote.seen(), ["/A/catalog.json"]);
    assert_eq!(visible["copies"].as_array().unwrap().len(), 1);

    // A paused registration that was never subscribed cannot be fetched.
    let pause_b = api.client.put(api.base.join("/api/public-sources/manage").unwrap())
        .header("cookie",&cookie).header("X-OBL","1")
        .json(&json!({"id":b,"status":"disabled"})).send().await.unwrap();
    assert_eq!(pause_b.status(), StatusCode::OK);
    api.post(&format!("/api/libraries/{b}/catalog"), Value::Null, StatusCode::NOT_FOUND).await;
    assert!(remote.seen().is_empty(), "unsubscribed paused source must not refresh");
    let restore = api.client.put(api.base.join("/api/public-sources/manage").unwrap())
        .header("cookie",&cookie).header("X-OBL","1")
        .json(&json!({"id":a,"status":"active"})).send().await.unwrap();
    assert_eq!(restore.status(), StatusCode::OK);
    assert!(api.get("/api/public-sources").await.as_array().unwrap().iter().any(|s| s["id"]==a));
    assert!(api.get(&read_path).await.to_string().contains("艺术分仓"));
    fixture_task.abort();
    server_task.abort();
}

fn root_fixture(status: &str) -> Value {
    let source = Source::new("登记 A","https://library.example/A/catalog.json",SourceKind::Community).unwrap();
    json!({"schema":1,"revision":"fixture-1","sources":[{
        "id":source.id,"name":source.name,"url":source.url,"kind":"community",
        "status":status,"category":"测试","description":"合成来源"
    }]})
}

#[tokio::test]
async fn fixed_root_fallback_stale_and_explicit_subscription() {
    let root = tempfile::tempdir().unwrap();
    let remote = Arc::new(Remote::default());
    remote.publish("A","合成",false);
    let root_path = "/jangtsorngnan/openbook-public-library/main/sources.json";
    remote.content.lock().unwrap().insert(root_path.into(),serde_json::to_vec(&root_fixture("active")).unwrap());
    let (fixture, server) = start(Router::new().fallback(fixture_file).with_state(remote.clone())).await;
    let mut state = AppState::from_config(AppConfig {
        app_root:root.path().into(),web_dir:root.path().into(),data_dir:root.path().join("data"),
        books_dir:root.path().join("site"),workspace:None,direct:false,embedder:None,vector_readonly:true,
    });
    let mut lib=Library::new(&state.data_dir);
    lib.fixture=Some(fixture);
    Arc::get_mut(&mut state).unwrap().library=Some(lib);
    let (base, app)=start(build_router(state.clone())).await;
    let api=Api{base,client:reqwest::Client::builder().no_proxy().build().unwrap()};
    let library=state.library.as_ref().unwrap();
    let id=root_fixture("active")["sources"][0]["id"].as_str().unwrap().to_owned();

    let response=api.client.get(api.base.join("/api/public-sources").unwrap()).send().await.unwrap();
    assert_eq!(response.headers()["x-openbook-registry"],"git");
    assert!(response.headers()["x-openbook-registry-time"].to_str().unwrap().parse::<u64>().is_ok());
    let rows:Value=response.json().await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(),2);
    assert_eq!(remote.seen(),[root_path]);
    assert_eq!(api.get("/api/libraries").await["sources"].as_array().unwrap().len(),2);
    assert!(remote.seen().is_empty());
    let catalog=format!("/api/libraries/{id}/catalog");
    api.post(&catalog,Value::Null,StatusCode::OK).await;
    assert_eq!(remote.seen(),["/A/catalog.json"]);

    // Expired offline cache permits directory display only; downloading and
    // remote previews are blocked. A failed root fetch is negatively cached.
    atomic_write_json(&library.root_cache_path(),&PublicRootCache{fetched_at:now_ms()-ROOT_TTL_MS-1,root:root_fixture("active")}).unwrap();
    root_attempts().lock().unwrap().remove(&library.root);
    remote.content.lock().unwrap().remove(root_path);
    let response=api.client.get(api.base.join("/api/public-sources").unwrap()).send().await.unwrap();
    assert_eq!(response.headers()["x-openbook-registry"],"cache");
    assert_eq!(remote.seen(),[root_path]);
    let list=api.get("/api/libraries").await;
    assert_eq!(list["sources"][1]["stale"],true);
    let cached=api.get(&catalog).await;
    assert_eq!(cached["books"][0]["available"],false);
    assert_eq!(cached["books"][0]["stale"],true);
    api.post(&catalog,Value::Null,StatusCode::CONFLICT).await;
    assert!(remote.seen().is_empty());
    let restarted=Library::new(&state.data_dir);
    assert_eq!(restarted.public_registration().unwrap().1,"cache");
    api.post("/api/libraries",json!({"name":"自己的订阅","url":"https://library.example/A/catalog.json"}),StatusCode::OK).await;
    assert_eq!(api.get("/api/libraries").await["sources"][1]["kind"],"custom");
    api.post(&catalog,Value::Null,StatusCode::OK).await;
    assert_eq!(remote.seen(),["/A/catalog.json"]);

    // Explicit empty maintainer configuration is authoritative, even with an
    // existing cache. Removing it permits fixed-root refresh again.
    atomic_write_json(&library.configured_path(),&json!([])).unwrap();
    let response=api.client.get(api.base.join("/api/public-sources").unwrap()).send().await.unwrap();
    assert_eq!(response.headers()["x-openbook-registry"],"configured");
    assert_eq!(response.json::<Value>().await.unwrap().as_array().unwrap().len(),1);
    assert!(remote.seen().is_empty());
    fs::remove_file(library.configured_path()).unwrap();
    root_attempts().lock().unwrap().remove(&library.root);
    remote.content.lock().unwrap().insert(root_path.into(),serde_json::to_vec(&root_fixture("disabled")).unwrap());
    let response=api.client.get(api.base.join("/api/public-sources").unwrap()).send().await.unwrap();
    assert_eq!(response.headers()["x-openbook-registry"],"git");
    assert_eq!(response.json::<Value>().await.unwrap().as_array().unwrap().len(),1);
    let active=api.get("/api/libraries").await;
    assert_eq!(active["sources"][1]["kind"],"custom");
    assert_eq!(remote.seen(),[root_path]);
    assert_eq!(library.root_cache().unwrap().root["sources"][0]["status"],"disabled");

    // The root may legitimately contain its full 31 registered rows,
    // including disabled ones. Its size does not consume personal slots
    // or block previously acquired books from unrelated personal sources.
    let mut full_root=root_fixture("disabled");
    for i in 0..30 {
        let source=Source::new(&format!("Root {i}"),&format!("https://library.example/root{i}/catalog.json"),SourceKind::Community).unwrap();
        full_root["sources"].as_array_mut().unwrap().push(json!({
            "id":source.id,"name":source.name,"url":source.url,"kind":"community",
            "status":"active","category":"","description":""
        }));
    }
    atomic_write_json(&library.root_cache_path(),&PublicRootCache{fetched_at:now_ms(),root:full_root}).unwrap();
    remote.publish("B","私人订阅译文",false);
    let private=api.post("/api/libraries",json!({"name":"B","url":"https://library.example/B/catalog.json"}),StatusCode::OK).await;
    let private_id=private["id"].as_str().unwrap();
    let private_catalog=format!("/api/libraries/{private_id}/catalog");
    api.post(&private_catalog,Value::Null,StatusCode::OK).await;
    let entry=api.get(&private_catalog).await;
    let downloaded=api.post(&format!("/api/libraries/{private_id}/books/shared"),json!({"revision":entry["books"][0]["revision"]}),StatusCode::OK).await;
    let download_id=downloaded["id"].as_str().unwrap();
    let visible=api.get("/api/libraries").await;
    assert!(visible["sources"].as_array().unwrap().iter().any(|s|s["id"]==private_id && s["kind"]=="custom"));
    assert!(visible["copies"].as_array().unwrap().iter().any(|c|c["id"]==download_id && c["available"]==true));
    assert!(api.get("/api/books").await["books"].as_array().unwrap().iter().any(|b|b["id"]==download_id));
    let public=api.get("/api/public-sources").await;
    assert_eq!(public.as_array().unwrap().len(),31);
    assert!(!public.as_array().unwrap().iter().any(|s|s["id"]==id || s["id"]==private_id));
    let mut registry=library.registry().unwrap();
    while registry.custom.len() < MAX_SOURCES-1 {
        let index=registry.custom.len();
        registry.custom.push(Source::new(&format!("Personal {index}"),&format!("https://library.example/manual{index}/catalog.json"),SourceKind::Custom).unwrap());
    }
    library.save(&registry).unwrap();
    api.post("/api/libraries",json!({"name":"Overflow","url":"https://library.example/overflow/catalog.json"}),StatusCode::PAYLOAD_TOO_LARGE).await;
    let still_visible=api.get("/api/libraries").await;
    assert!(still_visible["sources"].as_array().unwrap().iter().any(|s|s["id"]==private_id));
    assert!(still_visible["copies"].as_array().unwrap().iter().any(|c|c["id"]==download_id && c["available"]==true));

    let mut malformed=root_fixture("active");
    malformed["sources"][0]["id"]=json!("wrong-id");
    assert!(parse_root(&malformed).is_err());
    let mut long_name=root_fixture("active");
    long_name["sources"][0]["name"]=json!("书".repeat(41));
    assert!(parse_root(&long_name).is_err());
    long_name["sources"][0]["name"]=json!("书".repeat(40));
    long_name["sources"][0]["category"]=json!("📚".repeat(40));
    assert!(parse_root(&long_name).is_ok());
    long_name["sources"][0]["description"]=json!("bad\u{85}");
    assert!(parse_root(&long_name).is_err());
    let mut duplicate=root_fixture("active");
    let row=duplicate["sources"][0].clone();
    duplicate["sources"].as_array_mut().unwrap().push(row);
    assert!(parse_root(&duplicate).is_err());
    let mut overwrite=root_fixture("active");
    let builtin=Source::builtin().unwrap();
    overwrite["sources"][0]["id"]=json!(builtin.id);
    overwrite["sources"][0]["url"]=json!(builtin.url);
    assert!(parse_root(&overwrite).is_err());
    app.abort();server.abort();
}

#[cfg(feature = "mobile-ipc")]
#[tokio::test]
async fn catalog_copy_lifecycle_through_mobile_ipc_without_wan() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use crate::mobile_ipc::test_catalog_json;
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("web")).unwrap();
    fs::write(root.path().join("web/index.html"), "<title>fixture</title>").unwrap();
    let mut state = crate::mobile_sandbox::make_catalog_state(root.path()).unwrap();
    // A configured empty registration list disables external root discovery.
    atomic_write_json(&state.data_dir.join("library-sources.json"), &json!([])).unwrap();
    let remote = Arc::new(Remote::default());
    remote.publish("A", "甲", false);
    let (fixture, server) = start(Router::new().fallback(fixture_file).with_state(remote.clone())).await;
    Arc::get_mut(&mut state).unwrap().library.as_mut().unwrap().fixture = Some(fixture);
    let router = build_router(state);
    let call = |input: Value, mutation: bool| {
        let router = router.clone();
        async move {
            let (status, value) = test_catalog_json(router, input, mutation).await.unwrap();
            assert_eq!(status, 200, "{value}");
            value
        }
    };
    let payload = STANDARD.encode(json!({"name":"A","url":"https://library.example/A/catalog.json"}).to_string());
    let added = call(json!({"method":"POST","path":["api","libraries"],"body_b64":payload}), true).await;
    let source = added["id"].as_str().unwrap();
    call(json!({"method":"POST","path":["api","libraries",source,"catalog"]}), true).await;
    let listing = call(json!({"method":"GET","path":["api","libraries",source,"catalog"],"query":{"language":"zh","page":"0"}}), false).await;
    assert_eq!(listing["total"], 2);
    let revision = listing["books"][0]["revision"].as_str().unwrap();
    let download_payload = STANDARD.encode(json!({"revision":revision}).to_string());
    let downloaded = call(json!({"method":"POST","path":["api","libraries",source,"books","shared"],"body_b64":download_payload}), true).await;
    let id = downloaded["id"].as_str().unwrap();
    assert!(Library::is_copy_key(id));
    let chapter = json!({"method":"GET","path":["api","book",id,"chapter","C001"],"edition":"V1"});
    assert!(call(chapter.clone(), false).await.to_string().contains('甲'));
    assert_eq!(remote.seen().len(), 5); // catalog + manifest + three data files
    drop(call);
    drop(router);
    server.abort(); // Offline relaunch: no remote fixture and no external discovery.
    let restarted = build_router(crate::mobile_sandbox::make_catalog_state(root.path()).unwrap());
    let (status, chapter) = test_catalog_json(restarted.clone(), chapter, false).await.unwrap();
    assert_eq!(status, 200);
    assert!(chapter.to_string().contains('甲'));
    let (status, books) = test_catalog_json(restarted.clone(), json!({"method":"GET","path":["api","books"]}), false).await.unwrap();
    assert_eq!(status, 200);
    assert!(books["books"].as_array().unwrap().iter().any(|book| book["id"] == id));
    assert!(test_catalog_json(restarted.clone(), json!({"method":"DELETE","path":["api","libraries","copies",id]}), false).await.is_err());
    assert_eq!(test_catalog_json(restarted.clone(), json!({"method":"DELETE","path":["api","libraries","copies",id]}), true).await.unwrap().0, 200);
    let (_, books) = test_catalog_json(restarted, json!({"method":"GET","path":["api","books"]}), false).await.unwrap();
    assert!(!books["books"].as_array().unwrap().iter().any(|book| book["id"] == id));
}
