"""Run against a local OpenBook instance. Uses isolated browser storage and no real books."""
import json
import os
import zipfile
from playwright.sync_api import expect, sync_playwright

SAMPLES = [
    ("诗集.json", json.dumps([{"title":"清晨","author":"甲","paragraphs":["天光。"]}]), "天光"),
    ("story.html", '<h1 class="title">短編</h1><div class="main_text">夜<ruby>空<rt>そら</rt></ruby><br>星</div>', "夜空"),
    ("pg.txt", "Title: Tag\nLanguage: German\n*** START OF THE PROJECT GUTENBERG EBOOK TEST ***\nDer Tag.\n*** END OF THE PROJECT GUTENBERG EBOOK TEST ***", "Der Tag."),
    ("buch.xml", "<TEI><titleStmt><title>Wald</title></titleStmt><text><body><p>Der Wald.</p></body></text></TEI>", "Der Wald."),
    ("memo.txt", "第一行\n\n第二段", "第一行"),
]

def check(page, base):
    page.add_init_script("""window.showDirectoryPicker = async () =>
        (await navigator.storage.getDirectory()).getDirectoryHandle('books',{create:true});
        Object.defineProperty(navigator,'clipboard',{value:{writeText:async s=>window.copied=s}});""")
    page.goto(base.rstrip("/")+"/?mode=desk")
    page.click("[data-shelf=local]")
    def open_sources():
        if not page.locator("#advancedSearch").evaluate("e=>e.open"):
            page.click("#advancedSearch summary")
        page.click("#sourcesButton")
    open_sources()
    page.click("#directoryChoose")
    expect(page.locator("#directoryStatus")).to_contain_text("授权")
    if not page.is_visible("#sourcesDialog"):
        open_sources()
    page.click("#importWork summary")
    def check_zip(needle, raw=False, heading=False):
        expect(page.locator("#workPreview")).to_contain_text(needle)
        with page.expect_download() as download:
            page.click("#zipWork")
        with zipfile.ZipFile(download.value.path()) as z:
            assert z.testzip() is None
            assert json.loads(z.read("数据/项目.json"))["processing_status"] == ("raw" if raw else "parsed")
            rows=json.loads(z.read("数据/原文/C001.json"))
            assert rows[0]["id"]=="C001-B0001"
            if heading:
                assert rows[0]["kind"]=="heading" and rows[0]["level"]==1
            assert needle in rows[1 if heading else 0]["text"]
    for name,text,needle in SAMPLES:
        page.set_input_files("#workFile",{"name":name,"mimeType":"application/octet-stream",
            "buffer":text.encode("shift_jis" if name.endswith(".html") else "utf8")})
        check_zip(needle,name=="memo.txt")
    def wiki(lang,content,children=None):
        from urllib.parse import urlsplit, parse_qs
        pattern="https://"+lang+".wikisource.org/**"
        page.unroute(pattern)
        calls=[]
        def reply(r):
            title=parse_qs(urlsplit(r.request.url).query)["page"][0]
            calls.append(title)
            assert r.request.headers.get("cookie") is None
            docs={"Test":(42,content),**(children or {})}
            if title not in docs:
                r.fulfill(status=404,headers={"Access-Control-Allow-Origin":"*"})
                return
            rev,body=docs[title]
            r.fulfill(headers={"Access-Control-Allow-Origin":"*"},json={"parse":{"title":title,"ns":0,"revid":rev,"text":body}})
        page.route(pattern,reply)
        page.fill("#workForm input","https://"+lang+".wikisource.org/wiki/Test")
        page.click("#workForm button")
        return calls
    toc='<ul><li><a href="/wiki/Test/2">二</a></li><li><a href="/wiki/Test/1">一</a></li></ul>'
    calls=wiki("zh",toc,{"Test/2":(44,"<p>第二章正文。</p>"),"Test/1":(43,"<p>第一章正文。</p>")})
    expect(page.locator("#workPreview")).to_contain_text("第二章正文")
    expect(page.locator("#workPreview")).to_contain_text("目录下 2 篇正文")
    with page.expect_download() as download:
        page.click("#zipWork")
    with zipfile.ZipFile(download.value.path()) as z:
        a=json.loads(z.read("数据/原文/C001.json"))
        b=json.loads(z.read("数据/原文/C002.json"))
        project=json.loads(z.read("数据/项目.json"))
        assert [r["text"] for r in a]==["二","第二章正文。"]
        assert [r["text"] for r in b]==["一","第一章正文。"]
        assert [x["revision"] for x in project["source_pages"]]==[42,44,43]
    assert calls==["Test","Test/2","Test/1"]
    calls=wiki("zh",toc,{"Test/2":(44,"<p>第二章正文。</p>")})
    expect(page.locator("#workStatus")).to_contain_text("文库暂不可用")
    expect(page.locator("#workPreview")).to_be_hidden()
    assert calls==["Test","Test/2","Test/1"]
    calls=wiki("zh",'<p><a href="/wiki/Test/1">一</a></p><p><a href="https://example.org/wiki/Test/2">二</a></p>')
    expect(page.locator("#workStatus")).to_contain_text("目录页")
    assert calls==["Test"]
    expect(page.locator("#workPreview")).to_be_hidden()
    calls=wiki("zh",'<ul>'+''.join(f'<li><a href="/wiki/Test/{i}">{i}</a></li>' for i in range(25))+'</ul>')
    expect(page.locator("#workStatus")).to_contain_text("章节过多")
    assert calls==["Test"]
    calls=wiki("zh",toc,{"Test/2":(44,'<p><a href="/wiki/Test/2/1">子目录</a></p>')})
    expect(page.locator("#workStatus")).to_contain_text("非正文子页")
    assert calls==["Test","Test/2"]
    expect(page.locator("#workPreview")).to_be_hidden()
    calls=wiki("zh",'<p>正文说明</p><p><a href="/wiki/Test/2">二</a></p><p><a href="/wiki/Test/1">一</a></p>')
    check_zip("正文说明")
    assert calls==["Test"]
    wiki("zh",'<p>Test</p><p>山<a href="/wiki/水">水</a></p>')
    check_zip("山水",heading=True)
    wiki("ja","<dl><dd>月<ruby>夜<rt>よ</rt></ruby></dd></dl>")
    check_zip("月夜")
    page.click("#saveWork")
    page.click("#grid .book-link")
    expect(page.locator("#lang")).to_be_hidden()
    page.click("#sourceTask")
    expect(page.locator("#taskFolder")).to_contain_text("books/Test")
    page.click("#taskCopy")
    assert "books/Test" in page.evaluate("window.copied")

if __name__=="__main__":
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"))
        page=browser.new_page(viewport={"width":390,"height":820},service_workers="block")
        page.set_default_timeout(5000)
        check(page,os.getenv("OPENBOOK_URL","http://127.0.0.1:8787"))
        browser.close()
        print("PASS book formats, ZIP, local storage and Agent task")
