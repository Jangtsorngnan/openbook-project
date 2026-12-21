"""开放书库。单进程服务，程序与书稿分开存放。"""
import hashlib
import hmac
import json
import os
import re
import secrets
import shutil
import tempfile
import threading
import time
from collections import deque
from pathlib import Path

from fastapi import FastAPI, HTTPException, Request, Response
from fastapi.responses import FileResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel, Field

from core.chapter import validate_chapter
from core.discovery import public_discovery, reader_metadata
from core.policy import allowed

ROOT = Path(__file__).resolve().parent
DATA = Path(os.getenv("OBL_DATA", ROOT / "data")).resolve()
BOOKS = DATA / "books"
ACCOUNT = DATA / "account.json"

# 可选：直接把「书库」这类旧书稿目录当书库，不导入副本。
LEGACY_BOOKS = os.getenv("OBL_BOOKS_DIR", "").strip()
DIRECT = bool(LEGACY_BOOKS)
if DIRECT:
    BOOKS = Path(LEGACY_BOOKS).resolve()
    if not BOOKS.is_dir():
        raise SystemExit("OBL_BOOKS_DIR 不是有效目录：" + str(BOOKS))

LOCK = threading.RLock()
SESSIONS = {}
ATTEMPTS = deque()
COOKIE = "obl_session"
app = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)
app.mount("/web", StaticFiles(directory=ROOT / "web"), name="web")


def load(p):
    return json.loads(p.read_text("utf-8-sig"))


def save(p, value):
    p.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile("w", encoding="utf8", dir=p.parent, delete=False) as f:
        json.dump(value, f, indent=2, ensure_ascii=False)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, p)


# 站内副本与本机工作稿共用同一个阅读器。显式 OBL_BOOKS_DIR 仍可独立部署。
WORKSPACE = None
_LEGACY_CACHE = {}
_LEGACY_KINDS = {"heading","paragraph","quote","list","table","caption","note","figure","gap"}
_LEGACY_RESERVED = {"原文","资源","参考","源文件","对照","工作","术语库","备份","索引","清洗","交付"}
_IMAGES = {}
_PICTURES = {".png",".jpg",".jpeg",".webp",".gif"}


def local_request(req):
    return (WORKSPACE is not None and not DIRECT and req.client
            and req.client.host in {"127.0.0.1", "::1"}
            and req.url.hostname in {"127.0.0.1","localhost","::1"}
            and req.headers.get("sec-fetch-site") in (None,"none","same-origin")
            and not any(h in req.headers for h in ("forwarded","x-forwarded-for","x-forwarded-host")))


def direct_folders():
    root = BOOKS if DIRECT else WORKSPACE
    if root is None or not root.is_dir():
        return
    for path in sorted(root.iterdir()):
        if root==ROOT and path.name in {"demo","data","web","core"}:
            continue
        if path.name.startswith((".", "_")) or not path.is_dir() or (path/"SKILL.md").is_file():
            continue
        src = path/"数据/原文"
        if src.is_dir() and src.resolve() == src.absolute():
            yield path


def direct_id(folder):
    saved=project_info(folder).get("reader_id")
    if isinstance(saved,str) and re.fullmatch(r"b[a-f0-9]{12}",saved):
        return saved
    return "b" + hashlib.sha1(folder.name.encode("utf-8")).hexdigest()[:12]


def cover_file(folder):
    for ext in (".jpg",".png",".webp",".jpeg",".svg"):
        path = folder/"数据/资源"/("封面"+ext)
        if path.is_file() and path.resolve()==path.absolute():
            return path


def _legacy_blocks(value):
    return value.get("blocks",[]) if isinstance(value,dict) else value


def _legacy_rows(value,folder):
    rows=[]
    for block in _legacy_blocks(value):
        if not isinstance(block,dict) or not isinstance(block.get("id"),str):
            continue
        row={k:block[k] for k in ("id","kind","text","level") if k in block}
        if row.get("kind") not in _LEGACY_KINDS:
            row["kind"]="paragraph" if isinstance(row.get("text"),str) else "gap"
        if row["kind"]=="figure":
            asset=block.get("asset") or block.get("file")
            if asset:
                path=(folder/str(asset)).resolve()
                if path.is_relative_to(folder/"数据/资源") and path.suffix.lower() in _PICTURES and path.is_file():
                    name=hashlib.sha256(str(path).encode()).hexdigest()[:32]+path.suffix.lower()
                    _IMAGES[folder,name]=path
                    row["image"]=name
            row.setdefault("text","")
        rows.append(row)
    return rows


def chapter_paths(folder):
    return sorted(f for f in (folder/"数据/原文").glob("*.json")
                  if re.fullmatch(r"[\w-]+",f.stem) and not f.is_symlink())


def project_info(folder):
    path=folder/"数据/项目.json"
    if path.is_file() and not path.is_symlink():
        try:
            value=load(path)
            if isinstance(value,dict):
                return value
        except (ValueError,OSError):
            pass
    return {}


def summary(folder, edition=None):
    files=chapter_paths(folder)
    if not files:
        return None
    data=folder/"数据"
    stems={f.stem for f in files}
    ranks={}
    for path in data.iterdir():
        name=path.name
        if name in _LEGACY_RESERVED or name.startswith((".","_")) or not path.is_dir() or path.resolve()!=path:
            continue
        count=sum(1 for f in path.glob("*.json") if f.stem in stems and not f.is_symlink())
        if count:
            n=re.fullmatch(r"V(\d+)",name)
            ranks[name]=(int(n[1]) if n else -1,count,name)
    if not ranks:
        if DIRECT:
            return None
        ranks["V1"]=(1,0,"V1")
    info=project_info(folder)
    if edition and edition not in ranks:
        raise HTTPException(400,"此译本不存在")
    default=info.get("edition")
    selected=edition or (default if isinstance(default,str) and default in ranks else max(ranks,key=ranks.get))
    key=direct_id(folder)
    return dict(id=key,title=str(info.get("title") or folder.name),author=str(info.get("author") or ""),
                edition=selected,editions=sorted(ranks,key=ranks.get,reverse=True),local=not DIRECT,
                public=DIRECT,start=info.get("start") if isinstance(info.get("start"),str) and info["start"] in stems else files[0].stem,
                color=int(key[1:],16)%4,count=len(files),cover=bool(cover_file(folder)),
                **public_discovery(info))


def version_chain(data,edition):
    yield edition
    m=re.fullmatch(r"V(\d+)",edition)
    if m and int(m[1])>1 and not (data/"参考/版本继承"/(edition+".json")).is_file():
        older=[p.name for p in data.iterdir() if re.fullmatch(r"V\d+",p.name)
               and int(p.name[1:])<int(m[1]) and p.is_dir() and p.resolve()==p]
        yield from sorted(older,key=lambda x:int(x[1:]),reverse=True)


def edition_text(data,edition,filename,cache=None):
    cache={} if cache is None else cache
    merged={}
    for name in version_chain(data,edition):
        path=data/name/filename
        if path not in cache:
            value=load(path) if path.is_file() and path.resolve()==path else {}
            if not isinstance(value,dict) or any(not isinstance(v,str) for v in value.values()):
                raise ValueError(f"{name}/{filename}：译文必须是段号到字符串的映射")
            cache[path]=value
        for bid,value in cache[path].items():
            if bid not in merged or not merged[bid].strip():
                merged[bid]=value
    return merged


def chapter_title(blocks, tr):
    headings = [b for b in blocks if b.get("kind") == "heading" and b.get("text")]
    if not headings:
        return None
    def label(b):
        return tr.get(b["id"]) or b["text"]
    # A part marker and subtitle can precede the actual chapter heading.
    if len(headings) >= 3:
        marker, part, chapter = headings[:3]
        if (re.fullmatch(r"[IVXLC]+", marker["text"].strip())
                and str(part.get("level")) == "2" and str(chapter.get("level", 1)) == "1"
                and re.match(r"^\d+\s+", chapter["text"].strip())):
            return label(chapter)
    return label(headings[0])


def legacy_meta(folder, edition=None):
    info=summary(folder,edition)
    if not info:
        raise HTTPException(404)
    files=chapter_paths(folder)
    base=folder/"数据"/info["edition"]
    chain=list(version_chain(folder/"数据",info["edition"]))
    toc=[]
    for f in files:
        target=base/f.name
        if target.is_symlink():
            raise HTTPException(404)
        stamp=(f.stat().st_mtime_ns,tuple((v,p.stat().st_mtime_ns if p.is_file() else None)
                                         for v in chain for p in [folder/"数据"/v/f.name]))
        cached=_LEGACY_CACHE.get(target)
        if not cached or cached[0]!=stamp:
            try:
                src=load(f)
                tr=edition_text(folder/"数据",info["edition"],f.name)
                title=chapter_title(_legacy_blocks(src), tr)
                extra=src if isinstance(src,dict) else {}
                item={"id":f.stem,"title":str(title or extra.get("title") or f.stem)[:110],"order":extra.get("order")}
                _LEGACY_CACHE[target]=(stamp,item)
            except (ValueError,TypeError,KeyError,OSError,AttributeError):
                item={"id":f.stem,"title":f.stem,"order":None}
        else:
            item=cached[1]
        toc.append(item)
    if all(type(x["order"]) is int for x in toc) and len(set(x["order"] for x in toc))==len(toc):
        toc.sort(key=lambda x:x["order"])
        if not project_info(folder).get("start"):
            info["start"]=toc[0]["id"]
    return dict(info,toc=toc)


def password_hash(password, salt):
    return hashlib.scrypt(password.encode(), salt=bytes.fromhex(salt), n=2**15,
                          r=8, p=3, maxmem=80*1024*1024).hex()


def set_password(password):
    if not 12 <= len(password) <= 200:
        raise ValueError("密码长度需为 12 到 200 个字符")
    salt = secrets.token_hex(16)
    save(ACCOUNT, {"salt": salt, "hash": password_hash(password, salt)})


def is_admin(req):
    token = req.cookies.get(COOKIE)
    session = SESSIONS.get(token)
    return bool(session and session[0] > time.time() and ACCOUNT.exists()
                and session[1] == load(ACCOUNT)["salt"])


def check(req, action, book):
    role = "admin" if is_admin(req) else "guest"
    if not allowed(role, action, book["id"], book["edition"], book["public"], ()):
        raise HTTPException(404 if action == "read" else 403, "未找到书籍" if action == "read" else "请先登录管理员")


def resolve(req, key, action="read"):
    if DIRECT or (local_request(req) and re.fullmatch(r"b[a-f0-9]{12}",key)):
        folder=next((f for f in direct_folders() if direct_id(f)==key),None)
        if folder:
            if not DIRECT and action!="read":
                raise HTTPException(403,"本机稿只在浏览器保存修改")
            book=legacy_meta(folder,req.query_params.get("edition"))
            if DIRECT:
                check(req,action,book)
            return folder,book
        if DIRECT:
            raise HTTPException(404)

    if not re.fullmatch(r"[a-z0-9-]{1,64}", key):
        raise HTTPException(404)
    folder = BOOKS / key
    if not (folder / "book.json").is_file() or folder.resolve().parent != BOOKS.resolve():
        raise HTTPException(404)
    book = load(folder / "book.json")
    check(req, action, book)
    return folder, book


@app.middleware("http")
async def guard(req, call_next):
    if req.method not in ("GET", "HEAD"):
        if req.headers.get("x-obl") != "1" or req.headers.get("sec-fetch-site") == "cross-site":
            return Response(status_code=403)
        if int(req.headers.get("content-length", "0")) > 512*1024:
            return Response(status_code=413)
    resp = await call_next(req)
    resp.headers["Cache-Control"] = "no-store"
    resp.headers["X-Content-Type-Options"] = "nosniff"
    resp.headers["Referrer-Policy"] = "no-referrer"
    resp.headers.setdefault("Content-Security-Policy", "default-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'")
    return resp


@app.get("/")
def home():
    return FileResponse(ROOT / "web/index.html")


@app.get("/offline-worker.js", include_in_schema=False)
def offline_worker():
    return FileResponse(ROOT / "web/offline-worker.js", media_type="text/javascript")


class Login(BaseModel):
    password: str = Field(max_length=200)


@app.post("/api/login")
def login(req: Request, body: Login, response: Response):
    with LOCK:
        if not ACCOUNT.exists():
            raise HTTPException(403, "请先在服务器设置管理员密码")
        now = time.time()
        while ATTEMPTS and ATTEMPTS[0] < now - 60:
            ATTEMPTS.popleft()
        if len(ATTEMPTS) >= 8:
            raise HTTPException(429, "请稍后再试")
        account = load(ACCOUNT)
        if not hmac.compare_digest(password_hash(body.password, account["salt"]), account["hash"]):
            ATTEMPTS.append(now)
            raise HTTPException(401, "密码不正确")
        token = secrets.token_urlsafe(32)
        for old, (expiry, _) in list(SESSIONS.items()):
            if expiry <= now:
                SESSIONS.pop(old, None)
        SESSIONS[token] = now + 12*3600, account["salt"]
        response.set_cookie(COOKIE, token, httponly=True, secure=req.url.scheme == "https",
                            samesite="strict", max_age=12*3600)
    return {"ok": True}


@app.post("/api/logout")
def logout(req: Request, response: Response):
    SESSIONS.pop(req.cookies.get(COOKIE), None)
    response.delete_cookie(COOKIE)
    return {"ok": True}


@app.get("/api/books")
def books(req: Request):
    admin = is_admin(req)
    items = []
    if DIRECT or local_request(req):
        for folder in direct_folders():
            try:
                item=summary(folder)
            except (OSError,ValueError,TypeError):
                continue
            if item:
                items.append(item)
        if DIRECT:
            return {"admin":admin,"books":items}

    for path in sorted(BOOKS.glob("*/book.json")):
        if path.parent.name.startswith(".") or path.parent.is_symlink():
            continue
        try:
            book = load(path)
            if not isinstance(book, dict) or (not admin and book.get("public") is not True):
                continue
            summary_fields = {k:book[k] for k in ("id","title","author","edition","public","start","color","count")}
            items.append(dict(summary_fields, cover=bool(cover_file(path.parent)), **public_discovery(book)))
        except (OSError, ValueError, KeyError):
            continue
    return {"admin": admin, "books": items}


@app.get("/api/book/{key}")
def book(key: str, req: Request):
    return reader_metadata(resolve(req, key)[1])


def chapter_files(folder, meta, cid):
    if cid not in [row["id"] for row in meta["toc"]] or not re.fullmatch(r"[\w-]+", cid):
        raise HTTPException(404)
    if DIRECT or meta.get("local"):
        src = folder / "数据" / "原文" / (cid + ".json")
        dst = folder / "数据" / meta["edition"] / (cid + ".json")
        if not src.is_file() or src.is_symlink() or dst.is_symlink():
            raise HTTPException(404)
        return _legacy_rows(load(src),folder), dst, load(dst) if dst.is_file() else {}

    src = folder / "数据" / "原文" / (cid+".json")
    dst = folder / "数据" / meta["edition"] / (cid+".json")
    return load(src), dst, load(dst) if dst.exists() else {}


@app.get("/api/book/{key}/chapter/{cid}")
def chapter(key: str, cid: str, req: Request):
    folder, meta = resolve(req, key)
    rows, _, tr = chapter_files(folder, meta, cid)
    if meta.get("local"):
        cache={folder/"数据"/meta["edition"]/(cid+".json"):tr}
        versions={}
        for name in meta["editions"]:
            versions[name]=edition_text(folder/"数据",name,cid+".json",cache)
        tr=versions[meta["edition"]]
        return [dict(row,translated=tr.get(row["id"],""),
                     versions={v:m[row["id"]] for v,m in versions.items() if row["id"] in m}) for row in rows]
    return [dict(row, translated=tr.get(row["id"], "")) for row in rows]


@app.get("/api/book/{key}/cover")
def cover(key:str,req:Request):
    folder,_=resolve(req,key)
    file=cover_file(folder)
    if not file:
        raise HTTPException(404)
    return FileResponse(file,headers={"Content-Security-Policy":"sandbox; default-src 'none'; style-src 'unsafe-inline'"})


@app.get("/api/book/{key}/image/{name}")
def image(key: str, name: str, req: Request):
    folder,meta=resolve(req,key)
    if DIRECT or meta.get("local"):
        file=_IMAGES.get((folder,name))
        if not file or not file.is_file() or file.resolve()!=file:
            raise HTTPException(404)
        return FileResponse(file)
    if not re.fullmatch(r"[a-f0-9]{32}\.(?:png|jpe?g|webp|gif)", name):
        raise HTTPException(404)
    file = folder / "数据/资源" / name
    if not file.is_file():
        raise HTTPException(404)
    return FileResponse(file)


@app.get("/api/offline/book/{key}")
def offline_manifest(key: str, req: Request):
    from core.offline import book_manifest

    if DIRECT:
        raise HTTPException(404)
    with LOCK:
        folder, meta = resolve(req, key)
        if meta.get("public") is not True or meta.get("local") or meta.get("id") != key:
            raise HTTPException(404)
        return book_manifest(folder, meta, chapter_files, cover_file)


class Publication(BaseModel):
    public: bool


@app.put("/api/book/{key}")
def visibility(key: str, body: Publication, req: Request):
    with LOCK:
        folder, meta = resolve(req, key, "publish")
        meta["public"] = body.public
        if not DIRECT:
            save(folder/"book.json", meta)
        return reader_metadata(meta)


class Edit(BaseModel):
    id: str
    previous: str
    text: str = Field(max_length=100000)


@app.patch("/api/book/{key}/chapter/{cid}")
def edit(key: str, cid: str, body: Edit, req: Request):
    with LOCK:
        folder, meta = resolve(req, key, "edit")
        rows, path, tr = chapter_files(folder, meta, cid)
        row = next((b for b in rows if b["id"] == body.id), None)
        if not row or row["kind"] in ("figure","gap"):
            raise HTTPException(400, "段落不可编辑")
        if tr.get(body.id,"") != body.previous:
            raise HTTPException(409, "此段已有更新，请保留输入并刷新对照")
        errors = validate_chapter([row], {body.id:body.text})
        if errors:
            raise HTTPException(400, errors[0])
        tr[body.id] = body.text
        save(path, tr)
    return {"ok":True}


class ContributionSelection(BaseModel):
    edition: str = Field(min_length=1, max_length=120)
    selected: list[Edit] = Field(min_length=1, max_length=50)


class ContributionUndo(BaseModel):
    edition: str = Field(min_length=1, max_length=120)
    transaction: str = Field(pattern=r"^[a-f0-9]{32}$")


def contribution_chapter(req, key, cid, edition):
    folder, meta = resolve(req, key, "edit")
    if DIRECT or meta.get("local"):
        raise HTTPException(403, "只允许在站内副本合入")
    if meta["edition"] != edition:
        raise HTTPException(409, "站内底本已变化，请重新预检")
    rows, path, translated = chapter_files(folder, meta, cid)
    if path.resolve() != path:
        raise HTTPException(409, "站内译文路径异常")
    return rows, path, translated


@app.patch("/api/book/{key}/chapter/{cid}/contributions")
def apply_contribution(key: str, cid: str, body: ContributionSelection, req: Request):
    from core.contribution_apply import ReviewError, plan, revision
    with LOCK:
        rows, path, translated = contribution_chapter(req, key, cid, body.edition)
        try:
            after = plan(rows, translated, [item.model_dump() for item in body.selected])
        except ReviewError as exc:
            raise HTTPException(409 if exc.stale else 400, str(exc)) from exc
        handle = secrets.token_hex(16)
        # 先保存撤销所需的真实旧稿，再一次替换单章译文；不动原文、插图或公开状态。
        save(DATA/"contribution-undo"/(handle+".json"), {
            "book":key, "chapter":cid, "edition":body.edition,
            "after":revision(after), "previous":translated, "hadFile":path.is_file(),
        })
        save(path, after)
    return {"ok":True,"transaction":handle}


@app.patch("/api/book/{key}/chapter/{cid}/contributions/undo")
def undo_contribution(key: str, cid: str, body: ContributionUndo, req: Request):
    from core.contribution_apply import revision
    with LOCK:
        _, path, translated = contribution_chapter(req, key, cid, body.edition)
        journal = DATA/"contribution-undo"/(body.transaction+".json")
        if not journal.is_file() or journal.is_symlink():
            raise HTTPException(404, "找不到撤销记录")
        undo = load(journal)
        if (undo["book"],undo["chapter"],undo["edition"]) != (key,cid,body.edition):
            raise HTTPException(404, "撤销记录不属于本章")
        if revision(translated) != undo["after"]:
            raise HTTPException(409, "本章在合入后又有修改，不能自动撤销")
        if undo["hadFile"]:
            save(path, undo["previous"])
        else:
            path.unlink()
        # 译文已恢复。即使此处清理失败，旧章已不再满足事务的回滚前置条件。
        try:
            journal.unlink()
        except OSError:
            pass
    return {"ok":True}


def import_book(source, key, title, author, edition, start="", color=0, public=False,
                *, dry_run=False, work_id=None, expected_chapters=()):
    """校验单本书及一个版次；仅完整副本可进入站内书库。"""
    if DIRECT:
        raise ValueError("直读模式只读，不能导入站内副本")
    if not re.fullmatch(r"[a-z0-9-]{1,64}", key) or not re.fullmatch(r"[\w-]+", edition) or edition in _LEGACY_RESERVED:
        raise ValueError("无效书号或译本名")
    source = source.resolve()
    src = source / "数据"
    original = src/"原文"
    edition_dir = src/edition
    if not edition_dir.is_dir() or edition_dir.resolve()!=edition_dir or not any(edition_dir.glob("*.json")):
        raise ValueError("找不到指定译本")
    files = sorted(original.glob("*.json"))
    if not files or not original.is_dir() or original.resolve()!=original:
        raise ValueError("没有原文章节")
    names = {f.stem for f in files}
    missing_chapters = (set(expected_chapters) | {p.stem for p in edition_dir.glob("*.json")}) - names
    if missing_chapters:
        raise ValueError("缺少原文章节：" + "、".join(sorted(missing_chapters)))
    final = BOOKS / key
    if not dry_run and not work_id and final.exists():
        raise ValueError("书号已存在，请换用新的书号")
    if not dry_run:
        BOOKS.mkdir(exist_ok=True, parents=True)
    toc, warnings, seen = [], [], set()
    with tempfile.TemporaryDirectory(dir=None if dry_run else DATA) as tmp:
        folder = Path(tmp)/key
        image_dir = folder/"数据/资源"
        cover_path = cover_file(source)
        if cover_path:
            image_dir.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(cover_path,image_dir/cover_path.name)
        for f in files:
            if not re.fullmatch(r"[\w-]+",f.stem) or f.is_symlink():
                raise ValueError("无效章节文件名或链接：" + f.name)
            x = load(f)
            tr = edition_text(src,edition,f.name)
            footnotes = []
            errors = validate_chapter(x,tr,footnote_warnings=footnotes)
            if errors:
                raise ValueError(f"{f.stem}：{errors[0]}")
            warnings.extend(f"{f.stem}：{note}" for note in footnotes)
            blocks = x if isinstance(x,list) else x["blocks"]
            if not blocks:
                raise ValueError(f"{f.stem}：没有原文段落")
            cleaned = []
            missing = 0
            for b in blocks:
                bid = b["id"]
                if bid in seen:
                    raise ValueError(f"{f.stem}：书内段号 {bid} 重复")
                seen.add(bid)
                row = {k:b[k] for k in ("id","kind","text","level") if k in b}
                if b["kind"] == "figure":
                    raw_asset = b.get("asset") or b.get("file")
                    asset = (source/raw_asset).resolve() if isinstance(raw_asset,str) and raw_asset else None
                    resource_root = src/"资源"
                    if (asset and resource_root.resolve()==resource_root
                            and asset.is_relative_to(resource_root) and asset.suffix.lower() in _PICTURES
                            and asset.is_file()):
                        with asset.open("rb") as handle:
                            name = hashlib.file_digest(handle,"sha256").hexdigest()[:32]+asset.suffix.lower()
                        image_dir.mkdir(exist_ok=True,parents=True)
                        if not (image_dir/name).is_file():
                            shutil.copyfile(asset,image_dir/name)
                        row["image"] = name
                    else:
                        warnings.append(f"{f.stem} · {bid}：缺失或不支持的插图")
                elif b["kind"] != "gap" and not tr.get(bid,"").strip():
                    missing += 1
                cleaned.append(row)
            if missing:
                warnings.append(f"{f.stem}：{missing} 段缺译，阅读时显示原文")
            label = chapter_title(blocks,tr) or (x.get("title") if isinstance(x,dict) else None)
            label = label if isinstance(label,str) and label else ("卷首" if not toc else f.stem)
            toc.append({"id":f.stem,"title":label[:110],"order":x.get("order") if isinstance(x,dict) else None})
            save(folder/"数据/原文"/f.name,cleaned)
            save(folder/"数据"/edition/f.name,tr)
        if all(type(row["order"]) is int for row in toc):
            toc.sort(key=lambda row:row["order"])
        if start and start not in {t["id"] for t in toc}:
            raise ValueError("起始章不存在")
        start = start or toc[0]["id"]
        preview = next(row for row in toc if row["id"]==start)
        first_rows = load(folder/"数据/原文"/(start+".json"))
        first_translation = load(folder/"数据"/edition/(start+".json"))
        excerpt = [
            dict(id=b["id"], original=b["text"][:150], translation=first_translation.get(b["id"],"")[:150])
            for b in first_rows if isinstance(b.get("text"),str) and b["text"]
        ][:3]
        report = dict(id=key,title=title,author=author,edition=edition,count=len(toc),
                      cover=cover_path.relative_to(source).as_posix() if cover_path else None,
                      first_chapter=dict(id=start,title=preview["title"],excerpt=excerpt),
                      warnings=warnings,status="validated" if dry_run else "imported")
        discovery = public_discovery(project_info(source))
        report.update(discovery)
        meta = dict(id=key,title=title,author=author,edition=edition,public=public,
                    start=start,color=color%4,count=len(toc),toc=toc,**discovery)
        if work_id:
            file_hashes = {}
            for file in sorted(folder.rglob("*")):
                if file.is_file():
                    with file.open("rb") as handle:
                        file_hashes[file.relative_to(folder).as_posix()]=hashlib.file_digest(handle,"sha256").hexdigest()
            fingerprint_input = [title,author,edition,start,toc,file_hashes]
            if discovery:
                fingerprint_input.append(discovery)
            fingerprint = hashlib.sha256(json.dumps(fingerprint_input,
                                                    ensure_ascii=False,sort_keys=True).encode()).hexdigest()
            meta.update(work_id=work_id,import_digest=fingerprint)
            if final.exists():
                if final.is_symlink() or not (final/"book.json").is_file() or (final/"book.json").is_symlink():
                    raise ValueError("目标书号已存在，但不是可识别的站内版本")
                previous = load(final/"book.json")
                if not isinstance(previous,dict):
                    raise ValueError("目标书号已存在，但站内书目记录格式有误")
                if (previous.get("work_id"),previous.get("edition"),previous.get("import_digest")) != (work_id,edition,fingerprint):
                    raise ValueError("该书目和版次已存在，来源内容不同；保留现有版本，请另建版次")
                report["status"] = "existing"
        if not dry_run and report["status"]=="imported":
            save(folder/"book.json",meta)
            try:
                folder.rename(final)
            except OSError as err:
                if final.exists():
                    raise ValueError("书号已存在；可能有另一个导入正在执行，请重试核对") from err
                raise
    return report
