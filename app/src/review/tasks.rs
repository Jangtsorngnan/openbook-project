//! A grant is a frozen set of submission versions. A claim is charged before any
//! text leaves the transaction. Neither the model nor an agent can select a new target.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
pub(super) struct Draft {
    task: String,
    report: String,
    edits: BTreeMap<String, String>,
}
impl Draft {
    pub(super) fn text(&self, id: &str) -> Result<String> {
        self.edits.get(id).cloned().ok_or_else(stale)
    }
}
#[derive(Serialize, Deserialize)]
struct Task {
    task: String,
    mode: String,
    expires: u64,
    remaining: u64,
    instruction: String,
    versions: BTreeMap<String, u64>,
    claimed: BTreeSet<String>,
}
fn number(v: &Value, name: &str, max: u64) -> Result<u64> {
    v[name]
        .as_u64()
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| ApiError::bad_request("任务时限或预算无效"))
}
impl AdminService<'_> {
    fn grant(&self, v: &Value) -> Result<Value> {
        let mode = field(v, "mode", 12)?;
        if v["confirm"] != true
            || !(mode == "external" || (mode == "byok" && self.state.ai_enabled))
        {
            return Err(denied());
        }
        let items = v["items"]
            .as_array()
            .filter(|a| (1..=20).contains(&a.len()))
            .ok_or_else(|| ApiError::bad_request("一次授权 1–20 稿"))?;
        let mut t = Task {
            task: hex::encode(rand::random::<[u8; 16]>()),
            mode: mode.into(),
            expires: now() + 60 * number(v, "minutes", 60)?,
            remaining: number(v, "budget", 20)?.min(items.len() as u64),
            instruction: field(v, "instruction", 1500)?.into(),
            versions: BTreeMap::new(),
            claimed: BTreeSet::new(),
        };
        for i in items {
            let sub = self.get(field(i, "id", 32)?)?;
            if i["version"] != sub.version
                || t.versions.insert(sub.id.clone(), sub.version).is_some()
            {
                return Err(stale());
            }
            sub.context(self.state)?;
        }
        let token = secret();
        self.db
            .execute("DELETE FROM tasks WHERE expires<=?", [now()])
            .map_err(db_error)?;
        self.db
            .execute(
                "INSERT INTO tasks VALUES(?,?,?,?)",
                params![t.task, digest(&token), t.expires, json!(t).to_string()],
            )
            .map_err(db_error)?;
        for (id, ver) in &t.versions {
            self.audit(
                id,
                "admin",
                &format!("grant/{mode}/{}min/{}", v["minutes"], t.remaining),
                *ver,
                &t.task,
            )?;
        }
        Ok(
            json!({"task":t.task,"expires":t.expires,"token":if mode=="external"{Some(token)}else{None}}),
        )
    }
    pub(super) fn task_action(&self, action: &str, v: &Value) -> Result<Value> {
        if action == "grant" && self.admin {
            return self.grant(v);
        }
        if action == "tasks" && self.admin {
            let mut stmt = self
                .db
                .prepare("SELECT data FROM tasks WHERE expires>? ORDER BY rowid DESC")
                .map_err(db_error)?;
            let mut entries = vec![];
            for row in stmt
                .query_map([now()], |r| r.get::<_, String>(0))
                .map_err(db_error)?
            {
                let t: Task = serde_json::from_str(&row.map_err(db_error)?).map_err(db_error)?;
                entries.push(json!({"task":t.task,"mode":t.mode,"remaining":t.remaining,"expires":t.expires,"ids":t.versions.keys().collect::<Vec<_>>()}));
            }
            return Ok(json!({"tasks":entries}));
        }
        let key = field(v, "task", 32)?;
        let (data, hash): (String, String) = self
            .db
            .query_row(
                "SELECT data,hash FROM tasks WHERE id=? AND expires>?",
                params![key, now()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|_| denied())?;
        let mut t: Task = serde_json::from_str(&data).map_err(db_error)?;
        if self.admin && action == "revoke" {
            self.db
                .execute("DELETE FROM tasks WHERE id=?", [key])
                .map_err(db_error)?;
            for (id, ver) in &t.versions {
                self.audit(id, "admin", "revoke", *ver, key)?
            }
            return Ok(json!({"revoked":true}));
        }
        let allowed = match t.mode.as_str() {
            "external" => {
                !self.admin && hash == digest(&self.token) && matches!(action, "claim" | "propose")
            }
            "byok" => {
                self.admin
                    && self.state.ai_enabled
                    && matches!(action, "begin_model" | "finish_model")
            }
            _ => false,
        };
        if !allowed {
            return Err(denied());
        }
        let id = field(v, "id", 32)?;
        let version = t.versions.get(id).ok_or_else(denied)?;
        let mut sub = self.get(id)?;
        if sub.version != *version {
            return Err(stale());
        }
        let context = sub.context(self.state)?;
        if matches!(action, "claim" | "begin_model") {
            if t.remaining == 0 || !t.claimed.insert(id.into()) {
                return Err(stale());
            }
            t.remaining -= 1;
            self.db
                .execute(
                    "UPDATE tasks SET data=? WHERE id=?",
                    params![json!(t).to_string(), key],
                )
                .map_err(db_error)?;
            self.audit(id, &t.mode, "claim", sub.version, key)?;
            return Ok(json!({"instruction":t.instruction,"context":context}));
        }
        if !t.claimed.contains(id) {
            return Err(denied());
        }
        let report = field(v, "report", 6000)?.to_owned();
        let edits = v["edits"]
            .as_array()
            .filter(|a| a.len() <= sub.changes.len())
            .ok_or_else(stale)?;
        let mut draft = Draft {
            task: key.into(),
            report,
            edits: BTreeMap::new(),
        };
        let mut changes = sub.changes.clone();
        for edit in edits {
            let sid = field(edit, "id", 1024)?;
            let text = field(edit, "text", 100000)?;
            let row = changes.iter_mut().find(|c| c.id == sid).ok_or_else(stale)?;
            if draft
                .edits
                .insert(sid.to_string(), text.to_string())
                .is_some()
            {
                return Err(stale());
            }
            row.text = text.to_string();
        }
        sub.verify(self.state, &changes)?;
        sub.draft = Some(draft);
        self.save(&mut sub, &t.mode, "propose", key)?;
        Ok(json!({"version":sub.version,"id":id}))
    }
}
impl Submission {
    fn context(&self, s: &AppState) -> Result<Value> {
        if !self.consent || self.status != "pending" || self.draft.is_some() {
            return Err(denied());
        }
        let originals = self.verify(s, &self.changes)?;
        let ctx = json!({"edition":self.edition,"originals":originals,"changes":self.changes});
        if ctx.to_string().len() > 64000 {
            return Err(ApiError::too_large("超出自动校对范围，请人工审核"));
        }
        Ok(ctx)
    }
}

// Never hold SQLite or the site's write lock while waiting for a provider.
// Only the model's report and edits are parsed, never instructions or identifiers.
pub(super) async fn run(state: Arc<AppState>, headers: HeaderMap, v: Value) -> Result<Value> {
    if !state.ai_enabled
        || headers.contains_key(header::AUTHORIZATION)
        || !routes::is_admin_req(&state, &headers)
    {
        return Err(denied());
    }
    let _permit = state
        .ai_inflight
        .try_acquire()
        .map_err(|_| ApiError::conflict("模型任务繁忙"))?;
    let config: crate::ai::LlmConfig = serde_json::from_value(v["llm"].clone())
        .map_err(|_| ApiError::bad_request("检查模型设置"))?;
    let req = json!({"id":v["id"],"task":v["task"]});
    let start = state.clone();
    let input = req.clone();
    let context = tokio::task::spawn_blocking(move || {
        execute(&start, true, String::new(), "begin_model", &input)
    })
    .await
    .map_err(db_error)??;
    let response = crate::ai::proofread(&config, &context).await?;
    if !routes::is_admin_req(&state, &headers) {
        return Err(denied());
    }
    let proposal = json!({"id":req["id"],"task":req["task"],"report":response["report"],"edits":response["edits"]});
    let finish = state.clone();
    tokio::task::spawn_blocking(move || {
        execute(&finish, true, String::new(), "finish_model", &proposal)
    })
    .await
    .map_err(db_error)?
}
