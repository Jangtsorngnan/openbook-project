"""Shared Web UI on simulated native HTTPS origin; not a WebView/IPC test."""
import base64
import importlib.util
import os
import json
import mimetypes
import shutil
from pathlib import Path
from urllib.parse import urlsplit, parse_qs

from playwright.sync_api import sync_playwright, expect

APP = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("shelf_fixture", APP/"tests/shelf-unified-browser.py")
fixture_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture_module)
ORIGIN = "https://appassets.androidplatform.net"
A, B = fixture_module.SOURCE_ID.values()

def exercise(browser, enabled):
    fixture = fixture_module.Fixture()
    subscribed = set()
    offline = False
    external = []
    page = browser.new_page(viewport={"width": 390, "height": 844}, service_workers="block")

    def dispatch(path, query, method, payload):
        if path == "/api/libraries" and method == "POST":
            fixture.api_log.append((method,path))
            assert payload == {"name": "测试来源", "url": fixture_module.URLS["B"]}
            subscribed.add(B)
            return 200, {"id": B}
        if offline and method == "POST":
            return 503, {"detail":"网络不可用"}
        status, data = fixture.reply(path,query,method,payload)
        if path == "/api/books":
            data["library_downloads"] = enabled
        if path == "/api/libraries":
            data["sources"] = [s for s in data["sources"] if s["id"]==A or B in subscribed]
        return status, data

    def native_message(source, payload):
        assert source["frame"] == page.main_frame
        u = urlsplit(payload["path"])
        assert u.path.startswith("/api/") and not u.scheme and not u.netloc
        assert payload["method"] in {"GET","HEAD","POST","DELETE"}
        status, data = dispatch(u.path,parse_qs(u.query),payload["method"],
                                json.loads(payload["body"]) if "body" in payload else {})
        binary = isinstance(data, bytes)
        body = data if binary else json.dumps(data,ensure_ascii=False).encode("utf-8")
        return {"id":payload["id"],"result":{"status":status,
                "headers":{"content-type":"image/png" if binary else "application/json; charset=utf-8"},
                "body_b64":base64.b64encode(body).decode("ascii")}}

    # Model the Android native bridge's asynchronous JSON-message protocol.
    # The app's real OpenBookTransport handles reply IDs, cancellation, and
    # Base64/Response decoding; only the native implementation is mocked.
    page.expose_binding("nativeMessage",native_message)
    page.add_init_script("""
        window.openBookRead = {
            onmessage: null,
            postMessage(serialized) {
                if (serialized.startsWith("paging:")) return;
                const payload = JSON.parse(serialized);
                window.nativeMessage(payload).then(reply => {
                    this.onmessage?.({data: JSON.stringify(reply)});
                }, error => {
                    this.onmessage?.({data: JSON.stringify({id: payload.id, error: String(error)})});
                });
            }
        };
    """)

    def reply(route):
        req = route.request
        u = urlsplit(req.url)
        if f"{u.scheme}://{u.netloc}" != ORIGIN:
            external.append(req.url)
            return route.abort()
        if not u.path.startswith("/api/"):
            p = APP/("web/index.html" if u.path == "/" else u.path.lstrip("/"))
            if not p.is_file() or not p.is_relative_to(APP/"web"):
                return route.fulfill(status=404)
            return route.fulfill(path=str(p), content_type=mimetypes.guess_type(p)[0] or "application/octet-stream")
        # Only ordinary image resources use native URL interception. Every
        # JSON API call must pass the explicit message bridge instead.
        if req.method != "GET" or req.resource_type != "image" or not u.path.endswith("/cover"):
            external.append("unexpected direct API "+req.url)
            return route.abort()
        status, data = dispatch(u.path,parse_qs(u.query),req.method,{})
        if isinstance(data, bytes):
            return route.fulfill(status=status,body=data,content_type="image/png")
        return route.fulfill(status=status,json=data)

    page.route("**/*",reply)
    page.goto(ORIGIN+"/")
    if enabled:
        expect(page.locator("#shelves [data-shelf=local]")).to_have_attribute("aria-pressed","true")
        page.locator("#shelves [data-shelf=catalog]").click()
    expect(page.locator("#grid")).to_be_visible() if not enabled else expect(page.locator("#publicCatalog")).to_be_visible()
    if not enabled:
        expect(page.locator("#shelves [data-shelf=local]")).to_be_visible()
        expect(page.locator("#shelves [data-shelf=catalog]")).to_be_hidden()
        expect(page.locator("#sourcesButton")).to_be_hidden()
        assert not any("/api/libraries" in p for _,p in fixture.api_log)
        page.close()
        return
    expect(page.locator("#publicCatalog .card").first).to_be_visible()
    expect(page.locator("#shelves [data-shelf=catalog]")).to_be_visible()
    expect(page.locator("#account")).to_be_hidden()
    expect(page.locator("#aiToggleShelf")).to_be_hidden()
    # Existing server-mode source-management form; no separate mobile UI.
    page.locator("#advancedSearch>summary").click()
    page.locator("#sourcesButton").click()
    expect(page.locator("#sourcesDialog")).to_be_visible()
    expect(page.locator("#browserImport")).to_be_hidden()
    expect(page.locator("#importWork")).to_be_hidden()
    page.locator("#addSource input[name=name]").fill("测试来源")
    page.locator("#addSource input[name=url]").fill(fixture_module.URLS["B"])
    page.locator("#addSource button[type=submit]").click()
    expect(page.locator("#privateSourcePicker")).to_have_value(B)
    expect(page.locator("#copiesStatus")).not_to_have_text("正在添加来源…")
    page.locator("#closeSources").click()
    if not page.locator("#advancedSearch").evaluate("(el)=>el.open"):
        page.locator("#advancedSearch>summary").click()
    page.locator("#sourcePicker").select_option(B)
    page.locator("#advancedSearch>summary").click()
    button=page.locator("#catalogBooks button").filter(has_text="获取").first
    button.click()
    expect(page.locator("#catalogBooks button").filter(has_text="阅读").first).to_be_visible()
    page.locator("#shelves [data-shelf=local]").click()
    downloaded_id = next(iter(fixture.downloaded))
    expect(page.locator(f"#grid [data-book-id='{downloaded_id}']")).to_be_visible()
    offline = True
    # Reload simulates a new UI session sharing the mock Rust disk store.
    page.reload()
    expect(page.locator(f"#grid [data-book-id='{downloaded_id}']")).to_be_visible()
    read_log_start = len(fixture.api_log)
    page.locator(f"#grid [data-book-id='{downloaded_id}'] .book-link").click()
    # The reader wrapper has fixed-position children, so its own bounding box
    # may be empty even while the chapter is visibly rendered.
    expect(page.locator("#reader-wrap #content").get_by_text("B 的第一章", exact=True)).to_be_visible()
    assert not page.locator("#reader").evaluate("(el)=>el.hidden")
    assert urlsplit(page.url).fragment == f"/read/{downloaded_id}/C001/~private"
    assert ("GET", f"/api/book/{downloaded_id}/chapter/C001") in fixture.api_log[read_log_start:]
    # No direct fallback to remote browser-side fetch.
    assert not external, external
    page.close()

if __name__ == "__main__":
    with sync_playwright() as p:
        browser=p.chromium.launch(executable_path=os.environ.get("OPENBOOK_TEST_CHROMIUM") or shutil.which("chromium"),args=["--no-sandbox"])
        exercise(browser,False)
        exercise(browser,True)
        browser.close()
    print("PASS catalog capability gating, explicit subscribe, download, offline reload and read (mock native API)")
