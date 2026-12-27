use super::*;
use std::fs;

fn setup(root: &std::path::Path) -> Arc<AppState> {
    let book = root.join("books/demo");
    for part in ["原文", "V1"] {
        fs::create_dir_all(book.join("数据").join(part)).unwrap();
    }
    fs::write(book.join("book.json"),json!({"id":"demo","title":"示例","author":"A","color":0,"start":"C001","count":1,"edition":"V1","public":true,"toc":[{"id":"C001","title":"一"}]}).to_string()).unwrap();
    fs::write(
        book.join("数据/原文/C001.json"),
        r#"[{"kind":"paragraph","id":"p","text":"Source[^1]"}]"#,
    )
    .unwrap();
    fs::write(book.join("数据/V1/C001.json"), r#"{"p":"旧[^1]"}"#).unwrap();
    AppState::from_config(crate::AppConfig {
        data_dir: root.into(),
        books_dir: root.join("books"),
        app_root: root.into(),
        web_dir: root.into(),
        workspace: None,
        direct: false,
        embedder: None,
        vector_readonly: true,
    })
}
fn apply(s: &AppState) -> Value {
    execute(
        s,
        false,
        String::new(),
        "apply",
        &json!({"book":"demo","edition":"V1","chapter":"C001","note":"sample"}),
    )
    .unwrap()
}
fn bundle() -> Value {
    json!({"version":2,"rights":true,"bundle":{"format":"open-book-library/revisions/2","book":{"id":"demo","edition":"V1"},"changes":[{"chapter":"C001","id":"p","previous":"旧[^1]","text":"新[^1]"}]}})
}
#[test]
fn scoped_upload_return_conflict_and_withdrawal() {
    let dir = tempfile::tempdir().unwrap();
    let s = setup(dir.path());
    let a = apply(&s);
    let id = &a["id"];
    let user = |action: &str, v: Value| {
        execute(&s, false, a["receipt"].as_str().unwrap().into(), action, &v)
    };
    let admin = |action: &str, v: Value| execute(&s, true, String::new(), action, &v);
    assert!(user("list", json!({})).is_err());
    assert!(user("upload", bundle()).is_err());
    assert!(execute(&s, false, "wrong".into(), "status", &json!({})).is_err());
    admin("authorize", json!({"id":id,"version":1})).unwrap();
    for (ptr, wrong) in [
        ("/bundle/book/edition", "V2"),
        ("/bundle/changes/0/chapter", "C002"),
        ("/bundle/changes/0/text", "丢注码"),
        ("/bundle/changes/0/previous", "stale"),
    ] {
        let mut v = bundle();
        *v.pointer_mut(ptr).unwrap() = json!(wrong);
        assert!(user("upload", v).is_err());
    }
    user("upload", bundle()).unwrap();
    assert!(user("upload", bundle()).is_err());
    assert!(user("status", json!({})).unwrap().get("changes").is_none());
    admin("return", json!({"id":id,"version":3,"feedback":"再核对"})).unwrap();
    let mut retry = bundle();
    retry["version"] = json!(4);
    user("upload", retry).unwrap();
    let v = json!({"id":id,"version":5,"confirm":true,"selected":["p"]});
    assert!(user("prepare", v.clone()).is_err());
    let path = dir.path().join("books/demo/数据/V1/C001.json");
    let old = fs::read(&path).unwrap();
    fs::write(&path, r#"{"p":"修改[^1]"}"#).unwrap();
    assert!(admin("prepare", v.clone()).is_err());
    fs::write(&path, &old).unwrap();
    assert_eq!(admin("prepare", v.clone()).unwrap(), bundle()["bundle"]);
    assert!(admin("prepare", v).is_err());
    user("withdraw", json!({"version":6})).unwrap();
    let sub = admin("inspect", json!({"id":id})).unwrap();
    assert_eq!(sub["changes"], json!([]));
    assert_eq!(sub["status"], "withdrawn");
    assert_eq!(fs::read(path).unwrap(), old);
}

#[test]
fn task_scope_replay_budget_and_human_handoff() {
    let dir = tempfile::tempdir().unwrap();
    let s = setup(dir.path());
    let admin = |action: &str, v: Value| execute(&s, true, String::new(), action, &v);
    let pending = |consent: bool| {
        let a = apply(&s);
        admin("authorize", json!({"id":a["id"],"version":1})).unwrap();
        let mut b = bundle();
        b["consent"] = json!(consent);
        execute(
            &s,
            false,
            a["receipt"].as_str().unwrap().into(),
            "upload",
            &b,
        )
        .unwrap();
        json!({"id":a["id"],"version":3})
    };
    let a = pending(true);
    let b = pending(true);
    let private = pending(false);
    let grant = |items: Value| {
        admin(
            "grant",
            json!({"items":items,"mode":"external","minutes":5,"budget":1,"instruction":"检查标题","confirm":true}),
        )
    };
    assert!(grant(json!([a, private])).is_err());
    let task = grant(json!([a, b])).unwrap();
    let job = &task["task"];
    let id = &a["id"];
    let external = |action: &str, data: Value| {
        execute(
            &s,
            false,
            task["token"].as_str().unwrap().into(),
            action,
            &data,
        )
    };
    let claim = json!({"task":job,"id":id});
    assert!(external("inspect", claim.clone()).is_err());
    assert!(external("claim", json!({"task":job,"id":private["id"]})).is_err());
    let context = external("claim", claim.clone()).unwrap();
    assert_eq!(context["context"]["originals"][0]["original"], "Source[^1]");
    assert!(!context.to_string().contains("sample"));
    assert!(external("claim", claim.clone()).is_err());
    assert!(external("claim", json!({"task":job,"id":b["id"]})).is_err());
    let mut proposal =
        json!({"id":id,"task":job,"report":"核查","edits":[{"id":"p","text":"建议"}]});
    assert!(external("propose", proposal.clone()).is_err());
    proposal["edits"][0]["text"] = json!("建议[^1]");
    external("propose", proposal.clone()).unwrap();
    assert!(external("propose", proposal).is_err());
    let sub = admin("inspect", a.clone()).unwrap();
    assert_eq!(sub["changes"][0]["text"], "新[^1]");
    assert_eq!(sub["draft"]["edits"]["p"], "建议[^1]");
    let prepare = json!({"id":id,"version":4,"confirm":true,"selected":["p"],"use_draft":["p"]});
    assert!(external("prepare", prepare.clone()).is_err());
    admin("discard", json!({"id":id,"version":4})).unwrap();
    assert!(admin("prepare", prepare).is_err());
    let new = grant(json!([b])).unwrap();
    let run = |action: &str| {
        execute(
            &s,
            false,
            new["token"].as_str().unwrap().into(),
            action,
            &json!({"task":new["task"],"id":b["id"],"edits":[],"report":"ok"}),
        )
    };
    run("claim").unwrap();
    admin("revoke", new.clone()).unwrap();
    assert!(run("propose").is_err());
}
