//! Bounded natural-language admin planning. The model never receives tools or
//! private submission content. Only explicit, version-bound previews may mutate.
use super::*;
use std::collections::BTreeSet;

const PLAN_TTL: u64 = 15 * 60;
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub(super) id: String,
    pub(super) version: u64,
    book: String,
    edition: String,
    chapter: String,
    status: String,
}
impl Target {
    pub(super) fn from_sub(s: &Submission) -> Self {
        Self { id:s.id.clone(), version:s.version, book:s.book.clone(), edition:s.edition.clone(), chapter:s.chapter.clone(), status:s.status.clone() }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Intent {
    pub(super) action: String,
    pub(super) items: Vec<usize>,
    #[serde(default)]
    feedback: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    action: String,
    items: Vec<Target>,
    // Freeze current chapter content for actions opening a new upload window.
    bases: Vec<Option<String>>,
    feedback: Option<String>,
    expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin_task: Option<String>,
}
fn invalid() -> ApiError {
    ApiError::bad_request("无法生成明确的操作方案，请缩小范围或重新说明")
}
fn is_active(s: &str) -> bool {
    matches!(s, "requested" | "authorized" | "pending" | "prepared")
}
fn is_mutation(action: &str) -> bool {
    matches!(action, "authorize" | "return" | "close" | "discard")
}
pub(super) fn validate_intent(v: &Value, count: usize) -> Result<Intent> {
    let mut i: Intent = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    if !matches!(i.action.as_str(), "sample" | "proofread" | "query" | "inspect" | "flag" | "draft" | "authorize" | "return" | "close" | "discard") {
        return Err(invalid());
    }
    if i.action == "query" && i.items.is_empty() {
        i.items = (1..=count).collect();
    }
    if i.items.is_empty() || i.items.len() > 20 ||
        i.items.iter().any(|n| *n == 0 || *n > count) ||
        i.items.iter().copied().collect::<BTreeSet<_>>().len() != i.items.len() {
        return Err(invalid());
    }
    match i.action.as_str() {
        "return" | "close" => {
            field(v, "feedback", 1500)?;
        }
        "flag" | "draft" => {
            if i.feedback.is_some() { field(v, "feedback", 1500)?; }
        }
        _ if i.feedback.is_some() => return Err(invalid()),
        _ => {}
    }
    Ok(i)
}
fn eligibility(sub: &Submission, action: &str) -> Result<()> {
    if !is_active(&sub.status) { return Err(stale()); }
    let allowed = match action {
        "authorize" => matches!(sub.status.as_str(), "requested" | "authorized"),
        "return" => matches!(sub.status.as_str(), "pending" | "prepared"),
        "close" => true,
        "discard" => sub.status == "pending" && sub.draft.is_some(),
        "sample" | "proofread" | "query" | "inspect" | "flag" | "draft" => true,
        _ => false,
    };
    if !allowed { return Err(stale()); }
    Ok(())
}
fn profile(v: &Value, enabled: bool) -> Result<Value> {
    let r = tasks::upload_recipient(v.get("recipient"), enabled)?.ok_or_else(denied)?;
    let r = json!(r);
    if r["mode"] != "byok" { return Err(denied()); }
    Ok(r)
}
pub(super) fn metadata(items: &[Target]) -> Value {
    json!(items.iter().enumerate().map(|(n,t)| json!({
        "ordinal":n+1,"book":t.book,"edition":t.edition,"chapter":t.chapter,"status":t.status
    })).collect::<Vec<_>>())
}
// The operator selects one actual site chapter before interpretation. The model can
// choose only a count or ordinal span, not a source, recipient, ID, URL or mutation.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum ProofIntent {
    Query {},
    Sample { count: usize },
    Range { first: usize, last: usize },
}
fn validate_proof_intent(v: Value, eligible: usize, textual: usize) -> Result<ProofIntent> {
    let intent: ProofIntent = serde_json::from_value(v).map_err(|_| invalid())?;
    match &intent {
        ProofIntent::Query {} => {},
        ProofIntent::Sample { count } if (1..=eligible.min(120)).contains(count) => {},
        ProofIntent::Range { first, last }
            if *first > 0 && first <= last && *last <= textual && last - first < 120 => {},
        _ => return Err(invalid()),
    }
    Ok(intent)
}

async fn plan_proof(
    state: Arc<AppState>,
    headers: HeaderMap,
    v: &Value,
    instruction: &str,
    recipient: Value,
    config: &crate::ai::LlmConfig,
) -> Result<Value> {
    if v.get("items").is_some_and(|x| !x.is_null()) {
        return Err(invalid());
    }
    let chosen = v["proof_scope"].as_object().filter(|o| o.len() == 3).ok_or_else(invalid)?;
    let scope = json!({
        "book":field(&v["proof_scope"],"book",64)?,
        "edition":field(&v["proof_scope"],"edition",120)?,
        "chapter":field(&v["proof_scope"],"chapter",128)?
    });
    if !chosen.keys().all(|k| scope.get(k).is_some()) { return Err(invalid()); }
    let start = state.clone();
    let input = scope.clone();
    let index = tokio::task::spawn_blocking(move ||
        execute(&start, true, String::new(), "proof_index", &input)
    ).await.map_err(db_error)??;
    let eligible = index["eligible_ids"].as_array().ok_or_else(stale)?;
    let textual = index["text_ids"].as_array().ok_or_else(stale)?;
    let revision = index["revision"].as_str().ok_or_else(stale)?;
    let meta = json!({
        "book":scope["book"],"edition":scope["edition"],"chapter":scope["chapter"],
        "eligible_count":eligible.len(),"text_count":textual.len()
    });
    // Empty chapter: no paid interpretation call needed.
    if eligible.is_empty() {
        return Ok(json!({"action":"proof_query","requires_confirmation":false,"eligible":0}));
    }
    let intent = crate::ai::admin_proof_intent(config, instruction, &meta).await?;
    if !routes::is_admin_req(&state, &headers) { return Err(denied()); }
    let mut proof = scope;
    proof["recipient"] = recipient;
    let action = match validate_proof_intent(intent, eligible.len(), textual.len())? {
        ProofIntent::Query {} => {
            return Ok(json!({"action":"proof_query","requires_confirmation":false,"eligible":eligible.len()}));
        }
        ProofIntent::Sample { count } => {
            proof["mode"] = json!("sample");
            proof["count"] = json!(count);
            // The model has no control over the sample seed or selected IDs.
            proof["seed"] = json!(secret());
            "proof_sample"
        }
        ProofIntent::Range { first, last } => {
            proof["mode"] = json!("range");
            proof["first"] = json!(textual[first - 1].as_str().ok_or_else(stale)?);
            proof["last"] = json!(textual[last - 1].as_str().ok_or_else(stale)?);
            "proof_range"
        }
    };
    let finish = state.clone();
    let input = proof.clone();
    let preview = tokio::task::spawn_blocking(move ||
        execute(&finish, true, String::new(), "proof_plan", &input)
    ).await.map_err(db_error)??;
    if preview["revision"] != revision { return Err(stale()); }
    // A normal proof_plan preview, never a command_execute capability. The
    // human must explicitly confirm each normal proof_run batch to send text.
    Ok(json!({"action":action,"proof":proof,"preview":preview,"requires_confirmation":true}))
}

impl AdminService<'_> {
    /// Internal shared planner: external callers can create a preview only after
    /// their own manager capability is verified. This method never applies changes.
    pub(super) fn finalize_command_intent(
        &self, scope: &[Target], intent: Intent, origin: Option<(&str, u64)>
    ) -> Result<Value> {
        let mut items = Vec::new();
        let mut bases = Vec::new();
        for n in intent.items {
            let t = &scope[n-1];
            let sub = self.get(&t.id)?;
            if Target::from_sub(&sub) != *t { return Err(stale()); }
            eligibility(&sub, &intent.action)?;
            if matches!(intent.action.as_str(), "sample" | "proofread") {
                // This only offers navigation; verify that the actual public chapter still exists.
                sub.chapter(self.state)?;
            }
            let base = if matches!(intent.action.as_str(), "authorize" | "return") {
                Some(sub.chapter(self.state)?.hash)
            } else { None };
            items.push(t.clone());
            bases.push(base);
        }
        let mut response = json!({"action":intent.action,"items":items,"feedback":intent.feedback,"requires_confirmation":false});
        if !is_mutation(&intent.action) {
            // Flag/draft are suggestions only; no state or draft changed.
            return Ok(response);
        }
        let expires = origin.map(|(_, expires)| expires).unwrap_or(u64::MAX).min(now()+PLAN_TTL);
        if expires <= now() { return Err(stale()); }
        let p = Plan { action:intent.action, items, bases, feedback:intent.feedback, expires, origin_task:origin.map(|(task,_)| task.to_owned()) };
        let data = serde_json::to_string(&p).map_err(db_error)?;
        let hash = digest(&data);
        let id = hex::encode(rand::random::<[u8;16]>());
        self.db.execute("DELETE FROM command_plans WHERE expires<=?",[now()]).map_err(db_error)?;
        let count: u64 = self.db.query_row("SELECT count(*) FROM command_plans",[],|r|r.get(0)).map_err(db_error)?;
        if count >= 100 { return Err(ApiError::conflict("待确认方案过多，请稍后重试")); }
        self.db.execute("INSERT INTO command_plans VALUES(?,?,?)",params![id,p.expires,data]).map_err(db_error)?;
        response["requires_confirmation"] = json!(true);
        response["plan"] = json!(id);
        response["digest"] = json!(hash);
        response["expires"] = json!(p.expires);
        Ok(response)
    }
    pub(super) fn command_action(&self, action: &str, v: &Value) -> Result<Value> {
        if !self.admin { return Err(denied()); }
        match action {
            "command_profiles" => {
                let profiles = tasks::recipients(self.state.ai_enabled)?.into_iter().map(|r| json!(r)).collect::<Vec<_>>();
                let entries = profiles.iter().filter(|r| r["mode"] == "byok").collect::<Vec<_>>();
                let external = profiles.iter().filter(|r| r["mode"] == "external").collect::<Vec<_>>();
                Ok(json!({"recipients":entries,"external_recipients":external}))
            }
            "command_scope" => {
                let chosen = v["items"].as_array().filter(|a| (1..=20).contains(&a.len())).ok_or_else(invalid)?;
                let mut ids = BTreeSet::new();
                let mut items = Vec::with_capacity(chosen.len());
                for x in chosen {
                    let id = field(x,"id",32)?;
                    let sub = self.get(id)?;
                    if !ids.insert(id) || x["version"] != sub.version || !is_active(&sub.status) {
                        return Err(stale());
                    }
                    // No manuscript or note crosses the provider boundary.
                    items.push(Target::from_sub(&sub));
                }
                Ok(json!(items))
            }
            "command_finalize" => {
                let scope: Vec<Target> = serde_json::from_value(v["scope"].clone()).map_err(|_| invalid())?;
                if !(1..=20).contains(&scope.len()) { return Err(invalid()); }
                let intent = validate_intent(&v["intent"], scope.len())?;
                self.finalize_command_intent(&scope, intent, None)
            }
            "command_execute" => {
                if v["confirm"] != true { return Err(denied()); }
                let id = field(v,"plan",32)?;
                let expected = field(v,"digest",64)?;
                let data:String = self.db.query_row("SELECT data FROM command_plans WHERE id=? AND expires>?",params![id,now()],|r|r.get(0)).map_err(|_|stale())?;
                if digest(&data) != expected { return Err(stale()); }
                let p:Plan = serde_json::from_str(&data).map_err(db_error)?;
                if !is_mutation(&p.action) || p.items.is_empty() || p.items.len()>20 || p.items.len()!=p.bases.len() || p.expires<=now() { return Err(stale()); }
                for (t, base) in p.items.iter().zip(&p.bases) {
                    let sub = self.get(&t.id)?;
                    if Target::from_sub(&sub) != *t { return Err(stale()); }
                    eligibility(&sub,&p.action)?;
                    if let Some(base) = base {
                        if sub.chapter(self.state)?.hash != *base { return Err(stale()); }
                    } else if matches!(p.action.as_str(),"authorize"|"return") { return Err(stale()); }
                }
                if let Some(task) = &p.origin_task {
                    // A separately authorized human must still be confirming
                    // the exact live proposal; revoke/expiry cannot be bypassed.
                    self.consume_manager_plan(task, id, expected, &p.action, &p.items, p.expires)?;
                }
                // dispatch is invoked inside the surrounding SQLite transaction.
                // Any failure rolls back the entire batch and leaves the plan unconsumed.
                let mut results = Vec::new();
                for t in &p.items {
                    let args=json!({"id":t.id,"version":t.version,"feedback":p.feedback});
                    let result=self.dispatch(&p.action,&args)?;
                    let version=result["version"].as_u64().ok_or_else(stale)?;
                    self.audit(&t.id,"admin","command_execute",version,expected)?;
                    results.push(json!({"id":t.id,"version":version,"status":result["status"]}));
                }
                self.db.execute("DELETE FROM command_plans WHERE id=?",[id]).map_err(db_error)?;
                Ok(json!({"action":p.action,"results":results}))
            }
            _ => Err(denied())
        }
    }
}
pub(super) async fn plan(state: Arc<AppState>, headers: HeaderMap, v: Value) -> Result<Value> {
    if !state.ai_enabled || !routes::is_admin_req(&state,&headers)
        || headers.contains_key(header::AUTHORIZATION) || v["consent"] != true {
        return Err(denied());
    }
    let instruction = field(&v,"instruction",1500)?.to_owned();
    let recipient = profile(&v,state.ai_enabled)?;
    let mut config:crate::ai::LlmConfig=serde_json::from_value(v["llm"].clone()).map_err(|_|invalid())?;
    // The operator has approved this exact model endpoint. No tools/search,
    // custom body, credentials in URLs or alternate recipients.
    let normalized_endpoint = tasks::endpoint(&config.base_url)?;
    if recipient["endpoint"] != normalized_endpoint.as_str() || recipient["model"] != config.model.trim()
        || config.api_key.trim().is_empty() || config.api_key.len()>4096
        || config.api_key.chars().any(char::is_control) {
        return Err(denied());
    }
    config.base_url=recipient["endpoint"].as_str().ok_or_else(denied)?.to_owned();
    config.model=recipient["model"].as_str().ok_or_else(denied)?.to_owned();
    if config.base_url.starts_with("http://") && !crate::ai::allow_local_llm_env(){return Err(denied());}
    config.native_web_search=None;
    config.extra_body=None;
    let _permit=state.ai_inflight.try_acquire().map_err(|_|ApiError::conflict("模型任务繁忙"))?;
    if v.get("proof_scope").is_some() {
        return plan_proof(state.clone(), headers, &v, &instruction, recipient, &config).await;
    }
    let start=state.clone();
    let scope_input=json!({"items":v["items"]});
    let scope=tokio::task::spawn_blocking(move || execute(&start,true,String::new(),"command_scope",&scope_input)).await.map_err(db_error)??;
    let items:Vec<Target>=serde_json::from_value(scope.clone()).map_err(db_error)?;
    let intent=crate::ai::admin_intent(&config,&instruction,&metadata(&items)).await?;
    if !routes::is_admin_req(&state,&headers){return Err(denied());}
    let finish=state.clone();
    let input=json!({"scope":scope,"intent":intent});
    tokio::task::spawn_blocking(move || execute(&finish,true,String::new(),"command_finalize",&input)).await.map_err(db_error)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proof_planner_validates_exact_scope_and_no_extra_fields() {
        assert_eq!(validate_proof_intent(json!({"action":"sample","count":2}),3,5).unwrap(), ProofIntent::Sample { count:2 });
        assert_eq!(validate_proof_intent(json!({"action":"range","first":2,"last":5}),3,5).unwrap(), ProofIntent::Range { first:2,last:5 });
        assert_eq!(validate_proof_intent(json!({"action":"query"}),0,0).unwrap(), ProofIntent::Query {});
        for bad in [
            json!({"action":"sample","count":4}),
            json!({"action":"sample","count":0}),
            json!({"action":"sample","count":1,"seed":"model-chosen"}),
            json!({"action":"range","first":0,"last":1}),
            json!({"action":"range","first":4,"last":2}),
            json!({"action":"range","first":1,"last":6}),
            json!({"action":"range","first":1,"last":2,"book":"elsewhere"}),
            json!({"action":"query","chapter":"elsewhere"}),
            json!({"action":"publish"}),
        ] { assert!(validate_proof_intent(bad,3,5).is_err()); }
        assert!(validate_proof_intent(json!({"action":"range","first":1,"last":121}),200,200).is_err());
    }
    #[test]
    fn planner_cannot_exceed_scope_or_emit_unknown_action() {
        assert!(validate_intent(&json!({"action":"query","items":[]}),2).is_ok());
        assert!(validate_intent(&json!({"action":"close","items":[1],"feedback":"reason"}),1).is_ok());
        assert!(validate_intent(&json!({"action":"close","items":[1]}),1).is_err());
        assert!(validate_intent(&json!({"action":"authorize","items":[2]}),1).is_err());
        assert!(validate_intent(&json!({"action":"authorize","items":[1,1]}),2).is_err());
        assert!(validate_intent(&json!({"action":"publish","items":[1]}),1).is_err());
        assert!(validate_intent(&json!({"action":"authorize","items":[1],"url":"https://example.com"}),1).is_err());
    }
}
