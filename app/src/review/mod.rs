//! Opt-in site review. No filesystem paths from callers, no writes to either library.
use crate::{
    AppState,
    chapter::{EditPayload, plan_contribution},
    contributions::Unique,
    routes,
    store::{self, ApiError},
};
use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
mod tasks;
mod requests;
mod intake;
mod command;
mod proof;
type Result<T> = std::result::Result<T, ApiError>;
const DAY: u64 = 86400;
const REQUEST_TTL: u64 = 3 * DAY;
const MAX_REQUESTS_PER_SCOPE: usize = 20;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn secret() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}
fn digest(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data))
}
fn denied() -> ApiError {
    ApiError::forbidden("无权操作或凭证失效")
}
fn stale() -> ApiError {
    ApiError::conflict("底本、稿件或授权已变化，请刷新核对")
}
fn db_error<T>(_: T) -> ApiError {
    ApiError::internal("审核存储不可用")
}
fn field<'a>(v: &'a Value, k: &str, max: usize) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= max && !s.contains('\0'))
        .ok_or_else(|| ApiError::bad_request(format!("请检查字段 {k}")))
}
pub fn enabled(s: &AppState) -> bool {
    !s.direct
        && s.shared_library_addr.is_none()
        && s.workspace.is_none()
        && s.library.is_none()
        && std::env::var("OBL_ENABLE_REVIEW").as_deref() == Ok("1")
        && s.auth.account_path().is_file()
        && s.data_dir
            .canonicalize()
            .ok()
            .zip(s.web_dir.canonicalize().ok())
            .is_some_and(|(data, web)| !data.starts_with(web))
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Change {
    chapter: String,
    id: String,
    previous: String,
    text: String,
}
#[derive(Serialize, Deserialize)]
struct Prepared {
    bundle: Value,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct PriorSubmission {
    version: u64,
    base: String,
    changes: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
struct Submission {
    id: String,
    book: String,
    edition: String,
    chapter: String,
    note: String,
    status: String,
    version: u64,
    expires: u64,
    base: String,
    feedback: String,
    changes: Vec<Change>,
    consent: bool,
    #[serde(default)]
    recipient: Option<tasks::Recipient>,
    #[serde(default)]
    draft: Option<tasks::Draft>,
    #[serde(default)]
    prepared: Option<Prepared>,
    #[serde(default)]
    prior: Option<PriorSubmission>,
}
impl Submission {
    fn summary(&self) -> Value {
        json!({"id":self.id,"book":self.book,"edition":self.edition,"chapter":self.chapter,"status":self.status,"version":self.version,"expires":self.expires,"feedback":self.feedback,"consent":self.recipient.is_some(),"recipient":self.recipient,"has_draft":self.draft.is_some(),"has_prepared":self.prepared.is_some()})
    }
    fn clear_current(&mut self) {
        self.changes.clear();
        self.draft = None;
        self.prepared = None;
        self.consent = false;
        self.recipient = None;
        self.base.clear();
    }
    fn clear(&mut self) {
        self.clear_current();
        self.prior = None;
    }
    fn chapter(&self, s: &AppState) -> Result<Chapter> {
        Chapter::load(s, &self.book, &self.edition, &self.chapter)
    }
    fn verify(&self, s: &AppState, changes: &[Change]) -> Result<Vec<Value>> {
        let ch = self.chapter(s)?;
        if self.base != ch.hash {
            return Err(stale());
        }
        if !(1..=50).contains(&changes.len()) {
            return Err(ApiError::bad_request("每次限一个章节的 1–50 段"));
        }
        let mut edits = vec![];
        for c in changes {
            if c.chapter != self.chapter
                || c.id.is_empty()
                || c.id.chars().count() > 256
                || c.previous == c.text
                || [&c.previous, &c.text]
                    .iter()
                    .any(|x| x.trim().is_empty() || x.contains('\0') || x.chars().count() > 100000)
            {
                return Err(ApiError::bad_request(
                    "仅接受授权章节、不重复且非空的文字改动",
                ));
            }
            edits.push(EditPayload {
                id: c.id.clone(),
                previous: c.previous.clone(),
                text: c.text.clone(),
            });
        }
        plan_contribution(&ch.rows, &ch.translated, &edits).map_err(|e| {
            if e.stale {
                stale()
            } else {
                ApiError::bad_request(e.message)
            }
        })?;
        let mut originals = Vec::new();
        for c in changes {
            let row = ch.rows.iter().find(|r| r.id == c.id).ok_or_else(stale)?;
            originals.push(json!({"id":c.id,"original":row.text}));
        }
        Ok(originals)
    }
    fn upload(&mut self, s: &AppState, v: &Value) -> Result<()> {
        if self.status != "authorized" || self.expires <= now() {
            return Err(stale());
        }
        let b = &v["bundle"];
        if !matches!(
            b["format"].as_str(),
            Some("open-book-library/revisions/1" | "open-book-library/revisions/2")
        ) || b["book"]["id"] != self.book
            || b["book"]["edition"] != self.edition
            || b.get("images").is_some_and(|a| a != &json!([]))
            || b.get("imagesUnavailable").is_some_and(|x| x != false)
            || v["rights"] != true
        {
            return Err(ApiError::bad_request(
                "请确认投稿权利、书号与版次，只交单章文字包",
            ));
        }
        let changes: Vec<Change> = serde_json::from_value(b["changes"].clone())
            .map_err(|_| ApiError::bad_request("改稿结构无效"))?;
        self.verify(s, &changes)?;
        let recipient = tasks::upload_recipient(v.get("recipient"), s.ai_enabled)?;
        if v["consent"] == true && recipient.is_none() {
            return Err(ApiError::bad_request("请选择明确的审核接收方"));
        }
        self.changes = changes;
        self.status = "pending".into();
        self.consent = recipient.is_some();
        self.recipient = recipient;
        self.feedback.clear();
        self.expires = 0;
        Ok(())
    }
    fn candidate(&self, s: &AppState, v: &Value) -> Result<Value> {
        if self.status != "pending" || v["confirm"] != true {
            return Err(stale());
        }
        let selected = v["selected"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 50)
            .ok_or_else(|| ApiError::bad_request("请选择段落"))?;
        let mut changes = vec![];
        for id in selected {
            let c = self
                .changes
                .iter()
                .find(|c| id == &c.id)
                .ok_or_else(stale)?;
            let mut picked = c.clone();
            if let Some(ids) = v.get("use_draft") {
                let ids = ids.as_array().ok_or_else(stale)?;
                if ids.contains(id) {
                    picked.text = self.draft.as_ref().ok_or_else(stale)?.text(&c.id)?
                }
            }
            changes.push(picked);
        }
        self.verify(s, &changes)?;
        Ok(
            json!({"format":"open-book-library/revisions/2","book":{"id":self.book,"edition":self.edition},"changes":changes}),
        )
    }
}
struct Chapter {
    hash: String,
    rows: Vec<crate::chapter::BlockRow>,
    translated: std::collections::BTreeMap<String, String>,
}

impl Chapter {
    fn load(s: &AppState, book: &str, edition: &str, chapter: &str) -> Result<Self> {
        if !store::re_site_key().is_match(book) {
            return Err(stale());
        }
        let folder = s.books_dir.join(book);
        let path = store::canonical_inside(&folder, &s.books_dir).ok_or_else(stale)?;
        let b = store::load_site_book_stored(&path).map_err(|_| stale())?;
        if !b.public || b.id != book || b.edition != edition {
            return Err(stale());
        }
        let meta = store::site_meta_from_stored(&path, &b);
        let (rows, _, translated) =
            store::load_chapter_blocks(&path, &meta, chapter, false, &s.image_registry)
                .map_err(|_| stale())?;
        let hash = digest(serde_json::to_vec(&(&rows, &translated)).map_err(db_error)?);
        Ok(Chapter {
            hash,
            rows,
            translated,
        })
    }
}
struct AdminService<'a> {
    state: &'a AppState,
    db: &'a Connection,
    admin: bool,
    token: String,
}
impl AdminService<'_> {
    fn audit(&self, id: &str, actor: &str, action: &str, version: u64, hash: &str) -> Result<()> {
        self.db
            .execute(
                "INSERT INTO audit VALUES(?,?,?,?,?,?)",
                params![now(), id, actor, action, version, hash],
            )
            .map_err(db_error)?;
        Ok(())
    }
    fn expire_requests(&self) -> Result<()> {
        let current = now();
        // Query only expired IDs via the covering status/expiry index. Load
        // each draft separately so not even a mass expiration accumulates them.
        let ids = {
            let mut stmt = self.db.prepare(
                "SELECT id FROM submissions WHERE status IN ('requested','authorized') AND expires>0 AND expires<=?"
            ).map_err(db_error)?;
            let ids = stmt.query_map([current], |r| r.get::<_, String>(0))
                .map_err(db_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_error)?;
            ids
        };
        for id in ids {
            let mut sub = self.get(&id)?;
            sub.clear();
            sub.note.clear();
            sub.feedback = "申请已过期，请重新申请".into();
            sub.status = "closed".into();
            sub.expires = 0;
            self.save(&mut sub, "system", "expire", "")?;
        }
        Ok(())
    }
    fn apply(&self, v: &Value) -> Result<Value> {
        let book = field(v, "book", 64)?;
        let edition = field(v, "edition", 120)?;
        let chapter = field(v, "chapter", 128)?;
        let note = field(v, "note", 1000)?;
        // A client-generated secret permits retry after a lost response without
        // revealing the existence or content of another author's request.
        let token = if let Some(key) = v.get("request_key").filter(|x| !x.is_null()) {
            let key = key.as_str().filter(|k| {
                k.len() == 64 && k.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            }).ok_or_else(|| ApiError::bad_request("申请凭证格式无效"))?;
            let existing: Option<String> = self.db.query_row(
                "SELECT id FROM submissions WHERE receipt=?", [digest(key)], |r| r.get(0),
            ).optional().map_err(db_error)?;
            if let Some(id) = existing {
                let previous = self.get(&id)?;
                if previous.book == book && previous.edition == edition &&
                    previous.chapter == chapter && previous.note == note &&
                    !matches!(previous.status.as_str(), "closed" | "withdrawn") {
                    return Ok(json!({"id":previous.id,"receipt":key,"status":previous.status}));
                }
                return Err(ApiError::conflict("申请暂不可受理，请重新申请"));
            }
            key.to_owned()
        } else {
            secret()
        };
        let count: i64 = self
            .db
            .query_row(
                "SELECT count(*) FROM submissions WHERE status IN ('requested','authorized','pending','prepared')",
                [],
                |r| r.get(0),
            )
            .map_err(db_error)?;
        if count >= 500 {
            return Err(ApiError::conflict("申请暂不可受理，请稍后再试"));
        }
        let outstanding: i64 = self.db.query_row(
            "SELECT count(*) FROM submissions WHERE status IN ('requested','authorized') AND scope_book=? AND scope_edition=? AND scope_chapter=?",
            params![book, edition, chapter], |r| r.get(0),
        ).map_err(db_error)?;
        if outstanding >= MAX_REQUESTS_PER_SCOPE as i64 {
            return Err(ApiError::conflict("申请暂不可受理，请稍后再试"));
        }
        let sub = Submission {
            id: hex::encode(rand::random::<[u8; 16]>()),
            book: book.into(),
            edition: edition.into(),
            chapter: chapter.into(),
            note: note.into(),
            version: 1,
            expires: now() + REQUEST_TTL,
            base: String::new(),
            changes: vec![],
            status: "requested".into(),
            feedback: String::new(),
            consent: false,
            recipient: None,
            draft: None,
            prepared: None,
            prior: None,
        };
        sub.chapter(self.state)?;
        self.db
            .execute(
                "INSERT INTO submissions(id,receipt,status,updated,data,scope_book,scope_edition,scope_chapter,expires) VALUES(?,?,?,?,?,?,?,?,?)",
                params![
                    sub.id,
                    digest(&token),
                    sub.status,
                    now(),
                    json!(sub).to_string(),
                    sub.book,
                    sub.edition,
                    sub.chapter,
                    sub.expires,
                ],
            )
            .map_err(db_error)?;
        self.audit(&sub.id, "author", "apply", 1, "")?;
        Ok(json!({"id":sub.id,"receipt":token,"status":sub.status}))
    }
    fn get(&self, id: &str) -> Result<Submission> {
        let data: String = self
            .db
            .query_row("SELECT data FROM submissions WHERE id=?", [id], |r| {
                r.get(0)
            })
            .map_err(|_| denied())?;
        serde_json::from_str(&data).map_err(db_error)
    }
    fn save(&self, sub: &mut Submission, actor: &str, action: &str, hash: &str) -> Result<()> {
        sub.version += 1;
        self.db
            .execute(
                "UPDATE submissions SET status=?,updated=?,data=?,scope_book=?,scope_edition=?,scope_chapter=?,expires=? WHERE id=?",
                params![sub.status, now(), json!(sub).to_string(), sub.book, sub.edition, sub.chapter, sub.expires, sub.id],
            )
            .map_err(db_error)?;
        self.audit(&sub.id, actor, action, sub.version, hash)
    }
    // A stale or legacy export is invalidated before returning a conflict.
    // None means the invalidation was saved successfully and must be committed.
    fn reexport(&self, v: &Value) -> Result<Option<Value>> {
        if !self.admin {
            return Err(denied());
        }
        let mut sub = self.get(field(v, "id", 32)?)?;
        if sub.status != "prepared" || v["version"] != sub.version {
            return Err(stale());
        }
        let exact = sub.prepared.as_ref().and_then(|p| {
            if p.hash != digest(p.bundle.to_string())
                || p.bundle["book"]["id"] != sub.book
                || p.bundle["book"]["edition"] != sub.edition
                || p.bundle["format"] != "open-book-library/revisions/2"
            {
                return None;
            }
            let changes: Vec<Change> = serde_json::from_value(p.bundle["changes"].clone()).ok()?;
            sub.verify(self.state, &changes).ok()?;
            Some((p.bundle.clone(), p.hash.clone()))
        });
        if let Some((bundle, hash)) = exact {
            self.audit(&sub.id, "admin", "reexport", sub.version, &hash)?;
            return Ok(Some(bundle));
        }
        sub.prepared = None;
        sub.status = "pending".into();
        self.save(&mut sub, "admin", "invalidate_export", "")?;
        Ok(None)
    }
    fn dispatch(&self, action: &str, v: &Value) -> Result<Value> {
        if action.starts_with("intake_") { return self.intake(action,v); }
        if matches!(action,"requests"|"request_new"|"request_claim"|"request_release"|"request_close"|"request_submit"|"request_status"){
            return self.requests(action,v);
        }
        if matches!(
            action,
            "grant" | "tasks" | "claim" | "propose" | "begin_model" | "finish_model" | "revoke"
                | "manager_grant" | "manager_claim" | "manager_propose" | "manager_preview"
        ) {
            return self.task_action(action, v);
        }
        if matches!(action,"proof_index"|"proof_plan"|"proof_begin"|"proof_finish") {
            return self.proof_action(action,v);
        }
        if action == "apply" {
            return self.apply(v);
        }
        if matches!(action, "status" | "withdraw" | "upload") {
            let id: String = self
                .db
                .query_row(
                    "SELECT id FROM submissions WHERE receipt=?",
                    [digest(&self.token)],
                    |r| r.get(0),
                )
                .map_err(|_| denied())?;
            let mut sub = self.get(&id)?;
            if action == "status" {
                let mut result = sub.summary();
                if sub.status == "authorized" {
                    result["recipients"] = json!(tasks::recipients(self.state.ai_enabled).unwrap_or_default());
                }
                return Ok(result);
            }
            if v["version"] != sub.version || matches!(sub.status.as_str(), "withdrawn" | "closed")
            {
                return Err(stale());
            }
            if action == "withdraw" {
                sub.clear();
                sub.status = "withdrawn".into();
                sub.expires = 0;
                sub.note.clear();
                sub.feedback.clear();
            } else {
                sub.upload(self.state, v)?;
            }
            self.save(&mut sub, "author", action, "")?;
            return Ok(sub.summary());
        }
        if !self.admin {
            return Err(denied());
        }
        if matches!(action, "command_profiles" | "command_scope" | "command_finalize" | "command_execute") {
            return self.command_action(action, v);
        }
        if action == "list" {
            const MAX_PAGE: u64 = 50;
            const MAX_OFFSET: u64 = 10_000;
            let invalid = || ApiError::bad_request("分页参数无效");
            let history = match v.get("history") {
                None => false,
                Some(Value::Bool(value)) => *value,
                _ => return Err(invalid()),
            };
            let page_arg = |key: &str, default: u64, min: u64, max: u64| {
                match v.get(key) {
                    None => Ok(default),
                    Some(value) => value.as_u64()
                        .filter(|n| (min..=max).contains(n))
                        .ok_or_else(invalid),
                }
            };
            let offset = page_arg("offset", 0, 0, MAX_OFFSET)?;
            let limit = page_arg("limit", MAX_PAGE, 1, MAX_PAGE)?;
            // Order only lightweight row identifiers; don't sort large draft
            // JSON blobs or deserialize more than one page of submissions.
            let sql = if history {
                "SELECT id FROM submissions WHERE status IN ('closed','withdrawn') ORDER BY updated DESC,rowid DESC LIMIT ? OFFSET ?"
            } else {
                "SELECT id FROM submissions WHERE status IN ('requested','authorized','pending','prepared') ORDER BY updated DESC,rowid DESC LIMIT ? OFFSET ?"
            };
            let mut stmt = self.db.prepare(sql).map_err(db_error)?;
            let ids = stmt.query_map(params![limit + 1, offset], |r| r.get::<_, String>(0))
                .map_err(db_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_error)?;
            let next = offset + limit;
            let next_offset = (ids.len() > limit as usize && next <= MAX_OFFSET).then_some(next);
            let mut items = Vec::with_capacity(ids.len().min(limit as usize));
            for id in ids.iter().take(limit as usize) {
                items.push(self.get(id)?.summary());
            }
            return Ok(json!({"items":items,"has_more":next_offset.is_some(),"next_offset":next_offset}));
        }
        let mut sub = self.get(field(v, "id", 32)?)?;
        if action == "inspect" {
            let mut result = json!(sub);
            // Only re-export can release a prepared bundle, after fresh validation.
            if let Some(object) = result.as_object_mut() {
                object.remove("prepared");
            }
            result["has_prepared"] = json!(sub.prepared.is_some());
            if let Some(p) = &sub.prepared {
                result["prepared_digest"] = json!(p.hash);
            }
            if !sub.changes.is_empty() {
                match sub.verify(self.state, &sub.changes) {
                    Ok(rows) => result["originals"] = json!(rows),
                    Err(_) => result["stale"] = json!(true),
                }
            }
            let mut stmt=self.db.prepare("SELECT at,actor,action,version,hash FROM audit WHERE id=? ORDER BY rowid DESC LIMIT 50").map_err(db_error)?;
            let events=stmt.query_map([&sub.id],|r|Ok(json!({"at":r.get::<_,u64>(0)?,"actor":r.get::<_,String>(1)?,"action":r.get::<_,String>(2)?,"version":r.get::<_,u64>(3)?,"hash":r.get::<_,String>(4)?}))).map_err(db_error)?.collect::<std::result::Result<Vec<_>,_>>().map_err(db_error)?;
            result["events"] = json!(events);
            return Ok(result);
        }
        if v["version"] != sub.version || matches!(sub.status.as_str(), "withdrawn" | "closed") {
            return Err(stale());
        }
        let mut output = None;
        match action {
            "authorize" | "return" => {
                if (action == "authorize"
                    && !matches!(sub.status.as_str(), "requested" | "authorized"))
                    || (action == "return" && !matches!(sub.status.as_str(), "pending" | "prepared"))
                {
                    return Err(stale());
                }
                if action == "return" {
                    sub.feedback = field(v, "feedback", 1500)?.into();
                    // Preserve the immediate prior submitted round until this
                    // request terminates; a returned author can resubmit by version.
                    sub.prior = Some(PriorSubmission {
                        version: sub.version,
                        base: sub.base.clone(),
                        changes: sub.changes.clone(),
                    });
                }
                sub.clear_current();
                sub.base = sub.chapter(self.state)?.hash;
                sub.status = "authorized".into();
                sub.expires = now() + DAY;
            }
            "discard" if sub.status == "pending" && sub.draft.is_some() => {
                sub.draft = None;
            }
            "prepare" => {
                let bundle = sub.candidate(self.state, v)?;
                let hash = digest(bundle.to_string());
                sub.prepared = Some(Prepared {
                    bundle: bundle.clone(),
                    hash,
                });
                output = Some(bundle);
                sub.status = "prepared".into();
            }
            "close" => {
                sub.feedback = field(v, "feedback", 1500)?.into();
                sub.clear();
                sub.note.clear();
                sub.status = "closed".into();
                sub.expires = 0;
            }
            _ => return Err(denied()),
        }
        let hash = output
            .as_ref()
            .map(|p| digest(p.to_string()))
            .unwrap_or_default();
        self.save(&mut sub, "admin", action, &hash)?;
        Ok(output.unwrap_or_else(|| sub.summary()))
    }
}

fn init_schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS intake(id TEXT PRIMARY KEY,receipt TEXT UNIQUE,kind TEXT,title TEXT,status TEXT,updated INTEGER,payload TEXT,reply TEXT DEFAULT '',size INTEGER);
    CREATE TABLE IF NOT EXISTS requests(id TEXT PRIMARY KEY,title TEXT,scope TEXT,identity TEXT,owner TEXT UNIQUE,claimant TEXT UNIQUE,proposal TEXT,status TEXT,version INTEGER,updated INTEGER);
 CREATE UNIQUE INDEX IF NOT EXISTS request_scope ON requests(identity) WHERE status!='closed';
 CREATE TABLE IF NOT EXISTS submissions(id TEXT PRIMARY KEY,receipt TEXT UNIQUE,status TEXT,updated INTEGER,data TEXT,scope_book TEXT NOT NULL DEFAULT '',scope_edition TEXT NOT NULL DEFAULT '',scope_chapter TEXT NOT NULL DEFAULT '',expires INTEGER NOT NULL DEFAULT 0);
 CREATE TABLE IF NOT EXISTS proof_rows(scope TEXT,paragraph TEXT,claim TEXT,started INTEGER,data TEXT NOT NULL,PRIMARY KEY(scope,paragraph));
 CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY, hash TEXT, expires INTEGER, data TEXT);
 CREATE TABLE IF NOT EXISTS command_plans(id TEXT PRIMARY KEY,expires INTEGER NOT NULL,data TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS audit(at INTEGER,id TEXT,actor TEXT,action TEXT,version INTEGER,hash TEXT);
 CREATE INDEX IF NOT EXISTS history ON audit(id);
 CREATE INDEX IF NOT EXISTS submissions_status ON submissions(status);").map_err(db_error)?;
    let columns = {
        let mut stmt = db.prepare("PRAGMA table_info(submissions)").map_err(db_error)?;
        let columns = stmt.query_map([], |r| r.get::<_,String>(1)).map_err(db_error)?
            .collect::<std::result::Result<Vec<_>,_>>().map_err(db_error)?;
        columns
    };
    let mut migrate = false;
    for (column, sql) in [
        ("scope_book","ALTER TABLE submissions ADD COLUMN scope_book TEXT NOT NULL DEFAULT ''"),
        ("scope_edition","ALTER TABLE submissions ADD COLUMN scope_edition TEXT NOT NULL DEFAULT ''"),
        ("scope_chapter","ALTER TABLE submissions ADD COLUMN scope_chapter TEXT NOT NULL DEFAULT ''"),
        ("expires","ALTER TABLE submissions ADD COLUMN expires INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !columns.iter().any(|c| c == column) {
            db.execute_batch(sql).map_err(db_error)?;
            migrate = true;
        }
    }
    if migrate {
        // Old records stored indexed metadata solely inside JSON. Only active
        // request/authorization rows need backfilling; subsequent writes keep
        // all new columns synced. One-off migration, one draft in memory.
        let ids = {
            let mut stmt = db.prepare(
                "SELECT id,updated FROM submissions WHERE status IN ('requested','authorized')"
            ).map_err(db_error)?;
            let ids = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?, r.get::<_,u64>(1)?)))
                .map_err(db_error)?.collect::<std::result::Result<Vec<_>,_>>().map_err(db_error)?;
            ids
        };
        for (id, updated) in ids {
            let data: String = db.query_row("SELECT data FROM submissions WHERE id=?", [&id], |r| r.get(0)).map_err(db_error)?;
            let mut sub: Submission = serde_json::from_str(&data).map_err(db_error)?;
            if sub.expires == 0 {
                sub.expires = updated.saturating_add(if sub.status == "authorized" { DAY } else { REQUEST_TTL });
            }
            db.execute(
                "UPDATE submissions SET scope_book=?,scope_edition=?,scope_chapter=?,expires=?,data=? WHERE id=?",
                params![sub.book,sub.edition,sub.chapter,sub.expires,json!(sub).to_string(),id],
            ).map_err(db_error)?;
        }
    }
    db.execute_batch("CREATE INDEX IF NOT EXISTS submissions_expiry ON submissions(status,expires,id);
 CREATE INDEX IF NOT EXISTS submissions_scope ON submissions(status,scope_book,scope_edition,scope_chapter);").map_err(db_error)?;
    Ok(())
}

fn execute(state: &AppState, admin: bool, token: String, action: &str, v: &Value) -> Result<Value> {
    let _lock = state.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    let path = state.data_dir.join("review.sqlite3");
    if store::is_symlink(&path) {
        return Err(denied());
    }
    #[cfg(unix)]
    if !path.exists() {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(db_error)?;
    }
    let mut db = Connection::open(path).map_err(db_error)?;
    db.pragma_update(None, "secure_delete", true)
        .map_err(db_error)?;
    // Commit one-off migration and expiration separately: an invalid public
    // request must not roll them back and force repeated expensive maintenance.
    {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db_error)?;
        init_schema(&tx)?;
        AdminService { state, admin: false, token: String::new(), db: &tx }.expire_requests()?;
        tx.commit().map_err(db_error)?;
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_error)?;
    let service = AdminService {
        state,
        admin,
        token,
        db: &tx,
    };
    let result = if action == "reexport" {
        service.reexport(v)?
    } else {
        Some(service.dispatch(action, v)?)
    };
    tx.commit().map_err(db_error)?;
    result.ok_or_else(stale)
}

pub(crate) async fn handle(
    State(s): State<Arc<AppState>>,
    Path(action): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(Unique(v)): Json<Unique>,
) -> Response {
    let result = async {
        if !enabled(&s) {
            return Err(denied());
        }
        if matches!(action.as_str(), "proof_begin" | "proof_finish" | "begin_model" | "finish_model" | "command_scope" | "command_finalize") {
            return Err(denied());
        }
        if action=="proof_run"{return proof::run(s,headers,v).await;}
        if action == "run" {
            return tasks::run(s, headers, v).await;
        }
        let admin =
            !headers.contains_key(header::AUTHORIZATION) && routes::is_admin_req(&s, &headers);
        if action == "command_plan" {
            if !admin { return Err(denied()); }
            s.ai_rate_limiter.check_and_record(crate::ai::AiRateBucket::Review, peer.ip())?;
            return command::plan(s, headers, v).await;
        }
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|x| x.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_owned();
        if !admin {
            s.ai_rate_limiter
                .check_and_record(crate::ai::AiRateBucket::Review, peer.ip())?;
        }
        tokio::task::spawn_blocking(move || execute(&s, admin, token, &action, &v))
            .await
            .map_err(db_error)?
    }
    .await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(e) => routes::api_error_response(e),
    }
}
#[cfg(test)]
mod tests;
