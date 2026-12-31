use super::*;
use std::fs;

fn setup(root: &std::path::Path) -> Arc<AppState> {
    let book = root.join("books/demo");
    for part in ["原文", "译文/zh/V1"] {
        fs::create_dir_all(book.join("数据").join(part)).unwrap();
    }
    fs::write(book.join("book.json"),json!({"id":"demo","title":"示例","author":"A","color":0,"start":"C001","count":1,"edition":"V1","public":true,"toc":[{"id":"C001","title":"一"}]}).to_string()).unwrap();
    fs::write(
        book.join("数据/原文/C001.json"),
        r#"[{"kind":"paragraph","id":"p","text":"Source[^1]"}]"#,
    )
    .unwrap();
    fs::write(book.join("数据/译文/zh/V1/C001.json"), r#"{"p":"旧[^1]"}"#).unwrap();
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
    let returned = admin("inspect", json!({"id":id})).unwrap();
    assert_eq!(returned["prior"]["changes"][0]["text"], "新[^1]");
    assert_eq!(returned["prior"]["version"], 3);
    assert_eq!(returned["changes"], json!([]));
    let mut retry = bundle();
    retry["version"] = json!(4);
    user("upload", retry).unwrap();
    let v = json!({"id":id,"version":5,"confirm":true,"selected":["p"]});
    assert!(user("prepare", v.clone()).is_err());
    let path = dir.path().join("books/demo/数据/译文/zh/V1/C001.json");
    let old = fs::read(&path).unwrap();
    fs::write(&path, r#"{"p":"修改[^1]"}"#).unwrap();
    assert!(admin("prepare", v.clone()).is_err());
    fs::write(&path, &old).unwrap();
    let prepared = admin("prepare", v.clone()).unwrap();
    assert_eq!(prepared, bundle()["bundle"]);
    assert!(admin("prepare", v).is_err());
    let export = json!({"id":id,"version":6});
    assert!(user("reexport", export.clone()).is_err());
    assert_eq!(admin("inspect", json!({"id":id})).unwrap()["prepared_digest"], digest(prepared.to_string()));
    assert!(admin("inspect", json!({"id":id})).unwrap().get("prepared").is_none());
    assert_eq!(admin("reexport", export.clone()).unwrap(), prepared);
    assert_eq!(admin("reexport", export.clone()).unwrap(), prepared);
    user("withdraw", json!({"version":6})).unwrap();
    let sub = admin("inspect", json!({"id":id})).unwrap();
    assert_eq!(sub["changes"], json!([]));
    assert_eq!(sub["status"], "withdrawn");
    assert!(sub["prior"].is_null());
    assert!(admin("reexport", export).is_err());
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
        if consent {
            b["recipient"] = json!(tasks::selected_recipient(Some(&json!("test-external")), s.ai_enabled).unwrap().unwrap());
        }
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
            json!({"items":items,"mode":"external","recipient":"test-external","minutes":5,"budget":1,"instruction":"检查标题","confirm":true}),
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

#[test]
fn prepared_stale_bundle_is_invalidated_and_cannot_reappear() {
    let dir = tempfile::tempdir().unwrap();
    let s = setup(dir.path());
    let a = apply(&s);
    let admin = |action: &str, v: Value| execute(&s, true, String::new(), action, &v);
    admin("authorize", json!({"id":a["id"],"version":1})).unwrap();
    execute(&s, false, a["receipt"].as_str().unwrap().into(), "upload", &bundle()).unwrap();
    let prepare = json!({"id":a["id"],"version":3,"confirm":true,"selected":["p"]});
    let exported = admin("prepare", prepare).unwrap();
    // Simulate a lost HTTP response / reopening database: re-export exact candidate.
    let export = json!({"id":a["id"],"version":4});
    assert_eq!(admin("reexport", export.clone()).unwrap(), exported);
    let path = dir.path().join("books/demo/数据/译文/zh/V1/C001.json");
    let old = fs::read(&path).unwrap();
    fs::write(&path, r#"{"p":"新底本[^1]"}"#).unwrap();
    assert!(admin("reexport", export.clone()).is_err());
    let invalidated = admin("inspect", json!({"id":a["id"]})).unwrap();
    assert_eq!(invalidated["status"], "pending");
    assert_eq!(invalidated["version"], 5);
    assert_eq!(invalidated["has_prepared"], false);
    fs::write(&path, old).unwrap();
    assert!(admin("reexport", export).is_err());
    assert!(admin("reexport", json!({"id":a["id"],"version":5})).is_err());
}

#[test]
fn request_retry_scope_cap_and_expiry_release_capacity() {
    let dir = tempfile::tempdir().unwrap();
    let s = setup(dir.path());
    let submit = |v: Value| execute(&s, false, String::new(), "apply", &v);
    let request = json!({"book":"demo","edition":"V1","chapter":"C001","note":"sample","request_key":"a".repeat(64)});
    let a = submit(request.clone()).unwrap();
    assert_eq!(submit(request.clone()).unwrap(), a);
    let mut wrong = request.clone();
    wrong["note"] = json!("different");
    assert!(submit(wrong).is_err());
    let admin = |action: &str, v: Value| execute(&s, true, String::new(), action, &v);
    let mut requests = vec![a.clone()];
    for i in 1..MAX_REQUESTS_PER_SCOPE {
        requests.push(submit(json!({"book":"demo","edition":"V1","chapter":"C001","note":format!("sample{i}")})).unwrap());
    }
    assert!(submit(json!({"book":"demo","edition":"V1","chapter":"C001","note":"over limit"})).is_err());
    admin("authorize", json!({"id":a["id"],"version":1})).unwrap();
    let db = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    // Deterministically expire requested and authorized rows, no sleep.
    for old in &requests {
        let id = old["id"].as_str().unwrap();
        let data: String = db.query_row("SELECT data FROM submissions WHERE id=?", [id], |r| r.get(0)).unwrap();
        let mut sub: Submission = serde_json::from_str(&data).unwrap();
        sub.expires = 1;
        db.execute("UPDATE submissions SET data=?,expires=1 WHERE id=?", params![json!(sub).to_string(),id]).unwrap();
    }
    let new = submit(json!({"book":"demo","edition":"V1","chapter":"C001","note":"new request"})).unwrap();
    assert_eq!(new["status"], "requested");
    let expired = execute(&s, false, a["receipt"].as_str().unwrap().into(), "status", &json!({})).unwrap();
    assert_eq!(expired["status"], "closed");
    assert_eq!(expired["feedback"], "申请已过期，请重新申请");
    assert!(submit(request).is_err());
    let expired_admin = admin("inspect", json!({"id":a["id"]})).unwrap();
    assert_eq!(expired_admin["note"], "");
    assert_eq!(expired_admin["changes"], json!([]));
}

#[test]
fn byok_grant_rejects_recipient_tampering_without_charging() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = setup(dir.path());
    Arc::get_mut(&mut s).expect("setup owns the only Arc").ai_enabled = true;
    // Public metadata hints only; don't send arbitrary stored values.
    let metadata = dir.path().join("books/demo/book.json");
    let mut info: Value = serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
    info["source_language"] = json!("English");
    info["target_language"] = json!("ja");
    info["edition_languages"] = json!({"V1":"zh"});
    info["private_note"] = json!("not for model");
    fs::write(&metadata, info.to_string()).unwrap();
    let a = apply(&s);
    let admin = |action: &str, v: Value| execute(&s, true, String::new(), action, &v);
    admin("authorize", json!({"id":a["id"],"version":1})).unwrap();
    let profile = tasks::selected_recipient(Some(&json!("test-byok")), true).unwrap().unwrap();
    let mut b = bundle();
    b["recipient"] = json!(profile);
    let mut replaced = b.clone();
    replaced["recipient"]["endpoint"] = json!("https://other.example/v1/chat/completions");
    let submit = |v: &Value| execute(&s, false, a["receipt"].as_str().unwrap().into(), "upload", v);
    assert!(submit(&replaced).is_err());
    submit(&b).unwrap();
    let grant = admin("grant", json!({"mode":"byok","recipient":"test-byok","items":[{"id":a["id"],"version":3}],"minutes":5,"budget":1,"instruction":"verify","confirm":true})).unwrap();
    let begin = |endpoint: &str, model: &str| admin("begin_model", json!({"task":grant["task"],"id":a["id"],"endpoint":endpoint,"model":model}));
    assert!(begin("https://evil.example/v1", "test-model").is_err());
    assert!(begin("https://example.com/v1", "different").is_err());
    let remaining = || admin("tasks",json!({})).unwrap()["tasks"][0]["remaining"].as_u64().unwrap();
    assert_eq!(remaining(), 1);
    let claimed = begin("https://example.com/v1/chat/completions", "test-model").unwrap();
    assert_eq!(claimed["context"]["source_language"], "en");
    assert_eq!(claimed["context"]["target_language"], "zh");
    assert!(!claimed.to_string().contains("not for model"));
    assert_eq!(remaining(), 0);
    assert!(begin("https://example.com/v1/chat/completions", "test-model").is_err());

    let proposal = json!({"task":grant["task"],"id":a["id"],"report":"校对候选","edits":[{"id":"p","text":"建议[^1]"}]});
    assert!(admin("finish_model",proposal.clone()).is_err());
    for reviewed in [json!([]),json!(["unknown"]),json!(["p","p"]),json!([0]),json!("p"),Value::Null] {
        let mut invalid = proposal.clone();
        invalid["reviewed"] = reviewed;
        assert!(admin("finish_model",invalid).is_err());
    }
    let unchanged = admin("inspect",json!({"id":a["id"]})).unwrap();
    assert!(unchanged["draft"].is_null());
    assert_eq!(unchanged["version"],3);
    let mut valid = proposal;
    valid["reviewed"] = json!(["p"]);
    admin("finish_model",valid.clone()).unwrap();
    let inspected = admin("inspect",json!({"id":a["id"]})).unwrap();
    assert_eq!(inspected["changes"][0]["text"],"新[^1]");
    assert_eq!(inspected["draft"]["edits"]["p"],"建议[^1]");
    assert_eq!(inspected["version"],4);
    assert!(admin("finish_model",valid).is_err());
}

#[test]
fn legacy_request_migrates_indexed_scope_and_expiry_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = setup(dir.path());
    let db = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    db.execute_batch("CREATE TABLE submissions(id TEXT PRIMARY KEY,receipt TEXT UNIQUE,status TEXT,updated INTEGER,data TEXT);").unwrap();
    let old = "a".repeat(32);
    let active = "b".repeat(32);
    let current = now();
    for (id, token, updated) in [(&old,"expired",current.saturating_sub(REQUEST_TTL+1)),(&active,"active", current)] {
        let legacy = json!({"id":id,"book":"demo","edition":"V1","chapter":"C001","note":"old","status":"requested","version":1,"expires":0,"base":"","feedback":"","changes":[],"consent":false,"draft":null});
        db.execute("INSERT INTO submissions VALUES(?,?,?,?,?)",params![id,digest(token),"requested",updated,legacy.to_string()]).unwrap();
    }
    drop(db);
    // An invalid public request must not roll back the migration or expiry work.
    assert!(execute(&s,false,"invalid".into(),"status",&json!({})).is_err());
    let db = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    let closed: String = db.query_row("SELECT status FROM submissions WHERE id=?",[&old],|r|r.get(0)).unwrap();
    assert_eq!(closed,"closed");
    let indexed:(String,String,String,u64) = db.query_row(
        "SELECT scope_book,scope_edition,scope_chapter,expires FROM submissions WHERE id=?",
        [&active],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).unwrap();
    assert_eq!(indexed,("demo".to_owned(),"V1".to_owned(),"C001".to_owned(),current+REQUEST_TTL));
    drop(db);
    let status = execute(&s,false,"active".into(),"status",&json!({})).unwrap();
    assert_eq!(status["expires"],current+REQUEST_TTL);
    assert_eq!(status["version"],1);
    // A second request uses persisted indexes and does not renew the old deadline.
    assert_eq!(execute(&s,false,"active".into(),"status",&json!({})).unwrap(),status);
}

#[test]
fn admin_queue_pages_and_history_are_separate_and_stable() {
    let dir = tempfile::tempdir().unwrap();
    let s = setup(dir.path());
    let admin = |action: &str, v: Value| execute(&s, true, String::new(), action, &v);
    let mut rows = Vec::new();
    for _ in 0..12 { rows.push(apply(&s)); }
    admin("close", json!({"id":rows[0]["id"],"version":1,"feedback":"done"})).unwrap();
    execute(&s,false,rows[1]["receipt"].as_str().unwrap().into(),"withdraw",&json!({"version":1})).unwrap();
    // Force timestamp ties to test the deterministic rowid tie-breaker.
    let db = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    db.execute("UPDATE submissions SET updated=123",[]).unwrap();
    drop(db);
    let first = admin("list", json!({"limit":5})).unwrap();
    assert_eq!(first["items"].as_array().unwrap().len(),5);
    assert_eq!(first["has_more"],true);
    assert_eq!(first["next_offset"],5);
    let second = admin("list", json!({"offset":5,"limit":5})).unwrap();
    assert_eq!(second["items"].as_array().unwrap().len(),5);
    assert_eq!(second["has_more"],false);
    assert!(second["next_offset"].is_null());
    let mut ids = Vec::new();
    for page in [&first,&second] {
        for sub in page["items"].as_array().unwrap() {
            assert!(sub.get("changes").is_none());
            ids.push(sub["id"].clone());
        }
    }
    let expected: Vec<Value> = rows[2..].iter().rev().map(|sub| sub["id"].clone()).collect();
    assert_eq!(ids,expected);
    let history = admin("list", json!({"history":true,"limit":1})).unwrap();
    assert_eq!(history["items"][0]["id"],rows[1]["id"]);
    assert_eq!(history["next_offset"],1);
    let older = admin("list", json!({"history":true,"limit":1,"offset":1})).unwrap();
    assert_eq!(older["items"][0]["id"],rows[0]["id"]);
    assert!(older["next_offset"].is_null());
    for invalid in [json!({"limit":0}),json!({"limit":51}),json!({"offset":10001}),json!({"offset":-1}),json!({"history":"true"}),json!({"limit":null})] {
        assert!(admin("list",invalid).is_err());
    }
    assert!(execute(&s,false,rows[1]["receipt"].as_str().unwrap().into(),"list",&json!({})).is_err());
}
