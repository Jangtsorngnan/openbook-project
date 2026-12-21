"""Browser smoke for stale-book actions during hash navigation."""
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright

APP = Path(__file__).resolve().parents[1]


class ReaderNavigation(unittest.TestCase):
    def test_old_reader_is_inert_until_navigation_settles(self):
        with tempfile.TemporaryDirectory() as temporary, sync_playwright() as automation:
            env = {**os.environ, "OBL_DATA": temporary, "OBL_BOOKS_DIR": ""}
            subprocess.run(
                [sys.executable, "-c", "from app import ROOT,import_book; "
                 "import_book(ROOT/'demo','first','第一本','作者','V1',public=True); "
                 "import_book(ROOT/'demo','second','第二本','作者','V1',public=True)"],
                cwd=APP, env=env, check=True,
            )
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
            origin = f"http://127.0.0.1:{port}"
            server = subprocess.Popen(
                [sys.executable, "library.py", "serve", "--site-only", "--port", str(port)],
                cwd=APP, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            try:
                for _ in range(100):
                    try:
                        with urlopen(origin, timeout=1):
                            break
                    except OSError:
                        time.sleep(.05)
                else:
                    self.fail("书库启动失败")
                self.exercise(automation, origin)
            finally:
                server.terminate()
                server.wait(timeout=10)

    def exercise(self, automation, origin):
        browser = automation.chromium.launch(
            executable_path=os.environ.get("OPENBOOK_CHROMIUM"), args=["--no-sandbox"])
        page = browser.new_page(service_workers="block", viewport={"width":1280,"height":800})
        root = page.locator("#reader")
        pending = []
        page.route("**/api/book/second", lambda request: pending.append(request))
        page.goto(origin + "/?mode=desk#/read/first/C001")
        expect(page).to_have_title("第一本 · OpenBook Project")
        draft = page.locator("#content .blk[contenteditable=true]").first
        draft.fill("第一本未保存")
        page.evaluate("location.hash='#/read/second/C001'")
        expect(root).to_have_attribute("aria-busy","true")
        expect(page).to_have_title("第一本 · OpenBook Project")
        self.assertTrue(root.evaluate("el => el.inert"))
        self.assertFalse(draft.evaluate("el => el === document.activeElement"))
        self.assertEqual(len(pending),1)
        delayed = pending.pop()
        delayed.fulfill(status=503, json={"detail":"慢跳转失败"})
        expect(page.get_by_text("慢跳转失败", exact=True)).to_be_visible()
        expect(root).not_to_have_attribute("aria-busy","true")
        expect(page).to_have_url(origin + "/?mode=desk#/read/first/C001")
        self.assertFalse(root.evaluate("el => el.inert"))
        expect(draft).to_have_text("第一本未保存")

        page.evaluate("location.hash='#/read/second/C001'")
        expect(root).to_have_attribute("aria-busy","true")
        self.assertTrue(root.evaluate("el => el.inert"))
        self.assertEqual(len(pending),1)
        pending.pop().continue_()
        expect(page).to_have_title("第二本 · OpenBook Project")
        expect(root).not_to_have_attribute("aria-busy","true")
        self.assertFalse(root.evaluate("el => el.inert"))
        expect(page.locator("#content")).not_to_contain_text("第一本未保存")
        browser.close()


if __name__ == "__main__":
    unittest.main()
