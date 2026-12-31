"""Run using python -m pip install playwright; playwright install chromium.
Set OPENBOOK_CHROMIUM to an existing Chromium executable when needed.
"""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from zipfile import ZipFile
from urllib.request import urlopen

from browser_parity import choose_view, open_advanced
from playwright.sync_api import expect, sync_playwright

APP = Path(__file__).resolve().parents[1]
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from http.client import HTTPConnection
from threading import Thread
from contextlib import contextmanager


@contextmanager
def fault_proxy(port, data):
    """Forward real Rust HTTP; selectively fail one chapter to test cache atomicity."""
    class Proxy(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass
        def forward(self):
            if self.path == "/offline-worker.js" and (data/"fail-registration").exists():
                self.send_response(503); self.send_header("Content-Length","0"); self.end_headers()
                return
            if self.path.startswith("/web/"):
                with (data/"asset-requests.txt").open("a") as out:
                    out.write(self.path+"\n")
                if self.path.startswith("/web/word.js") and (data/"fail-export-module").exists():
                    self.send_response(503); self.send_header("Content-Length","0"); self.end_headers()
                    return
            if self.path.startswith("/api/book/test/chapter/"):
                with (data/"requests.txt").open("a") as out:
                    out.write(self.path.rsplit("/",1)[-1]+"\n")
                if self.path.endswith("/C002") and (data/"interrupt").exists():
                    self.send_response(503); self.send_header("Content-Length","0"); self.end_headers()
                    return
            upstream = data / "switch-to-port"
            conn=HTTPConnection("127.0.0.1",int(upstream.read_text()) if upstream.exists() else port,timeout=10)
            try:
                length=int(self.headers.get("Content-Length",0))
                body=self.rfile.read(length) if length else None
                headers={k:v for k,v in self.headers.items() if k.lower() not in ("host","connection")}
                conn.request(self.command,self.path,body=body,headers=headers)
                response=conn.getresponse(); payload=response.read()
                self.send_response(response.status)
                for k,v in response.getheaders():
                    if k.lower() not in ("content-length","transfer-encoding","connection"):
                        self.send_header(k,v)
                self.send_header("Content-Length",str(len(payload)));self.end_headers()
                self.wfile.write(payload)
            finally:
                conn.close()
        do_GET=do_POST=do_PATCH=do_PUT=do_DELETE=forward
    server=ThreadingHTTPServer(("127.0.0.1",0),Proxy)
    worker=Thread(target=server.serve_forever,daemon=True);worker.start()
    try:
        yield f"http://127.0.0.1:{server.server_port}"
    finally:
        server.shutdown();server.server_close();worker.join()


class OfflineBrowser(unittest.TestCase):
    def assert_export(self, page, bilingual):
        page.get_by_role("button", name="更多", exact=True).click()
        page.get_by_role("button", name="导出 Word", exact=True).click()
        label = "双语对照" if bilingual else "当前译本"
        with page.expect_download(timeout=15000) as result:
            page.get_by_role("button", name=label, exact=True).click()
        download = result.value
        self.assertEqual(download.suggested_filename, f"离线测试书_{label}_V1.docx")
        with ZipFile(download.path()) as package:
            self.assertIsNone(package.testzip())
            doc = package.read("word/document.xml").decode()
            for chapter in ("C001", "C002", "C003"):
                self.assertIn(chapter + " 原始译文", doc)
            self.assertEqual("Read this paragraph" in doc, bilingual)
            self.assertIn("word/media/1.png", package.namelist())

    def test_direct_reader_does_not_offer_unsupported_offline_save(self):
        from contract import account_fixture, direct_fixture, PASSWORD, server
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            root = Path(tmp)
            books, book_id, _ = direct_fixture(root)
            account_fixture(root)
            with server(root, root, binary, direct=books) as port:
                origin = f"http://127.0.0.1:{port}"
                browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"),
                                                     args=["--no-sandbox"])
                page = browser.new_page()
                target = page.locator("#grid .card").filter(has_text="双语书")
                page.goto(origin)
                target.wait_for()
                self.assertEqual(page.request.get(origin+"/api/offline/book/"+book_id).status, 404)
                self.assertEqual(page.get_by_role("button", name="双语书 · 保存离线").count(), 0)
                self.assertTrue(page.request.get(origin+"/api/books").json()["direct_view"])
                self.assertEqual(page.request.post(origin+"/api/login", headers={"X-OBL":"1"},
                                                   data={"password": PASSWORD}).status, 200)
                page.reload()
                target.wait_for()
                self.assertEqual(page.locator("#grid .publish").count(), 0)
                target.locator("a").click()
                page.locator("#content p").first.wait_for()
                choose_view(page, 'desk')
                page.get_by_role("button", name="更多", exact=True).click()
                for selector in ("#publishEdit", "#reviewContribution"):
                    self.assertFalse(page.locator(selector).is_visible())
                self.assertTrue(page.locator("#exportWord").is_visible())
                browser.close()

    def test_site_book_saved_to_directory_without_cached_copy(self):
        from browser_parity import create_offline_fixture, IMAGE
        from contract import server
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            root = Path(tmp)
            create_offline_fixture(root)
            with server(root, root, binary) as port, fault_proxy(port,root) as origin:
                browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"), args=["--no-sandbox"])
                page = browser.new_page()
                page.set_default_timeout(6500)
                page.goto(origin)
                page.locator("#grid .card").first.wait_for()
                page.evaluate("""async()=>{
                    const dir=await (await navigator.storage.getDirectory()).getDirectoryHandle('Books',{create:true});
                    await (await browserApi()).setDirectory(dir);
                    await route();
                }""")
                save=page.get_by_role("button", name="离线测试书 · 存到书库")
                (root/"interrupt").touch()
                save.click()
                expect(page.locator("#notice")).to_contain_text("未取到全部章节")
                self.assertEqual(page.evaluate("async()=>Array.fromAsync((await browserApi()).captureDestination().handle.keys())"),[])
                (root/"interrupt").unlink()
                save.click()
                page.get_by_role("button", name="离线测试书 · 阅读",exact=True).wait_for()
                self.assertEqual(page.evaluate("()=>OpenBookOffline.send('list')"), [])
                result=page.evaluate("""async()=>{
                    const dir=(await browserApi()).captureDestination().handle;
                    const entries=await Array.fromAsync(dir.values());
                    const manifest=await (await (await entries[0].getFileHandle('manifest.json')).getFile()).text();
                    return [entries.length,JSON.parse(manifest)];
                }""")
                self.assertEqual(result[0],1)
                self.assertEqual(result[1]['chapters'],['C001','C002','C003'])
                paths={item['path'] for item in result[1]['files']}
                self.assertTrue({'数据/资源/封面.png','数据/资源/'+IMAGE,'数据/原文/C001.json','数据/译文/zh/V1/C002.json'}<=paths)
                page.context.set_offline(True)
                page.get_by_role("button",name="离线测试书 · 阅读",exact=True).click()
                expect(page.locator("#content")).to_contain_text("原始译文")
                page.reload(wait_until="domcontentloaded")
                expect(page.locator("#content")).to_contain_text("原始译文")
                self.assertEqual(page.evaluate("async()=>(await api('book/test')).toc[1].title"),"C002")
                browser.close()

    def test_remove_offline_snapshot_from_private_shelf_retains_favorite(self):
        from browser_parity import create_offline_fixture
        from contract import server
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            root = Path(tmp)
            create_offline_fixture(root)
            with server(root, root, binary) as port:
                origin = f"http://127.0.0.1:{port}"
                browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"),
                                                     args=["--no-sandbox"])
                context = browser.new_context()
                page = context.new_page()
                page.goto(origin)
                target = page.locator("#grid .card").filter(has_text="离线测试书")
                page.get_by_role("button", name="离线测试书 · 保存离线").click()
                page.get_by_text("已离线保存", exact=True).wait_for()
                target.get_by_role("button", name="离线测试书 · 收藏", exact=True).click()
                page.locator('#shelves [data-shelf="local"]').click()
                page.evaluate("()=>localStorage.setItem('obl.chapter.test','C002')")
                context.set_offline(True)
                page.reload(wait_until="domcontentloaded")
                remove = target.get_by_role("button", name="离线测试书 · 移除离线副本", exact=True)
                remove.wait_for()
                remove.click()
                # Refresh the real snapshot list after removal. Preserve
                # the favorite and prior reading position independently.
                expect(target).to_have_count(0)
                page.locator('#privateFolders [data-folder=stars]').click()
                expect(target).to_contain_text("未下载")
                expect(remove).to_have_count(0)
                expect(target.get_by_role("button", name="离线测试书 · 取消收藏", exact=True)).to_be_visible()
                self.assertEqual(page.evaluate("()=>OpenBookOffline.send('list')"), [])
                self.assertEqual(page.evaluate("()=>localStorage.getItem('obl.chapter.test')"), "C002")
                browser.close()

    def test_switch_to_direct_preserves_drafts_not_old_site_shelf(self):
        from browser_parity import create_offline_fixture
        from contract import direct_fixture, server
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            root = Path(tmp)
            site = root / "site"
            create_offline_fixture(site)
            books, _, _ = direct_fixture(root)
            with server(root, site, binary) as site_port, server(root, root, binary, direct=books) as direct_port, \
                    fault_proxy(site_port, root) as origin:
                browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"),
                                                     args=["--no-sandbox"])
                context = browser.new_context()
                page = context.new_page()
                page.goto(origin)
                page.get_by_role("button",name="离线测试书 · 保存离线").click()
                page.get_by_text("已离线保存",exact=True).wait_for()
                draft = 'obl.edits.1.["test","V1"]'
                page.evaluate("k=>localStorage.setItem(k,'test draft')",draft)
                (root / "switch-to-port").write_text(str(direct_port))
                page.reload()
                page.get_by_role("heading",name="双语书").wait_for()
                self.assertEqual(page.evaluate("()=>OpenBookOffline.send('list')"), [])
                context.set_offline(True)
                page.reload()
                page.locator("#empty").wait_for()
                self.assertEqual(page.locator("#grid .card").count(), 0)
                self.assertEqual(page.evaluate("k=>localStorage.getItem(k)",draft),"test draft")
                browser.close()

    def test_save_retries_worker_registration_without_reload(self):
        from browser_parity import create_offline_fixture
        from contract import server
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            root = Path(tmp)
            create_offline_fixture(root)
            outage = root / "fail-registration"
            outage.touch()
            with server(root, root, binary) as port, fault_proxy(port, root) as origin:
                browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"),
                                                     args=["--no-sandbox"])
                page = browser.new_page()
                page.goto(origin)
                save = page.get_by_role("button", name="离线测试书 · 保存离线")
                save.click()
                page.locator("#notice").wait_for()
                self.assertFalse(page.get_by_text("已离线保存", exact=True).count())
                outage.unlink()
                save.click()  # same tab, no page reload
                page.get_by_text("已离线保存", exact=True).wait_for(timeout=10000)
                page.context.set_offline(True)
                page.goto(origin + "/#/read/test/C001")
                page.locator("#content p").first.wait_for()
                self.assertIn("C001", page.locator("#content").inner_text())
                browser.close()

    def test_offline_word_and_shell_upgrade(self):
        from browser_parity import create_offline_fixture
        from contract import server
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            root = Path(tmp)
            create_offline_fixture(root)
            with server(root, root, binary) as port, fault_proxy(port, root) as origin:
                browser = automation.chromium.launch(executable_path=os.getenv("OPENBOOK_CHROMIUM"),
                                                     args=["--no-sandbox"])
                context = browser.new_context(viewport={"width": 420, "height": 780})
                page = context.new_page()
                page.goto(origin)
                page.get_by_role("button", name="离线测试书 · 保存离线").click()
                page.get_by_text("已离线保存", exact=True).wait_for()
                context.set_offline(True)
                page.goto(origin + "/#/read/test/C001")
                page.locator("#content p").first.wait_for()
                choose_view(page, "desk")
                self.assert_export(page, True)

                # Model a previously saved reader shell missing its lazy Word writer.
                # An interrupted repair must keep that shell readable.
                writer = page.locator("#exportWord").get_attribute("data-offline-module")
                self.assertTrue(page.evaluate("""async path => {
                    const shell = (await caches.keys()).find(n => n.includes(':shell:'));
                    return (await caches.open(shell)).delete(path);
                }""", writer))
                context.set_offline(False)
                failed = root / "fail-export-module"
                failed.touch()
                error = page.evaluate("""() => OpenBookOffline.send('refresh',{id:'test'})
                                    .then(() => '', e => e.message)""")
                self.assertIn("无法完整保存", error)
                context.set_offline(True)
                page.reload()
                page.locator("#content p").first.wait_for()
                self.assertIn("原始译文", page.locator("#content").inner_text())

                # Same book revision: upgrade without removing/resaving the book.
                context.set_offline(False)
                failed.unlink()
                refresh = "() => OpenBookOffline.send('refresh',{id:'test'})"
                self.assertTrue(page.evaluate(refresh)["unchanged"])
                assets = root / "asset-requests.txt"
                assets.write_text("")
                self.assertTrue(page.evaluate(refresh)["unchanged"])
                self.assertEqual(assets.read_text(), "")  # healthy shell: no JS/CSS redownloads

                # A new desktop tab cannot reuse the mobile page's JS module instance.
                page.close()
                page = context.new_page()
                page.set_viewport_size({"width": 1280, "height": 800})
                context.set_offline(True)
                page.goto(origin + "/#/read/test/C002")
                page.locator("#content p").first.wait_for()
                choose_view(page, 'desk')
                self.assert_export(page, False)
                # Mode links are supported reader entry points, including cold navigation offline.
                for mode, chapter in (("pure", "C001"), ("desk", "C003"), ("parallel", "C002")):
                    page.goto(f"{origin}/?mode={mode}#/read/test/{chapter}")
                    page.locator("#content p").first.wait_for()
                    self.assertEqual(page.locator("body").get_attribute("data-view"), mode)
                    self.assertIn(chapter, page.locator("#content").inner_text())
                browser.close()

    def test_offline_reader_and_atomic_refresh(self):
        from browser_parity import create_offline_fixture
        from contract import server
        binary=Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            data=Path(tmp);create_offline_fixture(data)
            with server(data,data,binary) as port, fault_proxy(port,data) as origin:
                self.exercise(automation,origin,data)

    def exercise(self, automation, origin, data):
        browser = automation.chromium.launch(
            executable_path=os.getenv("OPENBOOK_CHROMIUM"),
            args=["--no-sandbox"])
        context = browser.new_context(viewport={"width": 420, "height": 780})
        page = context.new_page()
        page.on("pageerror", lambda e: print("page error:", e))
        page.goto(origin)
        page.get_by_role("button", name="离线测试书 · 保存离线").click()
        page.get_by_text("已离线保存", exact=True).wait_for()
        result = page.request.get(origin + "/api/offline/book/test")
        self.assertEqual(result.status, 200)
        first = result.json()
        self.assertEqual(len(first["files"]), 6)
        asset = next(path for path in first["files"] if "/image/" in path)
        self.assertEqual(page.request.get(origin + asset).status, 200)
        self.assertEqual(page.request.get(origin + "/api/offline/book/private").status, 404)
        admin = context.request.post(origin + "/api/login", headers={"X-OBL": "1"},
                                     data={"password": "offline-regression-fixture"})
        self.assertEqual(admin.status, 200)
        self.assertEqual(page.request.get(origin + "/api/offline/book/private").status, 404)
        # The browser reads on its normal entry point, not via an internal cache shim.
        page.goto(origin + "/#/read/test/C001")
        page.locator("#content p").first.wait_for()
        wrap = page.locator("#reader-wrap")
        wrap.evaluate("(element) => element.scrollTop = 1400")
        chapter_key = 'reader.position.["test","V1","C001"]'
        page.wait_for_function("key => JSON.parse(localStorage.getItem(key))?.y >= 1000", arg=chapter_key)
        context.set_offline(True)
        page.reload(wait_until="domcontentloaded")
        page.locator("#content p").first.wait_for()
        page.wait_for_function("() => document.querySelector('#reader-wrap').scrollTop >= 1000")
        self.assertEqual(page.evaluate("(async()=>await (await fetch('/api/books')).json())()")["admin"], False)
        self.assertEqual([item["id"] for item in page.evaluate("(async()=>await (await fetch('/api/books')).json())()")["books"]], ["test"])
        self.assertEqual(page.evaluate("(async(path) => (await fetch(path)).status)", asset), 200)
        self.assertEqual(page.evaluate("(async() => (await fetch('/api/book/test/cover')).status)"), 200)
        self.assertIn("原始译文", page.locator("#content").inner_text())
        context.set_offline(False)

        for chapter in ("C001", "C002"):
            file = data / "books/test/数据/译文/zh/V1" / (chapter + ".json")
            values = json.loads(file.read_text())
            values[chapter + "-P001"] = "更新版本"
            file.write_text(json.dumps(values, ensure_ascii=False))
        interrupted = data / "interrupt"
        interrupted.touch()
        checks = data / "requests.txt"
        checks.write_text("")
        update = page.evaluate("""async () => {
            try { return await OpenBookOffline.send('refresh',{id:'test'}); }
            catch(error) { return error.message }
        }""")
        self.assertIn("保留", update)
        self.assertIn("C001", checks.read_text())
        self.assertIn("C002", checks.read_text())
        self.assertNotIn("C003", checks.read_text())
        context.set_offline(True)
        page.reload(wait_until="domcontentloaded")
        page.locator("#content p").first.wait_for()
        self.assertNotIn("更新版本", page.locator("#content").inner_text())
        context.set_offline(False)
        interrupted.unlink()
        checks.write_text("")
        update = page.evaluate("() => OpenBookOffline.send('refresh',{id:'test'})")
        self.assertTrue(update["saved"])
        self.assertNotIn("C003", checks.read_text())
        context.set_offline(True)
        page.reload(wait_until="domcontentloaded")
        page.locator("#content p").first.wait_for()
        self.assertIn("更新版本", page.locator("#content").inner_text())
        context.set_offline(False)
        removed = page.evaluate("() => OpenBookOffline.send('remove',{id:'test'})")
        self.assertFalse(removed["saved"])
        self.assertEqual(page.evaluate("() => OpenBookOffline.send('list')"), [])
        self.assertTrue(page.evaluate("() => OpenBookOffline.send('save',{id:'test'})")["saved"])
        unpublished = page.request.put(origin + "/api/book/test", headers={"X-OBL": "1"}, data={"public": False})
        self.assertEqual(unpublished.status, 200)
        self.assertFalse(page.evaluate("() => OpenBookOffline.send('refresh',{id:'test'})")["saved"])
        self.assertEqual(page.evaluate("() => OpenBookOffline.send('list')"), [])
        browser.close()


if __name__ == "__main__":
    unittest.main()
