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
    def wiki(lang,content):
        page.route("https://"+lang+".wikisource.org/**",lambda r:r.fulfill(
            headers={"Access-Control-Allow-Origin":"*"},json={"parse":{"title":"Test","revid":42,"text":content}}))
        page.fill("#workForm input","https://"+lang+".wikisource.org/wiki/Test")
        page.click("#workForm button")
    wiki("zh",'<p><a href="/wiki/Test/1">一</a></p><p><a href="/wiki/Test/2">二</a></p>')
    expect(page.locator("#workStatus")).to_contain_text("目录页")
    expect(page.locator("#workPreview")).to_be_hidden()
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
