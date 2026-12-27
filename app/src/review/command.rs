//! Bounded natural-language admin planning. The model never receives tools or
//! private submission content. Only explicit, version-bound previews may mutate.
use super::*;
use std::collections::BTreeSet;

const PLAN_TTL: u64 = 15 * 60;
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Target {
    id: String,
    version: u64,
    book: String,
    edition: String,
    chapter: String,
    status: String,
}
impl Target {
    fn from_sub(s: &Submission) -> Self {
        Self { id:s.id.clone(), version:s.version, book:s.book.clone(), edition:s.edition.clone(), chapter:s.chapter.clone(), status:s.status.clone() }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    action: String,
    items: Vec<usize>,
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
fn validate_intent(v: &Value, count: usize) -> Result<Intent> {
    let mut i: Intent = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    if !matches!(i.action.as_str(), "query" | "inspect" | "flag" | "draft" | "authorize" | "return" | "close" | "discard") {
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
        "query" | "inspect" | "flag" | "draft" => true,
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
fn metadata(items: &[Target]) -> Value {
    json!(items.iter().enumerate().map(|(n,t)| json!({
        "ordinal":n+1,"book":t.book,"edition":t.edition,"chapter":t.chapter,"status":t.status
    })).collect::<Vec<_>>())
}
impl AdminService<'_> {
    pub(super) fn command_action(&self, action: &str, v: &Value) -> Result<Value> {
        if !self.admin { return Err(denied()); }
        match action {
            "command_profiles" => {
                let entries = tasks::recipients(self.state.ai_enabled)?.into_iter().map(|r| json!(r))
                    .filter(|r| r["mode"] == "byok").collect::<Vec<_>>();
                Ok(json!({"recipients":entries}))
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
                let mut items = Vec::new();
                let mut bases = Vec::new();
                for n in intent.items {
                    let t = &scope[n-1];
                    let sub = self.get(&t.id)?;
                    if Target::from_sub(&sub) != *t { return Err(stale()); }
                    eligibility(&sub, &intent.action)?;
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
                let p = Plan { action:intent.action, items, bases, feedback:intent.feedback, expires:now()+PLAN_TTL };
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
