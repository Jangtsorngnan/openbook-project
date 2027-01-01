"""Chromium plus actual bundled Rust CDylib. Only OS dispatch and pickers are simulated."""

import zipfile
import base64, ctypes as c, json, os, tempfile, urllib.parse as u, shutil
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

lib = c.CDLL(os.environ["OPENBOOK_NATIVE_LIB"])


def call(fn, *args):
    fn.restype = c.c_void_p
    ptr = fn(*args)
    try:
        d = json.loads(c.string_at(ptr))
        assert d["ok"], d
        return d["result"]
    finally:
        lib.ob_ipc_string_free(c.c_void_p(ptr))


def request(path):
    url = u.urlsplit(path)
    parts = [u.unquote(i) for i in url.path.split("/") if i]
    q = dict(u.parse_qsl(url.query, keep_blank_values=True))
    q.pop("v", None)
    b = json.dumps(dict(method="GET", path=parts, query=q)).encode()
    return call(lib.ob_ipc_request, b, c.c_size_t(len(b)))


with tempfile.TemporaryDirectory() as td, sync_playwright() as p:
    root = Path(td)
    book = root / "fixture/数据"
    for path, data in [
        (
            "项目.json",
            dict(
                schema=2,
                title="Runtime fixture",
                author="Test",
                edition="V1",
                source_language="en",
                target_language="zh",
                start="C001",
                tags=["文学"],
            ),
        ),
        (
            "原文/C001.json",
            [
                dict(id="C001-B0001", kind="heading", level=1, text="Runtime fixture"),
                dict(
                    id="C001-B0002",
                    kind="paragraph",
                    text="Runtime WebView cold-start content",
                ),
            ],
        ),
        (
            "译文/zh/V1/C001.json",
            {"C001-B0001": "Runtime fixture", "C001-B0002": "真实 WebView 冷启动正文"},
        ),
    ]:
        file = book / path
        file.parent.mkdir(exist_ok=True, parents=True)
        file.write_text(json.dumps(data))
    assert call(lib.ob_ipc_start_catalog, td.encode())["catalog"]
    origin = "https://appassets.androidplatform.net"
    package = root / "book.zip"
    with zipfile.ZipFile(package, "w") as z:
        for f in book.rglob("*.json"):
            z.write(f, str(f.relative_to(root)))
        z.writestr("fixture/数据/资源/extra.txt", b"x" * 100000)
    browser = p.chromium.launch(
        executable_path=os.environ.get("OPENBOOK_TEST_CHROMIUM")
        or shutil.which("chromium"),
        args=["--no-sandbox"],
    )
    page = browser.new_page(viewport={"width": 390, "height": 844})

    def assets(route):
        if not route.request.url.startswith(origin + "/"):
            raise Exception(route.request.url)
        r = request(route.request.url)
        route.fulfill(
            status=r["status"],
            headers=r["headers"],
            body=base64.b64decode(r["body_b64"]),
        )

    messages = []

    def bridge(source, req):
        if req["path"] in ("/api/ai/chat", "/api/ai/test"):
            # No model or network in CI. Verify the Web request independently
            # from the Rust authorization tests.
            messages.append(json.loads(req["body"]))
            response = b'{"answer":"mock reply"}' if req["path"].endswith("/chat") else b'{"model":"fixture","latency_ms":1}'
            return {
                "id": req["id"],
                "result": {
                    "status": 200,
                    "headers": {"content-type": "application/json"},
                    "body_b64": base64.b64encode(response).decode(),
                },
            }
        if req["method"] != "GET":
            assert req["method"] == "POST" and req["path"].startswith("/api/transfer/")
            packet = dict(method="POST", path=req["path"][1:].split("/"))
            if "body" in req:
                packet["body_b64"] = req["body"]
            b = json.dumps(packet).encode()
            return {
                "id": req["id"],
                "result": call(lib.ob_ipc_mutation, b, c.c_size_t(len(b))),
            }
        return {"id": req["id"], "result": request(req["path"])}

    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    page.on("console", lambda m: print(m.text[:150]) if m.type == "error" else None)
    page.route("**/*", assets)
    page.expose_binding("nativeMessage", bridge)
    page.add_init_script(
        """window.__holdAi=false;window.__heldAi=[];window.openBookRead={postMessage(raw){if(raw.startsWith('paging:'))return;const req=JSON.parse(raw);window.nativeMessage(req).then(r=>{const deliver=()=>this.onmessage({data:JSON.stringify(r)});if(window.__holdAi&&req.path.startsWith('/api/ai/'))window.__heldAi.push(deliver);else deliver()})}}"""
    )
    page.goto(origin)
    page.set_default_timeout(10000)
    page.locator("#shelves [data-shelf=local]").click()
    page.locator("#advancedSearch>summary").click()
    page.locator("#sourcesButton").click()
    expect(page.locator("#nativeImport")).to_be_visible()
    expect(page.locator("#publicCatalog")).not_to_have_attribute("aria-busy", "true")
    page.locator("#nativeZip").set_input_files(package)
    expect(page.locator("#copiesStatus")).to_have_text("已导入私人书架", timeout=10000)
    page.locator("#closeSources").click()
    page.locator("#grid .book-link").first.click()
    expect(page.locator("#content")).to_contain_text("真实 WebView 冷启动正文")
    page.locator("#mode-en").click()
    expect(page.locator("#content")).to_contain_text(
        "Runtime WebView cold-start content"
    )
    page.locator("#mode-zh").click()
    page.locator("#size").click()
    page.locator("#preferences button[data-view=desk]").click()
    page.locator("#preferences button[aria-label=关闭]").click()
    editor = page.locator("#content [contenteditable=true]").last
    editor.fill("独立草稿")
    editor.blur()
    page.wait_for_function(
        "Object.entries(localStorage).some(([k,v])=>k.startsWith('obl.edits.')&&v.includes('独立草稿'))"
    )
    page.goto("about:blank")
    assert lib.ob_ipc_stop()
    assert call(lib.ob_ipc_start_catalog, td.encode())["catalog"]
    page.goto(origin)
    page.locator("#grid .book-link").first.click()
    expect(page.locator("#content")).to_contain_text("独立草稿")
    page.locator("#exportDraft").evaluate("el=>el.click()")

    def exported(ext):
        for _ in range(100):
            files = list((root / "transfer").glob("*." + ext))
            if files:
                return files[0]
            page.wait_for_timeout(100)
        raise AssertionError("no " + ext + " export")

    assert "独立草稿" in exported("json").read_text()
    page.locator("#exportWord").evaluate("el=>el.click()")
    page.locator("#word-translation").click()
    with zipfile.ZipFile(exported("docx")) as z:
        assert "独立草稿" in z.read("word/document.xml").decode()
    book = next((root / "books").glob("import-*")) / "数据"
    assert (
        json.loads((book / "译文/zh/V1/C001.json").read_text())["C001-B0002"]
        == "真实 WebView 冷启动正文"
    )
    page.locator("#size").click()
    page.locator("#advancedPreferences").evaluate("e=>e.open=true")
    expect(page.locator("#aiEnabled")).not_to_be_checked()
    page.locator("#aiEnabled").check()
    expect(page.locator("#preferences")).to_be_hidden()
    expect(page.locator("#aiDrawer")).to_be_visible()
    page.locator("#aiTools summary").click()
    expect(page.locator("[data-ai-tab=research]")).to_be_hidden()
    page.locator("[data-ai-tab=settings]").click()
    page.locator("#aiApiKey").fill("synthetic-session-only")
    page.locator("#aiSaveBtn").click()
    assert not messages
    assert "synthetic-session-only" not in page.evaluate("JSON.stringify(localStorage)")
    page.locator("#aiTools summary").click()
    page.locator("[data-ai-tab=chat]").click()
    page.locator("#aiPrompt").fill("解释这段话")
    page.locator("#aiSendBtn").click()
    expect(page.locator("#aiMessages")).to_contain_text("mock reply")
    assert (
        len(messages) == 1
        and messages[0]["search"] is None
        and messages[0]["attachments"] == []
    )
    assert messages[0]["llm"]["native_web_search"] == "none"
    # The native preview does not expose unsupported AI document export routes.
    expect(page.locator("#aiMessages .ai-export-btn")).to_have_count(0)
    expect(page.locator(".ai-export-btn:visible")).to_have_count(0)
    page.evaluate("OpenBookAI.close(false);OpenBookAI.restore();OpenBookAI.open('settings')")
    expect(page.locator("#aiApiKey")).to_have_value("synthetic-session-only")
    page.evaluate("OpenBookAI.open('chat');window.__holdAi=true")
    page.locator("#aiPrompt").fill("迟到的回复")
    page.locator("#aiSendBtn").click()
    page.wait_for_function("window.__heldAi.length===1")
    page.locator("#aiClose").click()
    page.evaluate("OpenBookAI.open('settings');window.__heldAi.splice(0).forEach(fn=>fn())")
    expect(page.locator("#aiApiKey")).to_have_value("")
    expect(page.locator("#aiSendBtn")).to_have_text("发送")
    expect(page.locator("#aiMessages .ai-msg-assistant")).to_have_count(1)
    page.locator("#aiApiKey").fill("synthetic-connection-test")
    page.locator("#aiTestBtn").click()
    page.wait_for_function("window.__heldAi.length===1")
    page.locator("#aiClose").click()
    page.evaluate("OpenBookAI.open('settings');window.__heldAi.splice(0).forEach(fn=>fn())")
    expect(page.locator("#aiApiKey")).to_have_value("")
    expect(page.locator("#aiTestBtn")).to_have_text("测试连接")
    expect(page.locator("#aiSettingsStatus")).not_to_contain_text("连接成功")
    storage=page.evaluate("JSON.stringify(localStorage)")
    assert "synthetic-session-only" not in storage and "synthetic-connection-test" not in storage
    page.goto(origin)
    page.locator("#shelves [data-shelf=local]").click()
    page.locator("#advancedSearch").evaluate("e=>e.open=true")
    page.locator("#sourcesButton").click()
    expect(page.locator("#publicCatalog")).not_to_have_attribute("aria-busy", "true")
    page.locator("#importWork summary").click()
    expect(page.locator("#workForm")).to_be_hidden()
    expect(page.locator("#zipWork")).to_be_hidden()
    original_count = page.evaluate("async()=> (await (await OpenBookTransport.request('/api/books')).json()).books.length")

    def choose_txt(name, content):
        page.locator("#workFile").set_input_files(dict(name=name,mimeType="text/plain",buffer=content.encode()))

    choose_txt("not-a-txt.html", "<p>not accepted</p>")
    expect(page.locator("#workStatus")).to_contain_text("仅支持")
    choose_txt("huge.txt", "字"*400000)
    expect(page.locator("#workStatus")).to_contain_text("单章内容超过")
    choose_txt("escaped.txt", '"' * 600000)
    expect(page.locator("#workStatus")).to_contain_text("单章内容超过")
    expect(page.locator("#workPreview")).to_be_hidden()
    assert page.evaluate("async()=> (await (await OpenBookTransport.request('/api/books')).json()).books.length") == original_count

    choose_txt("Native TXT fixture.txt", "原生本地文本第一段。\n\n第二段。")
    expect(page.locator("#workPreview p")).to_contain_text("原生本地文本第一段。")
    assert page.evaluate("async()=> (await (await OpenBookTransport.request('/api/books')).json()).books.length") == original_count
    page.locator("#saveWork").click()
    expect(page.locator("#workStatus")).to_have_text("已导入私人书架", timeout=20000)
    assert page.evaluate("async()=> (await (await OpenBookTransport.request('/api/books')).json()).books.length") == original_count+1
    page.locator("#saveWork").click()
    expect(page.locator("#workStatus")).to_contain_text("已存在", timeout=20000)
    assert page.evaluate("async()=> (await (await OpenBookTransport.request('/api/books')).json()).books.length") == original_count+1
    page.locator("#closeSources").click()
    page.locator("#grid .book-link").filter(has_text="Native TXT fixture").click()
    expect(page.locator("#size")).to_be_visible()
    page.locator("#size").click()
    page.locator("#preferences button[data-view=pure]").click()
    page.locator("#preferences button[aria-label=关闭]").click()
    expect(page.locator("#content .read-cell[data-display=source]").filter(has_text="原生本地文本第一段。")).to_be_visible()
    expect(page.locator("#content .read-cell[data-display=source]").filter(has_text="第二段。")).to_be_visible()
    assert "~private" in page.url
    assert not errors, errors
    print("PASS Rust + Chromium local TXT import, ZIP, reference, draft restart, JSON, DOCX and explicit mock companion reply")
    browser.close()
    lib.ob_ipc_stop()
