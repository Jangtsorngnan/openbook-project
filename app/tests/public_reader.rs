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

#[tokio::test]
async fn public_reader_never_exposes_direct_workspace_to_remote_or_forwarded_peer() {
    let root=tempfile::tempdir().unwrap();
    let dir=root.path();
    let book=dir.join("books/Private/数据");
    fs::create_dir_all(book.join("原文")).unwrap();
    fs::write(book.join("项目.json"),json!({"title":"LOCAL-PRIVATE-SENTINEL"}).to_string()).unwrap();
    fs::write(book.join("原文/C001.json"),json!([{"id":"C001-B1","kind":"paragraph","text":"PRIVATE"}]).to_string()).unwrap();
    let router=build_router(AppState::from_config(AppConfig{
        app_root:dir.into(),web_dir:dir.join("web"),data_dir:dir.join("data"),
        books_dir:dir.join("books"),workspace:None,direct:true,embedder:None,vector_readonly:true,
    }));
    let get=|path:&str,peer:&str,host:&str,forwarded:bool|{
        let mut req=Request::builder().uri(path).header(header::HOST,host).body(Body::empty()).unwrap();
        if forwarded {req.headers_mut().insert("x-forwarded-for","192.0.2.4".parse().unwrap());}
        req.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        router.clone().oneshot(req)
    };
    let owned=get("/api/books","127.0.0.1:1000","localhost",false).await.unwrap();
    let data:Value=serde_json::from_slice(&owned.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(data["personal_local"],true);
    let book_id=data["books"][0]["id"].as_str().expect("local book");
    let detail=format!("/api/book/{book_id}");
    for (peer,host,forwarded) in [("192.0.2.4:1234","example.test",false),("127.0.0.1:1234","localhost",true)] {
        let response=get("/api/books",peer,host,forwarded).await.unwrap();
        let data:Value=serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(data["personal_local"],false);
        assert!(data["books"].as_array().unwrap().is_empty());
        assert_eq!(get(&detail,peer,host,forwarded).await.unwrap().status(),StatusCode::NOT_FOUND);
    }
    assert_eq!(get("/api/public-library/private.txt","192.0.2.4:1000","example.test",false).await.unwrap().status(),StatusCode::NOT_FOUND);
}
