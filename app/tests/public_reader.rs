// A public reader exposes the curated catalog list, never the personal source
// registry or download API. External fetch permission is scoped to its own page.
use axum::{body::Body, extract::ConnectInfo, http::{Request, StatusCode, header}};
use http_body_util::BodyExt;
use openbook_server::{AppConfig, AppState, build_router};
use serde_json::{Value,json};
use std::{fs, net::SocketAddr};
use tower::ServiceExt;

#[tokio::test]
async fn public_reader_has_curated_sources_and_shared_csp() {
    let root=tempfile::tempdir().unwrap();
    let dir=root.path();
    fs::create_dir_all(dir.join("data/library-downloads")).unwrap();
    fs::create_dir_all(dir.join("web")).unwrap();
    fs::write(dir.join("web/index.html"), "<!doctype html><title>Reader</title>").unwrap();
    fs::write(dir.join("data/library-sources.json"),json!([
        {"name":"公开来源","url":"https://books.example/catalog.json","kind":"community"}
    ]).to_string()).unwrap();
    fs::write(dir.join("data/library-downloads/index.json"),json!({
        "custom":[{"id":"private","name":"Private","url":"https://personal.example/catalog.json","kind":"custom"}],
        "hidden":[],"copies":{}
    }).to_string()).unwrap();
    let router=build_router(AppState::from_config(AppConfig{
        app_root:dir.into(),web_dir:dir.join("web"),data_dir:dir.join("data"),
        books_dir:dir.join("books"),workspace:None,direct:false,embedder:None,vector_readonly:true,
    }));
    let get=|path:&str|{
        let mut req=Request::builder().uri(path).header(header::HOST,"example.com").body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo("192.0.2.4:1234".parse::<SocketAddr>().unwrap()));
        router.clone().oneshot(req)
    };
    let sources=get("/api/public-sources").await.unwrap();
    assert_eq!(sources.status(),StatusCode::OK);
    let data:Value=serde_json::from_slice(&sources.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(data.as_array().unwrap().len(),2);
    assert!(!data.to_string().contains("personal.example"));
    let page=get("/public-read").await.unwrap();
    assert_eq!(page.status(),StatusCode::OK);
    let policy=page.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(policy.contains("connect-src 'self'"));
    assert!(policy.contains("https:"));
    assert!(data.as_array().unwrap().iter().any(|s| s["transport_url"]=="/api/public-library/catalog.json"));
    assert!(!policy.contains("personal.example") && !policy.contains("connect-src *"));
    assert_eq!(get("/").await.unwrap().headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap(),policy);
    assert!(!get("/api/libraries").await.unwrap().status().is_success());
}
