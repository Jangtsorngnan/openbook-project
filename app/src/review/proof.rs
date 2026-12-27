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
    id: String,
    original: String,
    text: String,
}

#[derive(Serialize, Deserialize)]
struct Plan {
    book: String,
    edition: String,
    chapter: String,
    revision: String,
    mode: String,
    seed: Option<String>,
    total: usize,
    excluded: Vec<String>,
    batches: Vec<Vec<Pair>>,
}
impl Plan {
    fn build(ch: Chapter, v: &Value) -> Result<Self> {
        let book = field(v, "book", 64)?.to_owned();
        let edition = field(v, "edition", 120)?.to_owned();
        let chapter = field(v, "chapter", 128)?.to_owned();
        let mode = field(v, "mode", 12)?.to_owned();
        let mut seen = BTreeSet::new();
        let mut excluded = Vec::new();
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
            if original.trim().is_empty() || text.trim().is_empty() {
                excluded.push(row.id.clone());
                continue;
            }
            rows.push(Pair {
                id: row.id.clone(),
                original: original.into(),
                text: text.into(),
            });
        }
        let total = rows.len();
        let seed = match mode.as_str() {
            "sample" => {
                let seed = field(v, "seed", 128)?;
                let count = v["count"]
                    .as_u64()
                    .filter(|n| (1..=MAX_ROWS as u64).contains(n))
                    .ok_or_else(invalid)? as usize;
                // JSON array encoding makes variable-length keys unambiguous across clients.
                let mut indices: Vec<_> = (0..total).collect();
                indices.sort_by_cached_key(|&i| {
                    digest(json!([seed, ch.hash, rows[i].id]).to_string())
                });
                indices.truncate(count);
                indices.sort_unstable();
                rows = indices.into_iter().map(|i| rows[i].clone()).collect();
                Some(seed.to_owned())
            }
            "range" => {
                let index =
                    |key: &str| rows.iter().position(|r| v[key] == r.id).ok_or_else(invalid);
                let (first, last) = (index("first")?, index("last")?);
                if first > last || last - first >= MAX_ROWS {
                    return Err(invalid());
                }
                rows = rows.drain(first..=last).collect();
                None
            }
            _ => return Err(invalid()),
        };
        let mut batches: Vec<Vec<Pair>> = vec![];
        let mut used = 0;
        for row in rows {
            let bytes = serde_json::to_vec(&row).map_err(db_error)?.len() + row.id.len() + 64;
            if bytes > MAX_BYTES {
                excluded.push(row.id);
                continue;
            }
            if batches
                .last()
                .is_none_or(|b| b.len() >= BATCH || used + bytes > MAX_BYTES)
            {
                batches.push(vec![]);
                used = 0;
            }
            used += bytes;
            batches.last_mut().unwrap().push(row);
        }
        Ok(Self {
            book,
            edition,
            chapter,
            revision: ch.hash,
            mode,
            seed,
            total,
            excluded,
            batches,
        })
    }
}
impl AdminService<'_> {
    pub(super) fn proof_plan(&self, v: &Value) -> Result<Value> {
        if !self.admin {
            return Err(denied());
        }
        let ch = Chapter::load(
            self.state,
            field(v, "book", 64)?,
            field(v, "edition", 120)?,
            field(v, "chapter", 128)?,
        )?;
        let plan = Plan::build(ch, v)?;
        Ok(json!(plan))
    }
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
