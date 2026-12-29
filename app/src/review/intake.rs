//! Private inbox. Never fetch a supplied URL, extract an archive or write to a library.
use super::*;

pub(super) fn source_url(raw: &str) -> Result<reqwest::Url> {
    let invalid = || ApiError::bad_request("请填写不含账号、参数或令牌的 HTTP(S) 地址");
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none()
        || !url.username().is_empty() || url.password().is_some()
        || url.query().is_some() || url.fragment().is_some() {
        return Err(invalid());
    }
    Ok(url)
}

fn check_version(data: &Value) -> bool {
    let list = |key: &str| data[key].as_array().map(Vec::as_slice).unwrap_or_default();
    match data["format"].as_str() {
        Some("open-book-library/revisions/2") => {
            let count = list("changes").len() + list("images").len();
            (1..=10000).contains(&count) && list("changes").iter().all(|c|
                c["chapter"].is_string() && c["id"].is_string() && c["text"].is_string()
                && c["previous"].is_string())
                && list("images").iter().all(|i| i["chapter"].is_string() && i["id"].is_string())
        }
        Some("openbook-translation/1") => !list("chapters").is_empty()
            && list("chapters").iter().all(|c| c["code"].is_string()
                && c["translations"].as_object().is_some_and(|t| !t.is_empty() && t.values().all(Value::is_string))),
        _ => false,
    }
}

impl AdminService<'_> {
    fn receive(&self, v: &Value) -> Result<Value> {
        let kind = field(v,"kind",20)?;
        let title = field(v,"title",480)?.trim();
        let mut data = json!({});
        if let Some(url) = v.get("url") {
            data["url"] = json!(source_url(url.as_str().filter(|s|s.len()<=1200)
                .ok_or_else(||ApiError::bad_request("来源地址无效"))?)?.as_str());
        }
        if v.get("note").is_some() || kind=="feedback" {
            data["note"] = json!(field(v,"note",6000)?);
        }
        if kind!="feedback" {
            if v["rights"]!=true { return Err(ApiError::bad_request("请确认有权提交")); }
            data["rights"] = json!(true);
        }
        match kind {
            "feedback" => (),
            "source" if data["url"].is_string() => (),
            "revision" if check_version(&v["payload"]) => data["payload"]=v["payload"].clone(),
            "book" => {
                let raw = crate::contributions::base64(field(v,"file",14*1024*1024)?)
                    .filter(|b| b.len()<=10*1024*1024)
                    .ok_or_else(||ApiError::bad_request("书籍包无效或超过 10 MB"))?;
                data["ext"]=if raw.starts_with(b"PK\x03\x04") { json!("zip") }
                else if serde_json::from_slice::<Value>(&raw).is_ok_and(|x|x.is_object()) { json!("json") }
                else {return Err(ApiError::bad_request("请选择 ZIP 或 JSON 书籍包"));};
                data["file"]=v["file"].clone();
            }
            _ => return Err(ApiError::bad_request("请检查投稿类型、来源或版本内容")),
        }
        let payload=data.to_string();
        let (n,size):(usize,usize)=self.db.query_row("SELECT count(*),coalesce(sum(size),0) FROM intake",[],
            |r|Ok((r.get(0)?,r.get(1)?))).map_err(db_error)?;
        if n>=2000 || size+payload.len()>128*1024*1024 {
            return Err(ApiError::conflict("收件箱已满，请联系维护者或向来源仓库投稿"));
        }
        let id=secret()[..24].to_string();
        let receipt=format!("in_{}",secret());
        self.db.execute("INSERT INTO intake(id,receipt,kind,title,status,updated,payload,size) VALUES(?,?,?,?,'pending',?,?,?)",
            params![id,digest(&receipt),kind,title,now(),payload,payload.len()]).map_err(db_error)?;
        self.audit(&id,"guest","intake_submit",1,&digest(&payload))?;
        Ok(json!({"id":id,"receipt":receipt,"status":"pending"}))
    }

    pub(super) fn intake(&self, action:&str, v:&Value)->Result<Value>{
        let db=self.db;
        if action=="intake_submit" {
            db.execute("DELETE FROM intake WHERE status!='pending' AND updated<?",[now().saturating_sub(90*DAY)]).map_err(db_error)?;
            return self.receive(v);
        }
        if action=="intake_status" || action=="intake_withdraw" {
            let key=digest(&self.token);
            let id:String=db.query_row("SELECT id FROM intake WHERE receipt=?",[key],|r|r.get(0)).map_err(|_|denied())?;
            if action=="intake_withdraw" {
                if db.execute("UPDATE intake SET status='withdrawn',updated=?,payload='{}',size=0 WHERE id=? AND status='pending'",
                    params![now(),id]).map_err(db_error)?!=1 {return Err(stale());}
                self.audit(&id,"guest",action,2,"")?;
            }
            return db.query_row("SELECT title,status,reply FROM intake WHERE id=?",[id],|r|
                Ok(json!({"title":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,"reply":r.get::<_,String>(2)?}))).map_err(db_error);
        }
        if !self.admin {return Err(denied());}
        if action=="intake_list" {
            let mut q=db.prepare("SELECT id,kind,title,status,updated,size FROM intake WHERE (status!='pending')=? ORDER BY updated DESC,id").map_err(db_error)?;
            let items=q.query_map([v["history"]==true],|r|Ok(json!({"id":r.get::<_,String>(0)?,
                "kind":r.get::<_,String>(1)?,"title":r.get::<_,String>(2)?,"status":r.get::<_,String>(3)?,
                "updated":r.get::<_,u64>(4)?,"size":r.get::<_,usize>(5)?}))).map_err(db_error)?
                .collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?;
            return Ok(json!({"items":items}));
        }
        let id=field(v,"id",24)?;
        if action=="intake_detail" {
            let (raw,status,reply):(String,String,String)=db.query_row("SELECT payload,status,reply FROM intake WHERE id=?",[id],
                |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_|denied())?;
            let data:Value=serde_json::from_str(&raw).map_err(db_error)?;
            return Ok(json!({"data":data,"status":status,"reply":reply}));
        }
        if action!="intake_decide" || v["confirm"]!=true {return Err(denied());}
        let next=field(v,"status",20)?;
        if !matches!(next,"handled"|"declined"|"revise") {return Err(denied());}
        let reply=field(v,"reply",3000)?;
        if db.execute("UPDATE intake SET status=?,reply=?,updated=?,payload='{}',size=0 WHERE id=? AND status='pending'",
            params![next,reply,now(),id]).map_err(db_error)?!=1 {return Err(stale());}
        self.audit(id,"admin",next,2,&digest(reply))?;
        Ok(json!({"status":next}))
    }
}
