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
from urllib.request import urlopen

from playwright.sync_api import sync_playwright

APP = Path(__file__).resolve().parents[1]
FIXTURE = '''
from pathlib import Path
import base64
import os
from app import app, DATA, import_book, save, set_password
from fastapi.responses import Response
import uvicorn

root = DATA / "fixture"
assets = root/"数据/资源"
assets.mkdir(parents=True)
png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVQIHWP4DwABBAEAmrcf0gAAAABJRU5ErkJggg==")
(assets/"例图.png").write_bytes(png)
(assets/"封面.png").write_bytes(png)
for chapter in ("C001", "C002", "C003"):
    rows = [{"id":f"{chapter}-P{i:03}", "kind":"paragraph", "text":("Read this paragraph " + str(i) + ". ")*18} for i in range(1, 31)]
    save(root/"数据/原文"/(chapter+".json"), rows)
    save(root/"数据/V1"/(chapter+".json"), {row["id"]:chapter+" 原始译文。"*30 for row in rows})
    if chapter == "C001":
        save(root/"数据/原文"/(chapter+".json"), rows + [
            {"id":"C001-figure", "kind":"figure", "text":"图", "asset":"数据/资源/例图.png"}])
import_book(root, "test", "离线测试书", "作者", "V1", public=True)
import_book(root, "private", "未公开测试书", "作者", "V1")
set_password("offline-regression-fixture")

@app.middleware("http")
async def record_reads(req, next):
    if req.url.path.startswith("/api/book/test/chapter/"):
        with (DATA/"requests.txt").open("a") as out:
            out.write(req.url.path.rsplit("/", 1)[-1] + "\\n")
        if req.url.path.endswith("/C002") and (DATA/"interrupt").exists():
            return Response(status_code=503)
    return await next(req)

uvicorn.run(app, host="127.0.0.1", port=int(os.environ["OBL_TEST_PORT"]), log_level="error")
'''


class OfflineBrowser(unittest.TestCase):
    def test_offline_reader_and_atomic_refresh(self):
        with tempfile.TemporaryDirectory() as tmp, sync_playwright() as automation:
            data = Path(tmp)
            with socket.socket() as port_hint:
                port_hint.bind(("127.0.0.1", 0))
                port = port_hint.getsockname()[1]
            server = subprocess.Popen([sys.executable, "-c", FIXTURE], cwd=APP,
                                      env=dict(os.environ, OBL_DATA=tmp, OBL_TEST_PORT=str(port)))
            origin = f"http://127.0.0.1:{port}"
            try:
                for _ in range(100):
                    try:
                        if urlopen(origin, timeout=.25).status == 200:
                            break
                    except OSError:
                        if server.poll() is not None:
                            self.fail(f"test server exited: {server.returncode}")
                        time.sleep(.08)
                self.exercise(automation, origin, data)
            finally:
                server.terminate()
                server.wait(timeout=10)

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
            file = data / "books/test/数据/V1" / (chapter + ".json")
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
