//! The exact-search projection omits shelf-only fields, never authorities.
use axum::{body::Body, extract::ConnectInfo, http::{Request, StatusCode}};
use http_body_util::BodyExt;
use openbook_server::{AppConfig, AppState, build_router, store::atomic_write_json};
use serde_json::{Value, json};
use std::{fs, net::SocketAddr, path::{Path, PathBuf}};
use tower::ServiceExt;
use tempfile::TempDir;

fn write(path: &Path, value: Value) {
    atomic_write_json(path, &value).unwrap();
}
fn project(title: &str) -> Value {
    json!({"title":title,"author":"fixture-author","edition":"V2","reader_id":"b123456789abc",
        "source_language":"en","target_language":"zh", "edition_languages":{"UNKNOWN":"unknown"},
        "public_tags":["哲学"]})
}
fn add_workspace(root: &Path) -> PathBuf {
    let book=root.join("local-fixture");
    let data=book.join("数据");
    write(&data.join("项目.json"), project("old-title"));
    for (chapter, paragraph) in [("C001","oldbody"),("C002","otherbody")] {
        write(&data.join(format!("原文/{chapter}.json")),json!([{"id":"p","kind":"paragraph","text":paragraph}]));
        write(&data.join(format!("译文/zh/V1/{chapter}.json")),json!({"p":"inheritedword"}));
        write(&data.join(format!("译文/zh/V2/{chapter}.json")),json!({"p":""}));
    }
    write(&data.join("译文/und/UNKNOWN/C001.json"),json!({"p":"othertranslation"}));
    book
}
fn site_book(path: &Path, public: bool) {
    write(&path.join("book.json"),json!({"id":"public-fixture","title":"site-token","author":"site-author","edition":"V1","public":public,"start":"C001","color":0,"count":1,"toc":[{"id":"C001","title":"Chapter","order":null}],"source_language":"en","target_language":"zh"}));
    write(&path.join("数据/原文/C001.json"),json!([{"id":"p","kind":"paragraph","text":"publiccontent"}]));
    write(&path.join("数据/译文/zh/V1/C001.json"),json!({"p":"site translation"}));
}
async fn get(router: &axum::Router, uri: &str, peer: &str, forwarded: bool) -> Value {
    let mut request=Request::builder().uri(uri).header("host","127.0.0.1:8787");
    if forwarded { request=request.header("x-forwarded-for","192.0.2.20"); }
    let mut request=request.body(Body::empty()).unwrap();
    request.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    let response=router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let bytes=response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}
fn hits(value: &Value) -> u64 { value["total_books"].as_u64().unwrap() }

#[tokio::test]
async fn exact_projection_is_fresh_and_does_not_change_full_shelf_languages() {
    let tmp=TempDir::new().unwrap(); let root=tmp.path();
    let workspace=root.join("workspace"); let book=add_workspace(&workspace);let data=book.join("数据");
    let books=root.join("site/books");let site=books.join("public-fixture");site_book(&site,true);
    let web=root.join("web");fs::create_dir_all(&web).unwrap();fs::write(web.join("index.html"),"<title>fixture</title>").unwrap();
    let state=AppState::from_config(AppConfig { app_root:root.into(),web_dir:web,data_dir:root.join("site"),books_dir:books,workspace:Some(workspace),direct:false,embedder:None,vector_readonly:false });
    let router=build_router(state);
    let local="127.0.0.1:12345";let remote="192.0.2.20:12345";
    let title="/api/search?q=old-title&field=title&shelf=local";
    let inherited="/api/search?q=inheritedword&field=content&shelf=local";
    for _ in 0..2 {
        assert_eq!(hits(&get(&router,title,local,false).await),1);
        let result=get(&router,inherited,local,false).await;
        assert_eq!(hits(&result),1);assert_eq!(result["total_hits"],2);
        assert_eq!(hits(&get(&router,title,remote,false).await),0);
        assert_eq!(hits(&get(&router,title,local,true).await),0);
    }
    // Full shelf must still compute actual readable languages, not advertise an
    // unknown language, and keep the unknown edition itself selectable.
    let shelf=get(&router,"/api/books",local,false).await;
    let summary=shelf["books"].as_array().unwrap().iter().find(|x|x["id"]=="b123456789abc").unwrap();
    assert_eq!(summary["source_language"],"en");assert_eq!(summary["translation_languages"],json!(["zh"]));
    assert!(summary["edition_languages"].get("UNKNOWN").is_none());
    assert!(summary["editions"].as_array().unwrap().iter().any(|v|v=="UNKNOWN"));
    // No TTL, even immediate overwrite/rename and same-length title mutation.
    write(&data.join("项目.json"),project("new-title"));
    assert_eq!(hits(&get(&router,title,local,false).await),0);
    assert_eq!(hits(&get(&router,"/api/search?q=new-title&field=title&shelf=local",local,false).await),1);
    write(&data.join("参考/版本继承/V2.json"),json!({}));
    assert_eq!(hits(&get(&router,inherited,local,false).await),0);
    fs::remove_file(data.join("参考/版本继承/V2.json")).unwrap();
    assert_eq!(hits(&get(&router,inherited,local,false).await),1);
    write(&data.join("原文/C001.json"),json!([{"id":"p","kind":"paragraph","text":"newbody"}]));
    assert_eq!(hits(&get(&router,"/api/search?q=oldbody&field=content&shelf=local",local,false).await),0);
    assert_eq!(hits(&get(&router,"/api/search?q=newbody&field=content&shelf=local",local,false).await),1);
    // A server publication withdrawal remains authoritative for a remote visitor.
    let public="/api/search?q=site-token&field=title&shelf=site";
    assert_eq!(hits(&get(&router,public,remote,false).await),1);
    site_book(&site,false);
    assert_eq!(hits(&get(&router,public,remote,false).await),0);
    assert_eq!(hits(&get(&router,"/api/search?q=publiccontent&field=content&shelf=site",remote,false).await),0);
    site_book(&site,true);assert_eq!(hits(&get(&router,public,remote,false).await),1);
    fs::remove_dir_all(book).unwrap();
    assert_eq!(hits(&get(&router,"/api/search?q=new-title&field=title&shelf=local",local,false).await),0);
}
