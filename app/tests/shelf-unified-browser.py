"""Independent dev10 shelf acceptance (real Web UI; disposable data only).

    python app/tests/shelf-unified-browser.py --fixture-only
    python app/tests/shelf-unified-browser.py
    OPENBOOK_CHROMIUM=/path/to/chromium python app/tests/shelf-unified-browser.py --screenshots /tmp/ob-shelf

The local server serves actual app JS/CSS/HTML and simulates the Rust registry
API, with exact source-derived data. The public-read route fetches real
schema-1 fixture bytes through a controlled HTTPS/CORS origin; logs prove
browser-side lazy fetch and source separation. No third-party or user books,
tokens, real remote writes, or production app modification. Rust acquisition
and permission tests still belong in the Rust integration suite.
"""
import argparse
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import struct
from threading import Thread
from urllib.parse import unquote, urlsplit, parse_qs
from urllib.request import Request, urlopen
import zlib

from source_fixture import build_sources, encode, digest, SHARED, OTHER

APP = Path(__file__).resolve().parents[1]
OFFICIAL_PREFIX = "https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/"
URLS = {"A": OFFICIAL_PREFIX+"catalog.json", "B": "https://shelf-b.example/catalog.json"}
REGISTRY = [{"id":digest(url.encode()),"url":url,"kind":"official",
             "category":"社科" if key=="A" else "艺术", "status":"active",
             "name":f"源{key}","cached":True,"removable":key!="A"} for key,url in URLS.items()]
SOURCE = {s["id"]: key for key,s in zip(URLS,REGISTRY)}
SOURCE_ID = {key: source_id for source_id,key in SOURCE.items()}
LOCAL_ID = "b1234567890ab"
LOCAL_TITLE = "设备原有私书"


def png(color):
    def chunk(kind, data):
        return struct.pack(">I",len(data))+kind+data+struct.pack(">I",zlib.crc32(kind+data)&0xffffffff)
    return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,11,8,2,0,0,0))+chunk(
        b"IDAT",zlib.compress((b"\0"+bytes(color)*8)*11))+chunk(b"IEND",b"")


def book_reader_id(key, book_id):
    return "r"+digest((SOURCE_ID[key]+":"+book_id).encode())


def sources():
    routes = build_sources()
    for key in URLS:
        catalog_path = f"{key}/catalog.json"
        catalog = json.loads(routes[catalog_path])
        for entry in catalog["books"]:
            prefix=f"{key}/{entry['path']}/"
            manifest_path=prefix+"manifest.json"
            manifest=json.loads(routes[manifest_path])
            meta_path=prefix+"数据/项目.json"
            meta=json.loads(routes[meta_path]); meta["author"]=f"作者{key}"
            routes[meta_path]=encode(meta)
            block="C002-B0001"
            routes[prefix+"数据/原文/C002.json"]=encode([{"id":block,"kind":"paragraph","text":f"{key} second chapter"}])
            routes[prefix+"数据/译文/zh/V1/C002.json"]=encode({block:f"{key} 的第二章"})
            routes[prefix+"数据/译文/ja/JA/C002.json"]=encode({block:f"{key} 第二章"})
            manifest["chapters"].append("C002")
            entry.update(author=f"作者{key}",tags=[f"标签{key}"],chapter_count=2)
            if entry["id"]=="shared":
                # Real small PNG bytes, not a mocked broken link or generated cloth cover.
                path="数据/资源/封面.png"
                body=png((30,80,110) if key=="A" else (210,60,40))
                routes[prefix+path]=body
                entry.update(cover=path,cover_bytes=len(body),cover_sha256=digest(body))
            files=[{"path":p[len(prefix):],"bytes":len(blob),"sha256":digest(blob)}
                   for p,blob in sorted(routes.items()) if p.startswith(prefix+"数据/")]
            manifest.update(files=files,bytes=sum(f["bytes"] for f in files))
            routes[manifest_path]=encode(manifest)
            entry["bytes"]=manifest["bytes"]
            entry["locator"]["sha256"]=digest(routes[manifest_path])
        routes[catalog_path]=encode(catalog)
    return routes


class Fixture:
    def __init__(self):
        self.routes=sources()
        self.downloaded={}
        self.api_log=[]
        self.remote_log=[]
        self.local={"id":LOCAL_ID,"title":LOCAL_TITLE,"author":"旧作者","public_tags":["私有标签"],
                    "source_language":"en","translation_languages":["zh"],"edition_languages":{"V1":"zh"},
                    "color":0,"count":2,"start":"C001","edition":"V1","editions":["V1"],"local":True,
                    "public":False,"cover":True}

    def catalog(self,key):
        return json.loads(self.routes[f"{key}/catalog.json"])["books"]

    def entry(self,key,book_id):
        return next(b for b in self.catalog(key) if b["id"]==book_id)

    def catalog_summary(self,key,b):
        return {**b,"book_id":b["id"],"id":book_reader_id(key,b["id"]),
                "revision":b["locator"]["sha256"],"downloaded":book_reader_id(key,b["id"]) in self.downloaded,
                "update":False,"available":True,"library_source":f"源{key}","public_tags":b["tags"],
                "source_id":SOURCE_ID[key]}

    def copy_summary(self,key,b):
        summary=self.catalog_summary(key,b)
        return {**summary,"local":True,"public":False,"color":0,"count":2,"start":"C001","editions":["V1","JA"],
                "cover":bool(b.get("cover"))}

    def book(self,book_id):
        if book_id==LOCAL_ID:
            return self.local
        return self.downloaded.get(book_id)

    def reply(self,path,query,method,payload):
        self.api_log.append((method,path))
        if path=="/api/books":
            return 200,{"admin":False,"direct_view":True,"library_downloads":True,"personal_local":True,
                        "books":[self.local,*self.downloaded.values()]}
        if path=="/api/public-sources":
            return 200,[{k:v for k,v in s.items() if k not in {"cached","removable"}} for s in REGISTRY]
        if path=="/api/libraries":
            copies=[{"id":p["id"],"title":p["title"],"source_id":p["source_id"],
                     "source_name":p["library_source"],"bytes":p["bytes"],"available":True}
                    for p in self.downloaded.values()]
            return 200,{"sources":REGISTRY,"copies":copies}
        match=re.fullmatch(r"/api/libraries/([^/]+)/catalog",path)
        if match and match[1] in SOURCE:
            key=SOURCE[match[1]]
            if method=="POST":
                self.remote_log.append((key,"catalog.json"))
                return 200,{"ok":True}
            entries=[self.catalog_summary(key,b) for b in self.catalog(key)]
            words=query.get("q",[""])[0].casefold().split()
            found=[b for b in entries if all(w in " ".join([b["title"],b["author"],*b["tags"]]).casefold() for w in words)]
            return 200,{"cached":True,"books":found,"total":len(found),"page_size":40}
        match=re.fullmatch(r"/api/libraries/([^/]+)/books/([^/]+)(/cover)?",path)
        if match and match[1] in SOURCE:
            key=SOURCE[match[1]]
            try:b=self.entry(key,match[2])
            except StopIteration:return 404,{"detail":"unknown fixture book"}
            if match[3] and method=="GET":
                if not b.get("cover"):return 404,{"detail":"no cover"}
                rel=b["path"]+"/"+b["cover"];self.remote_log.append((key,rel))
                return 200,self.routes[f"{key}/{rel}"]
            if method=="POST":
                if payload.get("revision")!=b["locator"]["sha256"]:return 409,{"detail":"revision mismatch"}
                manifest_rel=b["locator"]["manifest"]
                self.remote_log.append((key,manifest_rel))
                manifest=json.loads(self.routes[f"{key}/{manifest_rel}"])
                self.remote_log.extend((key,f"{b['path']}/{f['path']}") for f in manifest["files"])
                downloaded=self.copy_summary(key,b);self.downloaded[downloaded["id"]]=downloaded
                return 200,{"id":downloaded["id"]}
        match=re.fullmatch(r"/api/book/([^/]+)(?:/(cover|chapter)/?([^/]*)?)?",path)
        if match:
            book=self.book(match[1])
            if not book:return 404,{"detail":"fixture book absent"}
            key=SOURCE.get(book.get("source_id"))
            if match[2]=="cover":
                return 200,png((64,100,80) if key is None else (30,80,110) if key=="A" else (210,60,40))
            if match[2]=="chapter":
                chapter=match[3]
                if chapter not in {"C001","C002"}:return 404,{"detail":"unknown chapter"}
                marker=f"{key} 的{'第二章' if chapter=='C002' else '第一章'}" if key else "设备原有章节"
                return 200,[{"id":chapter+"-B0001","kind":"paragraph","text":"Fixture source "+marker,"translated":marker}]
            return 200,{**book,"toc":[{"id":"C001","title":"一"},{"id":"C002","title":"二"}]}
        if path=="/api/search/status":return 200,{"enabled":False}
        if path.startswith("/api/"):return 200,{}
        return 404,{"detail":"not found"}


def serve(fixture):
    class Handler(SimpleHTTPRequestHandler):
        def __init__(self,*args,**kwargs):super().__init__(*args,directory=APP,**kwargs)
        def log_message(self,*a):pass
        def dispatch(self):
            url=urlsplit(self.path); path=unquote(url.path)
            if path.startswith("/api/"):
                length=int(self.headers.get("Content-Length","0"))
                payload=json.loads(self.rfile.read(length)) if length else {}
                status,data=fixture.reply(path,parse_qs(url.query),self.command,payload)
                self.send_response(status)
                binary=isinstance(data,bytes)
                body=data if binary else encode(data)
                self.send_header("Content-Type","image/png" if binary else "application/json; charset=utf-8")
                self.send_header("Content-Length",str(len(body)));self.end_headers();self.wfile.write(body)
                return
            if path in ("/","/public-read"):self.path="/web/index.html"
            super().do_GET()
        do_GET=dispatch
        do_POST=dispatch
    server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
    Thread(target=server.serve_forever,daemon=True).start()
    return server


def fixture_only():
    fixture=Fixture()
    for key in URLS:
        for b in fixture.catalog(key):
            raw=fixture.routes[f"{key}/{b['locator']['manifest']}"]
            assert digest(raw)==b["locator"]["sha256"]
            m=json.loads(raw);assert m["id"]==b["id"] and m["bytes"]==b["bytes"]==sum(f["bytes"] for f in m["files"])
            for f in m["files"]:
                body=fixture.routes[f"{key}/{b['path']}/{f['path']}"]
                assert len(body)==f["bytes"] and digest(body)==f["sha256"]
    assert book_reader_id("A","shared")!=book_reader_id("B","shared")
    assert fixture.entry("A","shared")["cover_sha256"]!=fixture.entry("B","shared")["cover_sha256"]
    server=serve(fixture)
    try:
        origin=f"http://127.0.0.1:{server.server_port}"
        with urlopen(origin+"/api/books") as res:
            assert json.load(res)["books"]==[fixture.local]
        for key in URLS:
            entry=fixture.entry(key,"shared")
            base=origin+"/api/libraries/"+SOURCE_ID[key]+"/books/shared"
            with urlopen(base+"/cover") as res:
                assert digest(res.read())==entry["cover_sha256"]
            with urlopen(Request(base,encode({"revision":entry["locator"]["sha256"]}),
                                 {"Content-Type":"application/json"},method="POST")) as res:
                assert json.load(res)["id"]==book_reader_id(key,"shared")
        with urlopen(origin+"/api/books") as res:
            assert {b["id"] for b in json.load(res)["books"]}=={LOCAL_ID,book_reader_id("A","shared"),book_reader_id("B","shared")}
    finally:server.shutdown();server.server_close()
    print("PASS fixture: two sources, unique reader IDs, real PNGs, manifests and all file hashes; loopback API")


def screenshot(page, directory, name):
    if directory:
        directory.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=directory/(name+".png"))


def card(page,title,scope=None):
    cards=(scope or page).locator(".card:visible").filter(has_text=title)
    return cards


def cover_geometry(expect, c):
    expect(c).to_have_count(1)
    cover=c.locator(".cover");img=cover.locator("img")
    expect(img).to_be_visible()
    # Network response alone is not proof the real image was decoded.
    img.evaluate("img => img.decode()")
    assert img.evaluate("img=>img.naturalWidth===8&&img.naturalHeight===11")
    box=cover.bounding_box()
    assert box["width"]>0 and box["height"]>0
    return box["height"]/box["width"]


def layout(page):
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth+1"),"horizontal overflow"


def more_panel(page,expect):
    details=page.locator("#advancedSearch")
    expect(details.locator(":scope > summary")).to_be_visible()
    if not details.evaluate("d=>d.open"):details.locator(":scope > summary").click()
    expect(details.locator(".search-options")).to_be_visible()
    return details


def close_more_panel(page,expect,book_card):
    # More is an anchored floating panel, not an in-flow toolbar. A visible
    # card may still be underneath it, so dismiss it as a reader would.
    details=page.locator("#advancedSearch")
    expect(book_card).to_be_visible()
    position=lambda:book_card.evaluate("""node=>{
        const r=node.getBoundingClientRect();
        return [r.x+scrollX,r.y+scrollY,r.width,r.height];
    }""")
    before=position()
    if details.evaluate("d=>d.open"):
        details.locator(":scope > summary").click()
    expect(details.locator(".search-options")).not_to_be_visible()
    expect(book_card).to_be_visible()
    after=position()
    assert all(abs(a-b)<=1 for a,b in zip(before,after)),(before,after)


def local_shelf(browser,width,screenshots):
    from playwright.sync_api import expect
    fixture=Fixture();server=serve(fixture)
    origin=f"http://127.0.0.1:{server.server_port}"
    context=browser.new_context(viewport={"width":width,"height":844},service_workers="block")
    page=context.new_page()
    try:
        # Prior-version keys must remain compatible with unified shelves.
        page.add_init_script("""(() => {
          if (!sessionStorage.getItem('fixture-seeded')) {
            localStorage.setItem('obl.chapter.b1234567890ab','C002');
            localStorage.setItem('obl.favorites',JSON.stringify({b1234567890ab:{id:'b1234567890ab',title:'设备原有私书',author:'旧作者'}}));
            sessionStorage.setItem('fixture-seeded','1');
          }
        })()""")
        page.goto(origin)
        public=page.locator('#shelves [data-shelf="catalog"]')
        private=page.locator('#shelves [data-shelf="local"]')
        expect(public).to_have_attribute("aria-pressed","true")
        public_card=card(page,SHARED)
        ratio=cover_geometry(expect,public_card)
        # An ordinary DOMContentLoaded event is not an explicit direct-source
        # fallback. Healthy local deployments must use their native registry.
        assert ("GET","/api/libraries") in fixture.api_log, fixture.api_log
        assert not any(p=="/api/public-sources" for _,p in fixture.api_log), fixture.api_log
        expect(card(page,LOCAL_TITLE)).to_have_count(0)
        assert not any("/原文/" in p or "/V1/" in p or "/JA/" in p or p.endswith("manifest.json") for _,p in fixture.remote_log)
        assert not any(p.startswith("/api/book/") and not p.endswith("/cover") for _,p in fixture.api_log)
        search=page.locator("#search")
        expect(search).to_be_visible()
        search.fill(OTHER);expect(card(page,OTHER)).to_have_count(1);expect(card(page,SHARED)).to_have_count(0)
        search.fill("");expect(card(page,SHARED)).to_have_count(1)
        layout(page);screenshot(page,screenshots,f"local-public-{width}")
        panel=more_panel(page,expect)
        expect(page.locator("#shelfView")).to_have_value("cover")
        page.locator("#shelfView").select_option("list")
        expect(page.locator("#shelf")).to_have_attribute("data-view","list")
        private.click()
        expect(card(page,LOCAL_TITLE)).to_have_count(1)
        expect(page.locator("#shelf")).to_have_attribute("data-view","list")
        page.locator("#shelfView").select_option("cover")
        private_ratio=cover_geometry(expect,card(page,LOCAL_TITLE))
        assert abs(private_ratio-ratio)<0.06,(private_ratio,ratio)
        expect(panel.locator(".search-options")).to_be_visible()
        expect(card(page,LOCAL_TITLE).get_by_role("button",name=re.compile("取消收藏"))).to_be_visible()
        expect(card(page,LOCAL_TITLE).locator("a").first).to_have_attribute("href",re.compile(r"/C002(?:/|$)"))
        layout(page);screenshot(page,screenshots,f"local-private-{width}")
        page.locator("#shelfView").select_option("list")
        page.reload()
        # Expanded preference survives reload, even if default shelf resets to public.
        expect(page.locator("#advancedSearch .search-options")).to_be_visible()
        expect(page.locator("#shelfView")).to_have_value("list")
        expect(page.locator("#shelf")).to_have_attribute("data-view","list")
        public.click()
        expect(card(page,SHARED)).to_have_count(1)
        # Download must use the chosen source and exact revision; no unrelated book is fetched.
        close_more_panel(page,expect,public_card)
        page.get_by_role("button",name=re.compile(f"{SHARED}.*获取")).click()
        expect(public_card.get_by_role("button",name=re.compile("阅读|已下载"))).to_be_visible()
        assert book_reader_id("A","shared") in fixture.downloaded
        assert not any(OTHER in p for _,p in fixture.remote_log if "manifest" in p or "/原文/" in p or "/V1/" in p)
        private.click()
        expect(card(page,SHARED)).to_have_count(1)
        expect(card(page,LOCAL_TITLE)).to_have_count(1)
        expect(card(page,LOCAL_TITLE).locator("a").first).to_have_attribute("href",re.compile(r"/C002(?:/|$)"))
        card(page,SHARED).locator("a").first.click()
        expect(page.locator("#content")).to_contain_text("A 的第一章")
        page.locator("#btn-library").click()
        public.click()
        source_picker=page.locator("#sourcePicker")
        if not source_picker.is_visible():more_panel(page,expect)
        expect(source_picker).to_be_visible()
        expect(source_picker).to_have_value(SOURCE_ID["A"])
        expect(source_picker.locator('optgroup[label="官方 · 艺术"] option')).to_have_count(1)
        source_picker.select_option(SOURCE_ID["B"])
        expect(card(page,SHARED)).to_contain_text("作者B")
        close_more_panel(page,expect,card(page,SHARED))
        page.get_by_role("button",name=re.compile(f"{SHARED}.*获取")).click()
        expect(card(page,SHARED).get_by_role("button",name=re.compile("阅读|已下载"))).to_be_visible()
        assert set(fixture.downloaded)=={book_reader_id("A","shared"),book_reader_id("B","shared")}
        private.click();expect(card(page,SHARED)).to_have_count(2)
        links=card(page,SHARED).locator("a").evaluate_all("els=>els.map(e=>e.getAttribute('href'))")
        assert any(book_reader_id("A","shared") in x for x in links) and any(book_reader_id("B","shared") in x for x in links)
        assert not any(OTHER in p for _,p in fixture.remote_log if "manifest" in p or "/原文/" in p or "/V1/" in p)
        layout(page);screenshot(page,screenshots,f"local-two-sources-{width}")
        print(f"PASS local shelves {width}: real shared cover ratio; preferences; old favorite/progress; distinct copies; selected download only")
    finally:
        context.close();server.shutdown();server.server_close()


def direct_public(browser,width,screenshots):
    from playwright.sync_api import expect
    fixture=Fixture();server=serve(fixture);requests=[]
    context=browser.new_context(viewport={"width":width,"height":844},service_workers="block")
    page=context.new_page()
    def response(route):
        u=urlsplit(route.request.url);key="A" if route.request.url.startswith(OFFICIAL_PREFIX) else "B"
        path=unquote(u.path).lstrip("/")
        if key=="A":path=path.removeprefix("jangtsorngnan/openbook-public-library/main/")
        requests.append((key,path))
        payload=fixture.routes.get(f"{key}/{path}")
        route.fulfill(status=200 if payload is not None else 404,headers={
            "Content-Type":"image/png" if path.endswith(".png") else "application/json",
            "Access-Control-Allow-Origin":"*"},body=payload or b"")
    page.route(OFFICIAL_PREFIX+"**",response)
    page.route("https://shelf-b.example/**",response)
    origin=f"http://127.0.0.1:{server.server_port}"
    try:
        page.goto(origin+"/public-read")
        cover_geometry(expect,card(page,SHARED));layout(page)
        # No manifest, project JSON, chapter or translated text before selection.
        assert (requests[0]==("A","catalog.json") and
                all(key=="A" and (path=="catalog.json" or path==f"{SHARED}/数据/资源/封面.png") for key,path in requests)),requests
        screenshot(page,screenshots,f"public-read-{width}")
        card(page,SHARED).locator("a").first.click()
        expect(page.locator("#content")).to_contain_text("中译 A/shared/r1")
        assert all(key=="A" and OTHER not in path and "C002.json" not in path for key,path in requests)
        page.goto(origin+"/public-read?source="+SOURCE_ID["B"])
        cover_geometry(expect,card(page,SHARED))
        card(page,SHARED).locator("a").first.click()
        expect(page.locator("#content")).to_contain_text("中译 B/shared/r1")
        assert all(OTHER not in path and "C002.json" not in path for _,path in requests)
        assert not any("/api/libraries" in p or "/api/book/" in p for _,p in fixture.api_log)
        print(f"PASS public direct {width}: catalog + real PNG only before selection; chapter-on-demand; same-ID origin isolation")
    finally:
        context.close();server.shutdown();server.server_close()


def long_title_shelves(browser,width):
    """Single-line shelf titles retain their complete text in both display modes."""
    from playwright.sync_api import expect
    fixture=Fixture()
    public_title=OTHER+"——"+"有关阅读和翻译的超长书名"*12
    private_title=LOCAL_TITLE+"——"+"一部关于社会与语言的超长书名"*12
    fixture.local["title"]=private_title
    catalog=json.loads(fixture.routes["A/catalog.json"])
    next(b for b in catalog["books"] if b["id"]=="untouched")["title"]=public_title
    fixture.routes["A/catalog.json"]=encode(catalog)
    server=serve(fixture)
    context=browser.new_context(viewport={"width":width,"height":844},service_workers="block")
    page=context.new_page()
    def check_title(title):
        heading=card(page,title).locator("h3")
        expect(heading).to_have_count(1)
        expect(heading).to_have_text(title)
        expect(heading).to_have_attribute("title",title)
        assert heading.evaluate("""el=>{
            const s=getComputedStyle(el);
            return s.whiteSpace==='nowrap' && s.textOverflow==='ellipsis' &&
                s.overflowX==='hidden' && el.scrollWidth>el.clientWidth &&
                el.getBoundingClientRect().height<=parseFloat(s.lineHeight)+1;
        }"""),f"long title is not ellipsized at {width}"
        layout(page)
    try:
        page.goto(f"http://127.0.0.1:{server.server_port}")
        check_title(public_title)
        more_panel(page,expect)
        page.locator("#shelfView").select_option("list")
        check_title(public_title)
        page.locator('#shelves [data-shelf="local"]').click()
        check_title(private_title)
        page.locator("#shelfView").select_option("cover")
        check_title(private_title)
        print(f"PASS title ellipsis {width}: public/private cover/list, full headings")
    finally:
        context.close();server.shutdown();server.server_close()


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture-only",action="store_true")
    parser.add_argument("--screenshots",type=Path)
    args=parser.parse_args();fixture_only()
    if args.fixture_only:return
    from playwright.sync_api import sync_playwright
    with sync_playwright() as automation:
        executable=os.getenv("OPENBOOK_CHROMIUM") or os.getenv("OPENBOOK_TEST_CHROMIUM")
        browser=automation.chromium.launch(executable_path=executable,args=["--no-sandbox"])
        try:
            for width in (320,390,1440):
                local_shelf(browser,width,args.screenshots)
                direct_public(browser,width,args.screenshots)
                long_title_shelves(browser,width)
        finally:browser.close()


if __name__=="__main__":main()
