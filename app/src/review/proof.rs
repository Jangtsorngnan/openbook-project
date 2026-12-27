//! Site manuscripts only. No synthetic submissions, user drafts or fallback editions.
use super::*;
use crate::chapter::TRANSLATABLE_KINDS;
use std::collections::BTreeSet;

const MAX_ROWS: usize = 120;
const MAX_BYTES: usize = 6000;
const BATCH: usize = 6;
fn invalid() -> ApiError {
    ApiError::bad_request("请选择有效的章节、段落范围或抽检数量")
}

#[derive(Serialize, Deserialize, Clone)]
struct Pair {
    kind: String,
    id: String,
    original: String,
    text: String,
}

// Compute eligibility once, using exactly the same serialized byte estimate
// that constrains each batch. Missing and oversized rows remain addressable
// by their chapter IDs so a range never silently jumps over them.
#[derive(Clone, Copy)]
enum Availability {
    Missing,
    Oversize,
    Eligible(usize),
}
struct Candidate {
    pair: Pair,
    availability: Availability,
}
fn candidates(ch: &Chapter) -> Result<Vec<Candidate>> {
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for row in &ch.rows {
        if !TRANSLATABLE_KINDS.contains(&row.kind.as_str()) {
            continue;
        }
        if row.id.trim().is_empty() || row.id.len() > 1024 || !seen.insert(&row.id) {
            return Err(invalid());
        }
        let original = row.text.as_deref().unwrap_or_default();
        let text = ch
            .translated
            .get(&row.id)
            .map(String::as_str)
            .unwrap_or_default();
        let pair = Pair {
            kind: row.kind.clone(),
            id: row.id.clone(),
            original: original.into(),
            text: text.into(),
        };
        let availability = if original.trim().is_empty() || text.trim().is_empty() {
            Availability::Missing
        } else {
            let bytes = serde_json::to_vec(&pair).map_err(db_error)?.len() + pair.id.len() + 64;
            if bytes > MAX_BYTES {
                Availability::Oversize
            } else {
                Availability::Eligible(bytes)
            }
        };
        rows.push(Candidate { pair, availability });
    }
    Ok(rows)
}

#[derive(Serialize, Deserialize)]
struct Plan {
    book: String,
    edition: String,
    chapter: String,
    revision: String,
    mode: String,
    seed: Option<String>,
    // Chapter-level counts, independent of the requested range.
    total: usize,
    eligible: usize,
    // Sample scope is the entire chapter; range scope is inclusive of
    // both endpoints on the original textual order.
    scope_total: usize,
    scope_eligible: usize,
    requested: usize,
    selected: usize,
    excluded: Vec<String>,
    missing: Vec<String>,
    oversize: Vec<String>,
    batches: Vec<Vec<Pair>>,
}
impl Plan {
    fn build(ch: Chapter, v: &Value) -> Result<Self> {
        let book = field(v, "book", 64)?.to_owned();
        let edition = field(v, "edition", 120)?.to_owned();
        let chapter = field(v, "chapter", 128)?.to_owned();
        let mode = field(v, "mode", 12)?.to_owned();
        let rows = candidates(&ch)?;
        let total = rows.len();
        let eligible = rows
            .iter()
            .filter(|r| matches!(r.availability, Availability::Eligible(_)))
            .count();
        let (scope, requested, seed) = match mode.as_str() {
            "sample" => {
                let seed = field(v, "seed", 128)?;
                let count = v["count"]
                    .as_u64()
                    .filter(|n| (1..=MAX_ROWS as u64).contains(n))
                    .ok_or_else(invalid)? as usize;
                (0..total, count, Some(seed.to_owned()))
            }
            "range" => {
                let index = |key: &str| {
                    rows.iter()
                        .position(|r| v[key] == r.pair.id)
                        .ok_or_else(invalid)
                };
                let (first, last) = (index("first")?, index("last")?);
                if first > last || last - first >= MAX_ROWS {
                    return Err(invalid());
                }
                (first..last + 1, last - first + 1, None)
            }
            _ => return Err(invalid()),
        };
        let scope_total = scope.len();
        let mut excluded = Vec::new();
        let mut missing = Vec::new();
        let mut oversize = Vec::new();
        let mut indices = Vec::new();
        for i in scope {
            let row = &rows[i];
            match row.availability {
                Availability::Eligible(_) => indices.push(i),
                Availability::Missing => {
                    excluded.push(row.pair.id.clone());
                    missing.push(row.pair.id.clone());
                }
                Availability::Oversize => {
                    excluded.push(row.pair.id.clone());
                    oversize.push(row.pair.id.clone());
                }
            }
        }
        let scope_eligible = indices.len();
        if let Some(seed) = &seed {
            // Hash only eligible rows so the requested sample cannot be
            // silently reduced by an unprocessable paragraph.
            indices.sort_by_cached_key(|&i| {
                digest(json!([seed, ch.hash, rows[i].pair.id]).to_string())
            });
            indices.truncate(requested);
            indices.sort_unstable();
        }
        let selected = indices.len();
        let mut batches: Vec<Vec<Pair>> = vec![];
        let mut used = 0;
        for i in indices {
            let row = &rows[i];
            let Availability::Eligible(bytes) = row.availability else {
                unreachable!("only eligible candidate indices are batched");
            };
            if batches
                .last()
                .is_none_or(|b| b.len() >= BATCH || used + bytes > MAX_BYTES)
            {
                batches.push(vec![]);
                used = 0;
            }
            used += bytes;
            batches.last_mut().unwrap().push(row.pair.clone());
        }
        Ok(Self {
            book,
            edition,
            chapter,
            revision: ch.hash,
            mode,
            seed,
            total,
            eligible,
            scope_total,
            scope_eligible,
            requested,
            selected,
            excluded,
            missing,
            oversize,
            batches,
        })
    }
}
// A paragraph is charged at most once per source revision and configured model,
// even across overlapping selections, concurrent clients or process restarts.
struct Request {
    plan: Plan,
    recipient: Value,
    key: String,
    fingerprint: String,
}
impl Request {
    fn load(s: &AppState, v: &Value) -> Result<Self> {
        let chapter = Chapter::load(
            s,
            field(v, "book", 64)?,
            field(v, "edition", 120)?,
            field(v, "chapter", 128)?,
        )?;
        let plan = Plan::build(chapter, v)?;
        let recipient = json!(tasks::upload_recipient(v.get("recipient"), s.ai_enabled)?);
        if !recipient.is_null() && recipient["mode"] != "byok" {
            return Err(denied());
        }
        let key = digest(
            json!([
                plan.book,
                plan.edition,
                plan.chapter,
                plan.revision,
                recipient["endpoint"],
                recipient["model"]
            ])
            .to_string(),
        );
        let fingerprint = digest(json!([plan, recipient]).to_string());
        Ok(Self {
            plan,
            recipient,
            key,
            fingerprint,
        })
    }
    fn batch(&self, v: &Value) -> Result<&[Pair]> {
        if v["digest"] != self.fingerprint || v["confirm"] != true || self.recipient.is_null() {
            return Err(stale());
        }
        let index = v["batch"].as_u64().ok_or_else(invalid)?;
        self.plan
            .batches
            .get(index as usize)
            .map(Vec::as_slice)
            .ok_or_else(invalid)
    }
}
// The report is produced for the complete actual provider request, not for
// an individual paragraph. Store that immutable scope with every row so a
// later overlapping plan cannot mistake it for its own (possibly smaller)
// batch. Suggestions remain paragraph-specific.
fn report_result(report: &Value, suggestion: Option<&Value>, claim: &str, report_ids: &[&str]) -> Value {
    json!({"report":report,"suggestion":suggestion,"batch":claim,"report_ids":report_ids})
}

fn read_report_result(data: &str, paragraph: &str) -> Result<Value> {
    let mut value: Value = serde_json::from_str(data).map_err(db_error)?;
    let result = value.as_object_mut().ok_or_else(|| db_error("invalid proof row"))?;
    let recorded = result.get("report_ids").and_then(Value::as_array).is_some_and(|ids| {
        let mut seen = BTreeSet::new();
        (1..=BATCH).contains(&ids.len())
            && ids.iter().all(|id| id.as_str().is_some_and(|id| !id.is_empty() && seen.insert(id)))
            && seen.contains(paragraph)
    });
    if !recorded {
        // Existing records may contain only an opaque report and a batch
        // claim. Never infer a per-row report from that; preserve the original
        // report and candidate and explicitly mark the scope as unrecorded.
        result.insert("report_ids".into(), Value::Null);
    }
    Ok(value)
}

impl AdminService<'_> {
    pub(super) fn proof_action(&self, action: &str, v: &Value) -> Result<Value> {
        if !self.admin {
            return Err(denied());
        }
        if action == "proof_index" {
            let ch = Chapter::load(
                self.state,
                field(v, "book", 64)?,
                field(v, "edition", 120)?,
                field(v, "chapter", 128)?,
            )?;
            let rows = candidates(&ch)?;
            // Keep the original ids API (non-empty source + translation)
            // and add explicit text/eligible IDs for range and count controls.
            let ids = rows
                .iter()
                .filter(|r| !matches!(r.availability, Availability::Missing))
                .map(|r| &r.pair.id)
                .collect::<Vec<_>>();
            let text_ids = rows.iter().map(|r| &r.pair.id).collect::<Vec<_>>();
            let eligible_ids = rows
                .iter()
                .filter(|r| matches!(r.availability, Availability::Eligible(_)))
                .map(|r| &r.pair.id)
                .collect::<Vec<_>>();
            return Ok(json!({"ids":ids,"text_ids":text_ids,"eligible_ids":eligible_ids,"revision":ch.hash}));
        }
        let r = Request::load(self.state, v)?;
        if action == "proof_plan" {
            let mut result = json!(r.plan);
            result["digest"] = json!(r.fingerprint);
            result["recipient"] = r.recipient;
            let mut stmt = self
                .db
                .prepare("SELECT started,data FROM proof_rows WHERE scope=? AND paragraph=?")
                .map_err(db_error)?;
            let mut completed = 0;
            let mut failures = 0;
            for row in result["batches"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .flat_map(|b| b.as_array_mut().unwrap())
            {
                let existing: Option<(u64, String)> = stmt
                    .query_row(params![r.key, row["id"].as_str()], |q| {
                        Ok((q.get(0)?, q.get(1)?))
                    })
                    .optional()
                    .map_err(db_error)?;
                let status = if let Some((at, data)) = existing {
                    if data.is_empty() {
                        if now() > at + 120 {
                            failures += 1;
                            "unknown"
                        } else {
                            "running"
                        }
                    } else if data == "failed" {
                        failures += 1;
                        "failed"
                    } else {
                        row["result"] = read_report_result(&data, row["id"].as_str().ok_or_else(invalid)?)?;
                        completed += 1;
                        "done"
                    }
                } else {
                    "unchecked"
                };
                row["status"] = json!(status);
            }
            result["completed"] = json!(completed);
            result["failed"] = json!(failures);
            return Ok(result);
        }
        let batch = r.batch(v)?;
        let claim = field(v, "claim", 64)?;
        let mut selected = vec![];
        for row in batch {
            if action == "proof_begin" {
                let n=self.db.execute("INSERT OR IGNORE INTO proof_rows(scope,paragraph,claim,started,data) VALUES(?,?,?,?,'')",params![r.key,row.id,claim,now()]).map_err(db_error)?;
                if n == 1 {
                    selected.push(row)
                }
            } else {
                let pending:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM proof_rows WHERE scope=? AND paragraph=? AND claim=? AND data='')",params![r.key,row.id,claim],|q|q.get(0)).map_err(db_error)?;
                if pending {
                    selected.push(row)
                }
            }
        }
        if selected.is_empty()
            || json!(selected.iter().map(|r| &r.id).collect::<Vec<_>>()) != v["ids"]
        {
            return Err(stale());
        }
        if action == "proof_begin" {
            if v["endpoint"] != r.recipient["endpoint"] || v["model"] != r.recipient["model"] {
                return Err(denied());
            }
            self.audit(claim, "admin", "proof_begin", 0, &r.fingerprint)?;
            return Ok(
                json!({"instruction":"精校本站公开书稿的现译。逐段比对原文，报告中指出风险类别、段号与依据；仅提出必要的完整译文建议。","context":{
                 "edition":r.plan.edition,
                 "originals":selected.iter().map(|p|json!({"id":p.id,"original":p.original})).collect::<Vec<_>>(),
                 "changes":selected.iter().map(|p|json!({"id":p.id,"text":p.text})).collect::<Vec<_>>()
                }}),
            );
        }
        // proofread already checked exact ID coverage, duplicate edits and response shape.
        let response = &v["response"];
        let edits = response["edits"].as_array();
        let valid = edits.is_some_and(|items| {
            items.iter().all(|edit| {
                let Some(row) = selected.iter().find(|p| edit["id"] == p.id) else {
                    return false;
                };
                let Some(text) = edit["text"].as_str() else {
                    return false;
                };
                text != row.text
                    && crate::chapter::extract_footnotes(&row.original)
                        == crate::chapter::extract_footnotes(text)
                    && crate::chapter::validate_single_edit(
                        &crate::chapter::BlockRow {
                            id: row.id.clone(),
                            kind: row.kind.clone(),
                            text: Some(row.original.clone()),
                            image: None,
                            level: None,
                        },
                        text,
                    )
                    .is_ok()
            })
        });
        let report_ids = selected.iter().map(|r| r.id.as_str()).collect::<Vec<_>>();
        for row in &selected {
            let data = if valid {
                let suggestion = edits
                    .unwrap()
                    .iter()
                    .find(|e| e["id"] == row.id)
                    .map(|e| &e["text"]);
                report_result(&response["report"], suggestion, claim, &report_ids).to_string()
            } else {
                "failed".into()
            };
            self.db
                .execute(
                    "UPDATE proof_rows SET data=? WHERE scope=? AND paragraph=? AND claim=?",
                    params![data, r.key, row.id, claim],
                )
                .map_err(db_error)?;
        }
        self.audit(
            claim,
            "byok",
            if valid { "proof_done" } else { "proof_failed" },
            0,
            &r.fingerprint,
        )?;
        Ok(json!({"ok":valid,"usage":response["usage"]}))
    }
}

pub(super) async fn run(s: Arc<AppState>, headers: HeaderMap, mut v: Value) -> Result<Value> {
    if !s.ai_enabled
        || headers.contains_key(header::AUTHORIZATION)
        || !routes::is_admin_req(&s, &headers)
    {
        return Err(denied());
    }
    let config = tasks::model_config(&v)?;
    let _permit = s
        .ai_inflight
        .try_acquire()
        .map_err(|_| ApiError::conflict("模型任务繁忙"))?;
    v["llm"] = Value::Null;
    v["claim"] = json!(secret());
    v["endpoint"] = json!(config.base_url);
    v["model"] = json!(config.model);
    let start = s.clone();
    let input = v.clone();
    let context = tokio::task::spawn_blocking(move || {
        execute(&start, true, String::new(), "proof_begin", &input)
    })
    .await
    .map_err(db_error)??;
    let result = crate::ai::proofread(&config, &context).await;
    if !routes::is_admin_req(&s, &headers) {
        return Err(denied());
    }
    v["response"] = result.unwrap_or(Value::Null);
    let end = s.clone();
    tokio::task::spawn_blocking(move || execute(&end, true, String::new(), "proof_finish", &v))
        .await
        .map_err(db_error)?
}
#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Chapter {
        let rows = (0..18)
            .map(|n| crate::chapter::BlockRow {
                id: format!("P{n:02}"),
                kind: "paragraph".into(),
                text: Some(format!("source {n}")),
                level: None,
                image: None,
            })
            .collect::<Vec<_>>();
        Chapter {
            hash: "frozen".into(),
            translated: rows.iter().map(|r| (r.id.clone(), "译文".into())).collect(),
            rows,
        }
    }
    #[test]
    fn history_preserves_actual_batch_scope_after_narrowing() {
        let report = json!("Only P01 has a terminology risk");
        let suggestion = json!("corrected");
        let ids = ["P01", "P02"];
        let first = report_result(&report, Some(&suggestion), "claim", &ids);
        let second = report_result(&report, None, "claim", &ids);
        let narrowed = read_report_result(&second.to_string(), "P02").unwrap();
        assert_eq!(narrowed["report_ids"], json!(ids));
        assert_eq!(narrowed["report"], report);
        assert!(narrowed["suggestion"].is_null());
        assert_eq!(narrowed["batch"], "claim");
        assert_eq!(read_report_result(&first.to_string(), "P01").unwrap()["suggestion"], suggestion);
    }
    #[test]
    fn legacy_or_invalid_report_scope_is_unknown_without_losing_candidate() {
        let legacy = json!({"report":"previous whole-batch report","suggestion":"candidate","batch":"old"});
        let loaded = read_report_result(&legacy.to_string(), "P02").unwrap();
        assert!(loaded["report_ids"].is_null());
        assert_eq!(loaded["report"], legacy["report"]);
        assert_eq!(loaded["suggestion"], legacy["suggestion"]);
        assert_eq!(loaded["batch"], legacy["batch"]);
        for bad_scope in [json!(["P01"]), json!(["P02","P02"]), json!([null]), json!([])] {
            let mut malformed = legacy.clone();
            malformed["report_ids"] = bad_scope;
            let loaded = read_report_result(&malformed.to_string(), "P02").unwrap();
            assert!(loaded["report_ids"].is_null());
            assert_eq!(loaded["suggestion"], "candidate");
        }
    }
    #[test]
    fn sample_is_stable_unique_and_ordered() {
        let mut v = json!({"book":"demo","chapter":"C001","edition":"V1","mode":"sample","seed":"abc","count":9});
        let ids = |p: Plan| {
            p.batches
                .into_iter()
                .flatten()
                .map(|r| r.id)
                .collect::<Vec<_>>()
        };
        let a = Plan::build(source(), &v).unwrap();
        assert_eq!(
            a.batches.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![6, 3]
        );
        let first = ids(a);
        assert!(first.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(first, ids(Plan::build(source(), &v).unwrap()));
        let mut ch = source();
        ch.hash = "new".into();
        assert_ne!(first, ids(Plan::build(ch, &v).unwrap()));
        v["count"] = json!(99);
        assert_eq!(ids(Plan::build(source(), &v).unwrap()).len(), 18);
    }
    #[test]
    fn sample_fills_eligible_quota_and_accounts_for_exclusions() {
        let mut ch = source();
        ch.translated.remove("P00");
        ch.translated.insert("P01".into(), "长".repeat(MAX_BYTES));
        // Deliberately use a seed for which the old algorithm's first rank
        // would select the oversized row, then request a one-row sample.
        let seed = (0..1000)
            .map(|n| format!("test-{n}"))
            .find(|seed| {
                (1..18).min_by_key(|n| {
                    digest(json!([seed, ch.hash, format!("P{n:02}")]).to_string())
                }) == Some(1)
            })
            .unwrap();
        let v = json!({"book":"demo","chapter":"C001","edition":"V1","mode":"sample","seed":seed,"count":1});
        let p = Plan::build(ch, &v).unwrap();
        assert_eq!((p.total, p.eligible, p.scope_total, p.scope_eligible), (18, 16, 18, 16));
        assert_eq!((p.requested, p.selected), (1, 1));
        assert_eq!(p.missing, ["P00"]);
        assert_eq!(p.oversize, ["P01"]);
        assert_eq!(p.excluded, ["P00", "P01"]);
        assert_eq!(p.batches.iter().map(Vec::len).sum::<usize>(), 1);
        let mut ch = source();
        ch.translated.remove("P00");
        ch.translated.insert("P01".into(), "长".repeat(MAX_BYTES));
        let mut v = v;
        v["count"] = json!(18);
        let p = Plan::build(ch, &v).unwrap();
        assert_eq!((p.requested, p.selected), (18, 16));
        let ids = p.batches.iter().flatten().map(|r| r.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids.first(), Some(&"P02"));
        assert_eq!(ids.last(), Some(&"P17"));
    }
    #[test]
    fn range_preserves_unavailable_endpoints_and_scope_counts() {
        let mut ch = source();
        ch.translated.remove("P00"); // excluded outside selected scope
        ch.translated.remove("P03"); // unavailable endpoint
        ch.translated.insert("P05".into(), "长".repeat(MAX_BYTES));
        ch.translated.insert("P06".into(), "长".repeat(MAX_BYTES)); // unavailable endpoint
        ch.translated.remove("P17"); // excluded outside selected scope
        let v = json!({"book":"demo","chapter":"C001","edition":"V1","mode":"range","first":"P03","last":"P06"});
        let p = Plan::build(ch, &v).unwrap();
        assert_eq!((p.total, p.eligible, p.scope_total, p.scope_eligible), (18, 13, 4, 1));
        assert_eq!((p.requested, p.selected), (4, 1));
        assert_eq!(p.missing, ["P03"]);
        assert_eq!(p.oversize, ["P05", "P06"]);
        assert_eq!(p.excluded, ["P03", "P05", "P06"]);
        assert_eq!(p.batches[0][0].id, "P04");
    }
    #[test]
    fn all_unavailable_range_is_reported_without_batch() {
        let mut ch = source();
        ch.translated.remove("P02");
        ch.translated.insert("P03".into(), "长".repeat(MAX_BYTES));
        let v = json!({"book":"demo","chapter":"C001","edition":"V1","mode":"range","first":"P02","last":"P03"});
        let p = Plan::build(ch, &v).unwrap();
        assert_eq!((p.scope_total, p.scope_eligible, p.requested, p.selected), (2, 0, 2, 0));
        assert!(p.batches.is_empty());
        assert_eq!(p.missing, ["P02"]);
        assert_eq!(p.oversize, ["P03"]);
    }
    #[test]
    fn ranges_reject_ambiguity_and_never_split() {
        let mut v = json!({"book":"demo","chapter":"C001","edition":"V1","mode":"range","first":"P03","last":"P06"});
        let mut ch = source();
        ch.translated.insert("P05".into(), "长".repeat(MAX_BYTES));
        let p = Plan::build(ch, &v).unwrap();
        assert_eq!(p.excluded, ["P05"]);
        assert_eq!(
            p.batches[0]
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["P03", "P04", "P06"]
        );
        let mut ch = source();
        ch.rows[4].id = "P03".into();
        assert!(Plan::build(ch, &v).is_err());
        v["first"] = json!("P07");
        assert!(Plan::build(source(), &v).is_err());
    }
}
