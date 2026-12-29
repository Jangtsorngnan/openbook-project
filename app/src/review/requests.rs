//! A public translation request has one active claimant. Only hashes of private receipts persist.
use super::*;

fn summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({"id":row.get::<_,String>(0)?, "title":row.get::<_,String>(1)?,
        "scope":row.get::<_,String>(2)?, "status":row.get::<_,String>(3)?,
        "version":row.get::<_,u64>(4)?}))
}

impl AdminService<'_> {
    pub(super) fn requests(&self, action:&str, v:&Value)->Result<Value>{
        let db=self.db;
        let select="SELECT id,title,scope,status,version FROM requests";
        let get=|id:&str|db.query_row(&format!("{select} WHERE id=?"),[id],summary).map_err(|_|denied());
        if action=="requests" {
            let mut q=db.prepare(&format!("{select} WHERE status!='closed' ORDER BY updated DESC,id LIMIT 200")).map_err(db_error)?;
            let mut items=q.query_map([],summary).map_err(db_error)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?;
            if self.admin {
                for item in &mut items {
                    if item["status"]=="submitted" {
                        let link:String=db.query_row("SELECT proposal FROM requests WHERE id=?",[item["id"].as_str()],|r|r.get(0)).map_err(db_error)?;
                        item["proposal"]=json!(link);
                    }
                }
            }
            return Ok(json!({"items":items}));
        }
        if action=="request_new" {
            let title=field(v,"title",240)?.trim();
            let scope=field(v,"scope",180)?.trim();
            let norm=|s:&str|s.split_whitespace().collect::<String>().to_lowercase();
            let key=digest(json!([norm(title),norm(scope)]).to_string());
            let prior=db.query_row("SELECT id FROM requests WHERE identity=? AND status!='closed'",[&key],|r|r.get::<_,String>(0)).optional().map_err(db_error)?;
            if let Some(id)=prior{return Ok(json!({"item":get(&id)?,"duplicate":true}));}
            let count:i64=db.query_row("SELECT count(*) FROM requests WHERE status!='closed'",[],|r|r.get(0)).map_err(db_error)?;
            if count>=200{return Err(ApiError::conflict("求书列表已满，请先处理现有请求"));}
            let id=secret()[..24].to_string();
            let receipt=format!("req_{}",secret());
            db.execute("INSERT INTO requests(id,title,scope,identity,owner,status,version,updated) VALUES(?,?,?,?,?,'open',1,?)",
                params![id,title,scope,key,digest(&receipt),now()]).map_err(db_error)?;
            return Ok(json!({"item":get(&id)?,"receipt":receipt}));
        }
        let token=digest(&self.token);
        if action=="request_status" {
            let (id,owner)=db.query_row("SELECT id,owner=? FROM requests WHERE owner=? OR claimant=?",
                params![token,token,token],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?))).map_err(|_|denied())?;
            return Ok(json!({"item":get(&id)?,"owner":owner}));
        }
        let id=field(v,"id",24)?;
        let item=get(id)?;
        if item["version"]!=v["version"]{return Err(ApiError::conflict("状态已变化，请刷新求书列表"));}
        let version=item["version"].as_u64().ok_or_else(||db_error(()))?;
        let status=item["status"].as_str().unwrap_or("");
        let mut receipt=None;
        let claimant:Option<String>=db.query_row("SELECT claimant FROM requests WHERE id=?",[id],|r|r.get(0)).map_err(db_error)?;
        let mine=claimant.as_deref()==Some(&token);
        let (next,holder)=match action {
            "request_claim" if status=="open"=>{
                let key=format!("req_{}",secret());let hash=digest(&key);receipt=Some(key);
                ("claimed",Some(hash))
            },
            "request_release" if (mine||self.admin)&&status=="claimed"=>("open",None),
            "request_submit" if mine&&status=="claimed"=>{
                let url=super::intake::source_url(field(v,"proposal",600)?)?;
                db.execute("UPDATE requests SET proposal=? WHERE id=?",params![url.as_str(),id]).map_err(db_error)?;
                ("submitted",claimant)
            },
            "request_close" if self.admin&&status!="closed"=>("closed",claimant),
            _=>return Err(denied()),
        };
        db.execute("UPDATE requests SET status=?,claimant=?,version=version+1,updated=? WHERE id=?",params![next,holder,now(),id]).map_err(db_error)?;
        self.audit(id,if self.admin{"admin"}else{"guest"},action,version+1,"")?;
        Ok(json!({"item":get(id)?,"receipt":receipt}))
    }
}
