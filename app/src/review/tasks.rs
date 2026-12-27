//! A grant is a frozen set of submission versions. A claim is charged before any
//! text leaves the transaction. Neither the model nor an agent can select a new target.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

// Operators configure recipients before offering them to submitters. Never load
// secrets or infer consent from a legacy checkbox or a free-form provider URL.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Recipient {
    id: String,
    label: String,
    mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
}
fn invalid_recipient() -> ApiError {
    ApiError::bad_request("校对接收方配置无效或与投稿授权不一致")
}
pub(super) fn endpoint(raw: &str) -> Result<String> {
    let raw = raw.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(raw).map_err(|_| invalid_recipient())?;
    if raw.len() > 960 || parsed.host_str().is_none() || !parsed.username().is_empty()
        || parsed.password().is_some() || parsed.query().is_some() || parsed.fragment().is_some()
        || !(parsed.scheme() == "https" || (parsed.scheme() == "http" && matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]" | "::1"))))
    {
        return Err(invalid_recipient());
    }
    // Match exactly the endpoint which ai::proofread will post to.
    let value = if raw.ends_with("/chat/completions") { raw.to_owned() }
        else { format!("{raw}/chat/completions") };
    Ok(reqwest::Url::parse(&value).map_err(|_| invalid_recipient())?.to_string())
}
fn parse_recipients(raw: &str, ai_enabled: bool) -> Result<Vec<Recipient>> {
    if raw.len() > 16000 { return Err(invalid_recipient()); }
    let mut entries: Vec<Recipient> = serde_json::from_str(raw).map_err(|_| invalid_recipient())?;
    if entries.len() > 20 { return Err(invalid_recipient()); }
    let mut ids = BTreeSet::new();
    for p in &mut entries {
        if p.id.is_empty() || p.id.len() > 48 || !p.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !ids.insert(p.id.clone()) || p.label.trim().is_empty() || p.label.len() > 160 || p.label.chars().any(char::is_control)
        { return Err(invalid_recipient()); }
        match p.mode.as_str() {
            "byok" => {
                let raw = p.endpoint.as_deref().ok_or_else(invalid_recipient)?;
                p.endpoint = Some(endpoint(raw)?);
                let model = p.model.as_deref().ok_or_else(invalid_recipient)?.trim();
                if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) { return Err(invalid_recipient()); }
                p.model = Some(model.into());
            }
            "external" if p.endpoint.is_none() && p.model.is_none() => {},
            _ => return Err(invalid_recipient()),
        }
    }
    if !ai_enabled { entries.retain(|p| p.mode != "byok"); }
    Ok(entries)
}
pub(super) fn recipients(ai_enabled: bool) -> Result<Vec<Recipient>> {
    #[cfg(test)]
    const DEFAULT_RECIPIENTS: &str = r#"[{"id":"test-external","label":"Test harness","mode":"external"},{"id":"test-byok","label":"Test model","mode":"byok","endpoint":"https://example.com/v1/chat/completions","model":"test-model"}]"#;
    #[cfg(not(test))]
    const DEFAULT_RECIPIENTS: &str = "[]";
    let raw = std::env::var("OBL_REVIEW_RECIPIENTS").unwrap_or_else(|_| DEFAULT_RECIPIENTS.into());
    parse_recipients(&raw, ai_enabled)
}
pub(super) fn selected_recipient(v: Option<&Value>, ai_enabled: bool) -> Result<Option<Recipient>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => recipients(ai_enabled)?.into_iter().find(|r| r.id == *id).map(Some).ok_or_else(invalid_recipient),
        _ => Err(invalid_recipient()),
    }
}
// Bind consent to the exact metadata shown to the reader. A replacement profile
// reusing the same ID after a restart cannot silently become the recipient.
pub(super) fn upload_recipient(v: Option<&Value>, ai_enabled: bool) -> Result<Option<Recipient>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(None); };
    let visible: Recipient = serde_json::from_value(v.clone()).map_err(|_| invalid_recipient())?;
    let actual = selected_recipient(Some(&json!(visible.id)), ai_enabled)?.ok_or_else(invalid_recipient)?;
    if visible != actual { return Err(invalid_recipient()); }
    Ok(Some(actual))
}
impl Recipient {
    fn matches_model(&self, base_url: &str, model: &str) -> Result<()> {
        let url = endpoint(base_url)?;
        if self.mode != "byok" || self.endpoint.as_deref() != Some(url.as_str()) || self.model.as_deref() != Some(model.trim()) {
            return Err(invalid_recipient());
        }
        Ok(())
    }
}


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
    // Old grants without a frozen recipient are not valid for transfer.
    #[serde(default)]
    recipient: Option<Recipient>,
    expires: u64,
    remaining: u64,
    instruction: String,
    versions: BTreeMap<String, u64>,
    claimed: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manager: Option<ManagerGrant>,
}
#[derive(Serialize, Deserialize)]
struct ManagerGrant {
    targets: Vec<command::Target>,
    bases: Vec<String>,
    allowed_actions: BTreeSet<String>,
    claimed: bool,
    proposal: Option<ManagerProposal>,
}
#[derive(Serialize, Deserialize)]
struct ManagerProposal {
    intent_digest: String,
    receipt: Value,
    preview: Value,
    executed: bool,
}
const MANAGER_ACTIONS: &[&str] = &["query", "inspect", "flag", "draft", "authorize", "return"];
fn manager_actions(v: &Value) -> Result<BTreeSet<String>> {
    let rows = v.as_array().filter(|a| (1..=MANAGER_ACTIONS.len()).contains(&a.len())).ok_or_else(denied)?;
    let mut out = BTreeSet::new();
    for value in rows {
        let action = value.as_str().filter(|s| MANAGER_ACTIONS.contains(s)).ok_or_else(denied)?;
        if !out.insert(action.to_owned()) { return Err(denied()); }
    }
    Ok(out)
}
fn manager_shape(v: &Value, fields: &[&str]) -> Result<()> {
    let object = v.as_object().filter(|o| o.len() == fields.len()).ok_or_else(denied)?;
    if !fields.iter().all(|key| object.contains_key(*key)) { return Err(denied()); }
    Ok(())
}
fn number(v: &Value, name: &str, max: u64) -> Result<u64> {
    v[name]
        .as_u64()
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| ApiError::bad_request("任务时限或稿次上限无效"))
}
// Inner model results are never saved when a paragraph is unaccounted for.
// External Harness proposals intentionally retain their existing protocol.
fn validate_model_coverage(sub: &Submission, v: &Value) -> Result<()> {
    let invalid = || ApiError::bad_request("模型未完整报告所授权段落，请人工检查");
    let expected: BTreeSet<&str> = sub.changes.iter().map(|change| change.id.as_str()).collect();
    let reviewed = v.get("reviewed").and_then(Value::as_array).ok_or_else(invalid)?;
    if expected.len() != sub.changes.len() || reviewed.len() != expected.len() {
        return Err(invalid());
    }
    let mut seen = BTreeSet::new();
    for value in reviewed {
        let id = value.as_str().ok_or_else(invalid)?;
        if !expected.contains(id) || !seen.insert(id) {
            return Err(invalid());
        }
    }
    Ok(())
}
impl AdminService<'_> {
    // Validate the original selected scope, not only a proposed subset. Each
    // revision and actual public chapter is frozen before any metadata leaves.
    fn manager_bases(&self, targets: &[command::Target]) -> Result<Vec<String>> {
        if !(1..=20).contains(&targets.len()) { return Err(stale()); }
        let mut seen = BTreeSet::new();
        targets.iter().map(|target| {
            let sub = self.get(&target.id)?;
            if !seen.insert(target.id.clone()) || command::Target::from_sub(&sub) != *target {
                return Err(stale());
            }
            Ok(sub.chapter(self.state)?.hash)
        }).collect()
    }
    fn validate_manager(&self, task: &Task) -> Result<()> {
        if task.mode != "manager" || task.expires <= now() { return Err(denied()); }
        let manager = task.manager.as_ref().ok_or_else(denied)?;
        let recipient = task.recipient.as_ref().ok_or_else(denied)?;
        if recipient.mode != "external" ||
            selected_recipient(Some(&json!(recipient.id)), self.state.ai_enabled)?.as_ref() != Some(recipient)
        { return Err(denied()); }
        if manager.targets.len()!=task.versions.len() || manager.targets.iter().any(|t|task.versions.get(&t.id)!=Some(&t.version))
            || self.manager_bases(&manager.targets)? != manager.bases || task.expires<=now()
        { return Err(stale()); }
        Ok(())
    }
    fn save_manager_task(&self, task: &Task) -> Result<()> {
        self.db.execute("UPDATE tasks SET data=? WHERE id=?",params![json!(task).to_string(),task.task]).map_err(db_error)?;
        Ok(())
    }
    fn manager_grant(&self, v: &Value) -> Result<Value> {
        if !self.admin || v["confirm"] != true { return Err(denied()); }
        manager_shape(v, &["items","instruction","recipient","minutes","allowed_actions","confirm"])?;
        let recipient = upload_recipient(v.get("recipient"), self.state.ai_enabled)?.ok_or_else(denied)?;
        if recipient.mode != "external" { return Err(denied()); }
        for item in v["items"].as_array().filter(|a|(1..=20).contains(&a.len())).ok_or_else(denied)? {
            manager_shape(item,&["id","version"])?;
        }
        let scopes = self.command_action("command_scope", v)?;
        let targets: Vec<command::Target> = serde_json::from_value(scopes).map_err(db_error)?;
        let bases = self.manager_bases(&targets)?;
        let allowed_actions = manager_actions(&v["allowed_actions"])?;
        let expires = now() + 60 * number(v,"minutes",15)?;
        let versions = targets.iter().map(|target| (target.id.clone(), target.version)).collect();
        let task = Task {
            task: hex::encode(rand::random::<[u8;16]>()),
            mode: "manager".into(),
            recipient: Some(recipient.clone()),
            expires,
            remaining: 1,
            instruction: field(v, "instruction", 1500)?.into(),
            versions,
            claimed: BTreeSet::new(),
            manager: Some(ManagerGrant { targets, bases, allowed_actions:allowed_actions.clone(), claimed:false, proposal:None }),
        };
        let token = secret();
        self.db.execute("DELETE FROM tasks WHERE expires<=?",[now()]).map_err(db_error)?;
        let active:u64=self.db.query_row("SELECT count(*) FROM tasks",[],|row|row.get(0)).map_err(db_error)?;
        if active>=100 { return Err(ApiError::conflict("有效授权过多，请先撤销或等待过期")); }
        self.db.execute("INSERT INTO tasks VALUES(?,?,?,?)",params![task.task,digest(&token),task.expires,json!(task).to_string()]).map_err(db_error)?;
        for (id, ver) in &task.versions {
            self.audit(id,"admin",&format!("manager_grant/{}/{}min/{}",recipient.id,v["minutes"],allowed_actions.iter().cloned().collect::<Vec<_>>().join(",")),*ver,&task.task)?;
        }
        Ok(json!({"task":task.task,"token":token,"recipient":recipient,"expires":expires,"allowed_actions":allowed_actions}))
    }
    fn manager_task(&self, key: &str) -> Result<(Task,String)> {
        let (data, hash):(String,String)=self.db.query_row(
            "SELECT data,hash FROM tasks WHERE id=? AND expires>?",
            params![key,now()],|r|Ok((r.get(0)?,r.get(1)?))
        ).map_err(|_|denied())?;
        let task:Task=serde_json::from_str(&data).map_err(db_error)?;
        if task.mode != "manager" || task.task != key || task.manager.is_none() || task.expires<=now() { return Err(denied()); }
        Ok((task,hash))
    }
    fn manager_action(&self, action: &str, v: &Value) -> Result<Value> {
        if action == "manager_grant" { return self.manager_grant(v); }
        manager_shape(v, if action == "manager_propose" { &["task","intent"] } else { &["task"] })?;
        let key = field(v,"task",32)?;
        let (mut task, hash) = self.manager_task(key)?;
        if action == "manager_preview" {
            if !self.admin { return Err(denied()); }
            self.validate_manager(&task)?;
            let manager=task.manager.as_ref().ok_or_else(denied)?;
            let proposal=manager.proposal.as_ref().filter(|p|!p.executed).ok_or_else(stale)?;
            let mut preview=proposal.preview.clone();
            preview["task"]=json!(task.task);
            preview["recipient"]=json!(task.recipient);
            preview["allowed_actions"]=json!(manager.allowed_actions);
            return Ok(preview);
        }
        if self.admin || self.token.len()!=64 || hash != digest(&self.token) { return Err(denied()); }
        if action == "manager_claim" {
            self.validate_manager(&task)?;
            let manager=task.manager.as_mut().ok_or_else(denied)?;
            // Retrying a lost response is harmless while the same grant is live.
            if manager.proposal.is_some() { return Err(stale()); }
            let first_claim=!manager.claimed;
            manager.claimed=true;
            let claim=json!({"instruction":task.instruction,"items":command::metadata(&manager.targets),
                "allowed_actions":manager.allowed_actions,"expires":task.expires});
            if first_claim {
                self.save_manager_task(&task)?;
                for (id, ver) in &task.versions { self.audit(id,"manager","manager_claim",*ver,key)?; }
            }
            return Ok(claim);
        }
        if action != "manager_propose" { return Err(denied()); }
        let manager=task.manager.as_ref().ok_or_else(denied)?;
        if !manager.claimed { return Err(denied()); }
        let intent=command::validate_intent(&v["intent"],manager.targets.len())?;
        if !manager.allowed_actions.contains(&intent.action) || !MANAGER_ACTIONS.contains(&intent.action.as_str()) {
            return Err(denied());
        }
        let intent_digest=digest(serde_json::to_vec(&intent).map_err(db_error)?);
        if let Some(p)=&manager.proposal {
            if p.intent_digest!=intent_digest { return Err(stale()); }
            // Same receipt, no extra plan. After successful execution the
            // proposal's original versions changed; replay reveals no new data.
            if !p.executed { self.validate_manager(&task)?; }
            else {
                let recipient=task.recipient.as_ref().ok_or_else(denied)?;
                if selected_recipient(Some(&json!(recipient.id)),self.state.ai_enabled)?.as_ref()!=Some(recipient) {
                    return Err(denied());
                }
            }
            return Ok(p.receipt.clone());
        }
        self.validate_manager(&task)?;
        let preview=self.finalize_command_intent(&manager.targets,intent,Some((key,task.expires)))?;
        if task.expires<=now() { return Err(stale()); }
        let receipt=json!({"accepted":true,"action":preview["action"],"count":preview["items"].as_array().ok_or_else(stale)?.len(),
            "requires_confirmation":preview["requires_confirmation"],"expires":preview["expires"].as_u64().unwrap_or(task.expires)});
        task.manager.as_mut().ok_or_else(denied)?.proposal=Some(ManagerProposal {
            intent_digest,receipt:receipt.clone(),preview,executed:false
        });
        task.remaining=0;
        self.save_manager_task(&task)?;
        for (id,ver) in &task.versions { self.audit(id,"manager","manager_propose",*ver,key)?; }
        Ok(receipt)
    }
    /// Consume the matching manager proposal inside command_execute's same
    /// transaction. Later failure rolls back this state along with the command.
    pub(super) fn consume_manager_plan(
        &self, key:&str, plan:&str, expected:&str, action:&str, targets:&[command::Target], expires:u64
    )->Result<()> {
        if !self.admin || !matches!(action,"authorize"|"return") { return Err(denied()); }
        let (mut task,_)=self.manager_task(key)?;
        self.validate_manager(&task)?;
        if expires>task.expires { return Err(stale()); }
        let manager=task.manager.as_mut().ok_or_else(denied)?;
        if !manager.claimed || !manager.allowed_actions.contains(action) { return Err(denied()); }
        let proposal=manager.proposal.as_mut().filter(|p|!p.executed).ok_or_else(stale)?;
        let p=&proposal.preview;
        if p["plan"]!=plan || p["digest"]!=expected || p["action"]!=action || p["items"]!=json!(targets)
            || p["expires"]!=expires || p["requires_confirmation"]!=true
        { return Err(stale()); }
        proposal.executed=true;
        self.save_manager_task(&task)
    }

    fn grant(&self, v: &Value) -> Result<Value> {
        let mode = field(v, "mode", 12)?;
        if v["confirm"] != true
            || !(mode == "external" || (mode == "byok" && self.state.ai_enabled))
        {
            return Err(denied());
        }
        let recipient = selected_recipient(v.get("recipient"), self.state.ai_enabled)?.ok_or_else(invalid_recipient)?;
        if recipient.mode != mode { return Err(invalid_recipient()); }
        let items = v["items"]
            .as_array()
            .filter(|a| (1..=20).contains(&a.len()))
            .ok_or_else(|| ApiError::bad_request("一次授权 1–20 稿"))?;
        let mut t = Task {
            task: hex::encode(rand::random::<[u8; 16]>()),
            mode: mode.into(),
            recipient: Some(recipient.clone()),
            expires: now() + 60 * number(v, "minutes", 60)?,
            remaining: number(v, "budget", 20)?.min(items.len() as u64),
            instruction: field(v, "instruction", 1500)?.into(),
            versions: BTreeMap::new(),
            claimed: BTreeSet::new(),
            manager: None,
        };
        for i in items {
            let sub = self.get(field(i, "id", 32)?)?;
            if i["version"] != sub.version
                || t.versions.insert(sub.id.clone(), sub.version).is_some()
            {
                return Err(stale());
            }
            sub.context(self.state, &recipient)?;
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
                &format!("grant/{mode}/{}/{}/{}/{}min/{}", recipient.id, recipient.endpoint.as_deref().unwrap_or("external"), recipient.model.as_deref().unwrap_or("-"), v["minutes"], t.remaining),
                *ver,
                &t.task,
            )?;
        }
        Ok(
            json!({"task":t.task,"expires":t.expires,"recipient":recipient,"token":if mode=="external"{Some(token)}else{None}}),
        )
    }
    pub(super) fn task_action(&self, action: &str, v: &Value) -> Result<Value> {
        if matches!(action,"manager_grant"|"manager_claim"|"manager_propose"|"manager_preview") {
            return self.manager_action(action,v);
        }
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
                let mut entry=json!({"task":t.task,"mode":t.mode,"recipient":t.recipient,"remaining":t.remaining,"claimed":t.claimed.len(),"expires":t.expires,"ids":t.versions.keys().collect::<Vec<_>>()});
                if let Some(manager)=&t.manager {
                    entry["manager_state"]=json!(match &manager.proposal {
                        Some(p) if p.executed => "executed",
                        Some(_) => "proposed",
                        None if manager.claimed => "claimed",
                        None => "issued",
                    });
                    entry["has_proposal"]=json!(manager.proposal.as_ref().is_some_and(|p|!p.executed));
                    entry["allowed_actions"]=json!(manager.allowed_actions);
                    entry["claimed"]=json!(if manager.claimed {1} else {0});
                }
                entries.push(entry);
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
            if let Some(plan)=t.manager.as_ref().and_then(|m|m.proposal.as_ref()).and_then(|p|p.preview["plan"].as_str()) {
                self.db.execute("DELETE FROM command_plans WHERE id=?",[plan]).map_err(db_error)?;
            }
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
        let recipient = t.recipient.as_ref().ok_or_else(denied)?;
        // An operator removing/replacing a recipient also disables existing grants.
        if selected_recipient(Some(&json!(recipient.id)), self.state.ai_enabled)?.as_ref() != Some(recipient) {
            return Err(denied());
        }
        if action == "begin_model" {
            recipient.matches_model(field(v, "endpoint", 1024)?, field(v, "model", 200)?)?;
        }
        let context = sub.context(self.state, recipient)?;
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
        if action == "finish_model" {
            validate_model_coverage(&sub, v)?;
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
    fn context(&self, s: &AppState, recipient: &Recipient) -> Result<Value> {
        if self.recipient.as_ref() != Some(recipient) || self.status != "pending" || self.draft.is_some() {
            return Err(denied());
        }
        let originals = self.verify(s, &self.changes)?;
        let mut ctx = json!({"edition":self.edition,"originals":originals,"changes":self.changes});
        // The public site copy may have already declared language codes.
        // Do not pull private Skill files, glossary, references, or other chapters
        // into a submission's explicitly scoped model context.
        if recipient.mode == "byok" {
            let folder = s.books_dir.join(&self.book);
            let path = store::canonical_inside(&folder, &s.books_dir).ok_or_else(stale)?;
            let stored = store::load_site_book_stored(&path).map_err(|_| stale())?;
            if !stored.public || stored.id != self.book || stored.edition != self.edition {
                return Err(stale());
            }
            if let Some(lang) = store::normalize_language(stored.extra.get("source_language")) {
                ctx["source_language"] = json!(lang);
            }
            let target = stored.extra.get("edition_languages").and_then(Value::as_object)
                .and_then(|m| m.get(&self.edition)).or_else(|| stored.extra.get("target_language"));
            if let Some(lang) = store::normalize_language(target) {
                ctx["target_language"] = json!(lang);
            }
        }
        if ctx.to_string().len() > 64000 {
            return Err(ApiError::too_large("超出自动校对范围，请人工审核"));
        }
        Ok(ctx)
    }
}

pub(super) fn model_config(v:&Value)->Result<crate::ai::LlmConfig>{
    let mut config: crate::ai::LlmConfig = serde_json::from_value(v["llm"].clone())
        .map_err(|_| ApiError::bad_request("检查模型设置"))?;
    if config.api_key.trim().is_empty() || config.api_key.len() > 4096 || config.api_key.chars().any(char::is_control) {
        return Err(ApiError::bad_request("模型密钥无效"));
    }
    config.base_url = endpoint(&config.base_url)?;
    if config.base_url.starts_with("http://") && !crate::ai::allow_local_llm_env() { return Err(invalid_recipient()); }
    config.model = config.model.trim().to_owned();
    // Ignore caller-supplied tool/search configuration even if it is present.
    config.native_web_search = None;
    config.extra_body = None;
    Ok(config)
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
    let config=model_config(&v)?;
    let req = json!({"id":v["id"],"task":v["task"]});
    let start = state.clone();
    let input = json!({"id":v["id"],"task":v["task"],"endpoint":config.base_url,"model":config.model});
    let context = tokio::task::spawn_blocking(move || {
        execute(&start, true, String::new(), "begin_model", &input)
    })
    .await
    .map_err(db_error)??;
    let response = crate::ai::proofread(&config, &context).await.map_err(|_| ApiError::bad_request("校对失败，已领取本稿次；其他稿件仍可继续。重试请重新授权。"))?;
    if !routes::is_admin_req(&state, &headers) {
        return Err(denied());
    }
    let proposal = json!({"id":req["id"],"task":req["task"],"reviewed":response["reviewed"],"report":response["report"],"edits":response["edits"]});
    let finish = state.clone();
    let mut result = tokio::task::spawn_blocking(move || {
        execute(&finish, true, String::new(), "finish_model", &proposal)
    })
    .await
    .map_err(db_error)??;
    // Usage is optional provider response metadata, not part of the saved draft.
    if let Some(usage) = response.get("usage") {
        result["usage"] = usage.clone();
    }
    Ok(result)
}

#[cfg(test)]
mod recipient_tests {
    use super::*;
    #[test]
    fn manager_action_and_shape_whitelists_are_closed() {
        assert_eq!(manager_actions(&json!(["query","return"])).unwrap().len(),2);
        for bad in [json!([]),json!(["query","query"]),json!(["close"]),json!(["discard"]),json!(["publish"]),json!(["sample"]),json!(["exec"])] {
            assert!(manager_actions(&bad).is_err());
        }
        assert!(manager_shape(&json!({"task":"a","intent":{}}),&["task","intent"]).is_ok());
        assert!(manager_shape(&json!({"task":"a","intent":{},"confirm":true}),&["task","intent"]).is_err());
        assert!(manager_shape(&json!({"task":"a","id":"b"}),&["task","intent"]).is_err());
    }
    #[test]
    fn recipient_config_and_frozen_endpoint_matching() {
        let raw = r#"[{"id":"approved","mode":"byok","label":"Approved provider","endpoint":"https://example.com/v1/","model":"m1"}]"#;
        let p = parse_recipients(raw, true).unwrap().remove(0);
        assert!(p.matches_model("https://example.com/v1", "m1").is_ok());
        assert!(p.matches_model("https://example.com/v1/chat/completions", "m1").is_ok());
        assert!(p.matches_model("https://example.net/v1", "m1").is_err());
        assert!(p.matches_model("https://example.com/v1", "m2").is_err());
        assert!(p.matches_model("https://example.com/v1?token=secret", "m1").is_err());
        assert!(p.matches_model("https://u:p@example.com/v1", "m1").is_err());
        assert!(parse_recipients(raw, false).unwrap().is_empty());
        assert!(parse_recipients(r#"[{"id":"x","mode":"external","label":"Local harness","endpoint":"https://example.com"}]"#, true).is_err());
        assert!(parse_recipients("[]", true).unwrap().is_empty());
    }
}
