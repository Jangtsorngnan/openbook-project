"""Browser check for the shared shelf UI, using only synthetic API replies.

Run with Python Playwright and Chromium installed:
    python app/tests/shelf-search-browser.py
    python app/tests/shelf-search-browser.py --screenshots /tmp/openbook-shelf
"""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import hashlib
import os
from pathlib import Path
from threading import Thread
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import expect, sync_playwright


def book(id_, title, author, tags, source, local=False, public=True):
    return dict(id=id_, title=title, author=author, public_tags=tags,
                public_source=source, color={"one": 0, "two": 1, "three": 2, "four": 3}.get(id_, 0), count=4, start="C001",
                edition="V1", editions=["V1"], local=local, public=public)


BOOKS = [
    book("one", "山谷来信", "雨声", ["文学"], "公开书库"),
    book("two", "哲学导论", "山谷来信", ["哲学"], "公开书库"),
    book("three", "陌生的远方", "他人", ["旅行"], "共同翻译"),
    book("four", "艺术的故事", "画家", ["艺术"], "开放阅读"),
    book("local", "本地书", "我", ["文学"], "本地", local=True),
]
BOOKS[0].update(source_language="en",translation_languages=["zh"])
BOOKS[1].update(source_language="fr",translation_languages=["zh"])
BOOKS[2].update(source_language="ja",translation_languages=["en"])
APP = Path(__file__).resolve().parents[1]
SEARCH_CATALOG = "https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json"
SEARCH_SOURCE = {"id": hashlib.sha256(SEARCH_CATALOG.encode()).hexdigest(),
                 "name": "检索测试书库", "kind": "official", "url": SEARCH_CATALOG}


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        url = urlsplit(self.path)
        if url.path.startswith("/api/"):
            payload = {
                # The Rust server advertises library_downloads when it lists
                # personal copies. A site-only shelf only reads browser copies.
                "/api/books": {"admin": False, "personal_local": True, "library_downloads": True, "books": BOOKS},
                "/api/public-sources": [SEARCH_SOURCE],
                "/api/libraries": {"sources": [], "copies": []},
                "/api/search/status": {"enabled": True, "ready": False},
                "/api/search": {"matched_book_ids": ["three", "unlisted", "local"]},
            }.get(url.path, {})
            query = parse_qs(url.query)
            if url.path == '/api/search' and query.get('field') == ['content']:
                match = 'two' if query.get('mode') == ['exact'] else 'three'
                payload = {'matched_book_ids': [match], 'hits': [dict(book_id=match,chapter_id='C002',block_id='P003')]}
                if match == 'three' and query.get('q') == ['索引正在准备']:
                    payload = {'matched_book_ids': [], 'hits': [], 'index_status': {'ready': False}}
            data = json.dumps(payload, ensure_ascii=False).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        else:
            if url.path == "/":
                self.path = "/web/index.html"
            super().do_GET()


def exercise(browser, origin, width, screenshots=None):
    page = browser.new_page(viewport={"width": width, "height": 800},
                            service_workers="block")
    try:
        requests = []
        page.on("request", lambda r: requests.append(r.url) if "/api/search" in r.url else None)
        # This fixture isolates site search; the transport matrix independently
        # exercises real catalog content and failure fallback. Never mix live
        # GitHub books into the fixed search corpus.
        page.route(SEARCH_CATALOG, lambda route: route.fulfill(
            json={"schema": 1, "books": []},
            headers={"Access-Control-Allow-Origin": "*"}))
        page.goto(origin)
        account = page.locator("#account")
        expect(account).to_have_text("登录")
        account.click()
        login = page.locator("#login")
        expect(login).to_be_visible()
        expect(login.locator(".dlgTitle b")).to_have_text("登录")
        expect(login.locator("#password")).to_have_attribute("placeholder", "管理员密码")
        login.locator("[data-close]").click()
        expect(login).not_to_be_visible()
        page.locator('#shelves [data-shelf="catalog"]').click()
        grid = page.locator("#grid")
        expect(grid.locator(".card")).to_have_count(4)
        panel = page.locator(".search-options")
        search = page.locator("#search")
        summary = page.locator("#advancedSearch > summary")
        scope = page.locator("#searchField")
        semantic = page.locator("#semanticSearch")
        expect(panel).not_to_be_visible()
        assert search.evaluate("(el) => el.getBoundingClientRect().right") < summary.bounding_box()["x"] + 1
        if screenshots:
            page.screenshot(path=screenshots / f"shelf-{width}-closed.png")
        initial_grid_y = grid.bounding_box()["y"]
        summary.focus()
        page.keyboard.press("Enter")
        expect(panel).to_be_visible()
        area = page.locator(".shelf-search").bounding_box()
        filters = panel.bounding_box()
        cover = grid.bounding_box()
        assert abs(filters["x"] - area["x"]) <= 1 and abs(filters["width"] - area["width"]) <= 1
        assert abs(cover["y"] - initial_grid_y) <= 1
        assert filters["y"] >= 0 and filters["y"] + filters["height"] <= 800
        assert filters["y"] + filters["height"] <= area["y"] or filters["y"] >= area["y"] + area["height"]
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
        page.locator("#shelf").evaluate("(el) => { el.style.paddingTop = '340px'; window.dispatchEvent(new Event('resize')) }")
        expect(page.locator("#advancedSearch")).to_have_attribute("data-placement", "above")
        assert panel.bounding_box()["y"] + panel.bounding_box()["height"] <= summary.bounding_box()["y"]
        page.locator("#shelf").evaluate("(el) => { el.style.paddingTop = ''; window.dispatchEvent(new Event('resize')) }")
        if screenshots:
            summary.blur()
            page.screenshot(path=screenshots / f"shelf-{width}-open.png")
        search.fill("山谷来信")
        expect(grid.locator(".card")).to_have_count(2)
        scope.select_option("title")
        expect(grid.locator(".card")).to_have_count(1)
        expect(grid.locator(".card h3")).to_have_text("山谷来信")
        scope.select_option("author")
        expect(grid.locator(".card h3")).to_have_text("哲学导论")
        scope.select_option("tags")
        search.fill("文学")
        expect(grid.locator(".card h3")).to_have_text("山谷来信")
        scope.select_option("source")
        search.fill("共同翻译")
        expect(grid.locator(".card h3")).to_have_text("陌生的远方")
        assert not requests
        scope.select_option("title")
        search.fill("山谷来信")
        semantic.focus()
        page.keyboard.press("Space")
        expect(semantic).to_be_checked()
        page.wait_for_timeout(420)
        assert not requests
        scope.select_option("all")
        expect(grid.locator(".card")).to_have_count(3)
        assert "艺术的故事" not in grid.inner_text() and "本地书" not in grid.inner_text()
        assert any("/api/search?" in url for url in requests)
        language=page.locator("#searchLanguage")
        language.select_option("zh")
        page.wait_for_timeout(420)
        expect(grid.locator(".card")).to_have_count(2)
        assert "陌生的远方" not in grid.inner_text()
        language.select_option("ja")
        expect(grid.locator(".card h3")).to_have_text("陌生的远方")
        summary.click()
        expect(grid.locator(".card h3")).to_have_text("陌生的远方")
        expect(summary).to_contain_text("日")
        summary.click()
        language.select_option("")
        expect(grid.locator(".card")).to_have_count(3)
        first_card=grid.locator(".card").first.element_handle()
        summary.click()
        expect(panel).not_to_be_visible()
        expect(grid.locator(".card")).to_have_count(3)
        assert first_card.evaluate("el=>el.isConnected")
        page.locator("#clearFilters").click()
        expect(search).to_have_value("山谷来信")
        expect(grid.locator(".card")).to_have_count(2)
        requests.clear()
        search.fill("远方")
        page.wait_for_timeout(420)
        assert not requests
        summary.click()
        expect(panel).to_be_visible()
        expect(scope).to_have_value("all")
        expect(semantic).not_to_be_checked()
        semantic.check()
        search.fill('只有正文可以匹配')
        scope.select_option('content')
        expect(grid.locator('.card h3')).to_have_text('陌生的远方')
        expect(grid.locator('.book-link')).to_have_attribute('href','#/read/three/C002/~public/P003')
        requests.clear()
        search.fill('索引正在准备')
        expect(grid.locator('.card h3')).to_have_text('哲学导论')
        assert [parse_qs(urlsplit(url).query)['mode'][0] for url in requests if '/api/search?' in url] == ['semantic', 'exact']
        search.fill('只有正文可以匹配')
        semantic.uncheck()
        expect(grid.locator('.card h3')).to_have_text('哲学导论')
        expect(grid.locator('.book-link')).to_have_attribute('href','#/read/two/C002/~public/P003')
        assert any('mode=exact' in url and 'field=content' in url for url in requests)
        scope.select_option('all')
        # Switching to the private shelf prevents a semantic request.
        page.locator('#shelves [data-shelf="local"]').click()
        requests.clear()
        search.fill("本地")
        expect(grid.locator(".card")).to_have_count(1)
        page.wait_for_timeout(420)
        assert not requests

        # Real theme CSS, no clones of UI elements.
        for theme in ("dark-theme", "eink-mode"):
            page.evaluate("(theme) => {document.documentElement.classList.remove('dark-theme','eink-mode');document.documentElement.classList.add(theme)}", theme)
            expect(panel).to_be_visible()
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
            if screenshots:
                page.screenshot(path=screenshots / f"shelf-{width}-{theme}.png")
    finally:
        page.close()


def exercise_favorites(browser, origin):
    page = browser.new_page(viewport={"width": 390, "height": 800}, service_workers="block")
    try:
        downloaded = [book("r" + "a" * 64, "暂存书", "读者", [], "公版书库", local=True)]
        page.route("**/api/books", lambda route: route.fulfill(
            json={"admin": False, "personal_local": True, "books": downloaded, "library_downloads": True},
        ))
        page.goto(origin)
        page.locator('#shelves [data-shelf="local"]').click()
        original=page.locator('#grid .card').first.element_handle()
        page.get_by_role("button", name="暂存书 · 收藏", exact=True).click()
        assert original.evaluate("el=>el.isConnected")
        expect(page.get_by_role("button", name="暂存书 · 取消收藏", exact=True)).to_be_focused()
        downloaded.clear()
        page.reload()
        expect(page.locator('#shelves [data-shelf="favorites"]')).to_have_count(0)
        shelf = page.locator('#shelves [data-shelf="local"]')
        expect(shelf).to_be_visible()
        shelf.click()
        card = page.locator("#grid .card")
        expect(card).to_have_count(0)
        page.locator('#privateFolders [data-folder=stars]').click()
        expect(card).to_have_count(1)
        expect(card).to_contain_text("副本暂不可用")
        expect(card.get_by_role("button", name="已下载")).to_have_count(0)
        expect(card.locator("a.book-link")).to_have_count(0)
        # Missing storage may mean a revoked folder, not a remote origin.
        # Recover only through the existing library manager; do not fetch
        # a guessed catalog or remove the remembered chapter automatically.
        book_id="r" + "a" * 64
        page.evaluate("id=>localStorage.setItem('obl.chapter.'+id,'C003')",book_id)
        touched=[]
        page.on("request",lambda req:touched.append((req.method,req.url)))
        card.get_by_role("button", name="暂存书 · 找回副本", exact=True).click()
        dialog=page.locator("#sourcesDialog")
        expect(dialog).to_be_visible()
        expect(dialog.locator("#privateImportTitle")).to_be_visible()
        dialog.locator("#closeSources").click()
        expect(dialog).to_be_hidden()
        assert page.evaluate("id=>localStorage.getItem('obl.chapter.'+id)",book_id)=="C003"
        assert not any(method!="GET" or "/api/book/" in url or "catalog.json" in url for method,url in touched),touched
        card.get_by_role("button", name="暂存书 · 取消收藏", exact=True).click()
        expect(page.locator('#shelves [data-shelf="catalog"]')).to_be_visible()
        expect(card).to_have_count(0)
    finally:
        page.close()



def exercise_public_admin(browser, origin):
    page = browser.new_page(viewport={"width": 390, "height": 800}, service_workers="block")
    try:
        page.route("**/api/books", lambda route: route.fulfill(
            json={"admin": True, "personal_local": True, "books": BOOKS}))
        page.route(SEARCH_CATALOG, lambda route: route.fulfill(
            json={"schema": 1, "books": []}, headers={"Access-Control-Allow-Origin": "*"}))
        page.route("**/api/public-sources/manage", lambda route: route.fulfill(
            json={"sources":[{"id":"a"*64,"name":"测试分仓","category":"艺术","description":"公开测试","status":"active"}]}))
        page.goto(origin)
        expect(page.locator("#account")).to_have_text("退出管理")
        page.locator('#shelves [data-shelf="catalog"]').click()
        page.locator("#advancedSearch > summary").click()
        management=page.locator("#publicSourceAdmin")
        expect(management).to_be_visible()
        management.locator("summary").click()
        expect(management.get_by_role("button", name="测试分仓 · 停用")).to_be_visible()
        page.locator('#shelves [data-shelf="local"]').click()
        expect(management).to_be_hidden()
        page.locator('#shelves [data-shelf="catalog"]').click()
        expect(management).to_be_visible()
    finally:
        page.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    if args.screenshots:
        args.screenshots.mkdir(exist_ok=True, parents=True)
    server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Handler, directory=APP))
    Thread(target=server.serve_forever, daemon=True).start()
    try:
        with sync_playwright() as automation:
            browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"), args=["--no-sandbox"])
            for width in (320, 390, 1440):
                exercise(browser, f"http://127.0.0.1:{server.server_port}/", width, args.screenshots)
                print(f"PASS shelf controls, scope filtering, semantic opt-in, themes and {width}px layout")
            exercise_favorites(browser, f"http://127.0.0.1:{server.server_port}/")
            print("PASS favorites stay visible after the final download is removed")
            exercise_public_admin(browser, f"http://127.0.0.1:{server.server_port}/")
            print("PASS public management is only shown on the public shelf")
            browser.close()
    finally:
        server.shutdown()
