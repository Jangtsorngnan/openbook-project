"""Run directly or with unittest discovery from the repository root."""
import base64
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.request

APP = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(APP))

from core.contributions import FORMAT, preflight, read

PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGNkaGBgYGBgYmBgYGBgAAAGKgCE5tEtPAAAAABJRU5ErkJggg==")
ORIGINAL = "a"*32 + ".png"


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data,ensure_ascii=False),encoding="utf8")


class Contributions(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.data = Path(self.tmp.name)
        self.book = self.data/"books"/"exchange-demo"
        for name in ("exchange-demo","other-demo"):
            book = self.data/"books"/name
            write(book/"book.json", {
                "id":name,"title":name,"author":"","public":True,"edition":"V1",
                "start":"C001","color":0,"count":1,"toc":[{"id":"C001","title":"示例"}],
            })
            write(book/"数据/原文/C001.json", [
                {"id":"C001-P001","kind":"paragraph","text":"I read happily."},
                {"id":"C001-P002","kind":"paragraph","text":"I have a note [^C001-N001]."},
                {"id":"C001-F001","kind":"figure","text":"图一","image":ORIGINAL},
            ])
            write(book/"数据/V1/C001.json", {"C001-P001":"我读书。","C001-P002":"注码 [^C001-N001]。"})
            resource = book/"数据/资源"/ORIGINAL
            resource.parent.mkdir(parents=True)
            resource.write_bytes(PNG)

    def payload(self):
        return {"format":FORMAT+"2","book":{"id":"exchange-demo","edition":"V1"},"changes": [
            {"chapter":"C001","id":"C001-P001","previous":"我读书。","text":"我读得很开心。"},
        ],"images":[{"chapter":"C001","id":"C001-F001","original":ORIGINAL,"mime":"image/png",
                     "data":base64.b64encode(PNG).decode("ascii")}]}

    def snapshot(self):
        return {str(p.relative_to(self.data)):p.read_bytes() for p in self.data.rglob("*") if p.is_file()}

    def test_cli_mixed_patches_are_readonly_and_keep_three_values(self):
        payload=self.payload()
        payload["changes"].append({"chapter":"C001","id":"C001-P002","previous":"旧底本[^C001-N001]",
                                   "text":"我的改稿[^C001-N001]"})
        path=self.data/"draft.json"
        write(path,payload)
        before=self.snapshot()
        proc=subprocess.run([sys.executable,"-m","core.contributions",str(path),"--data",str(self.data)],
                            cwd=APP,text=True,capture_output=True)
        self.assertEqual(proc.returncode,2,proc.stderr)
        rows=json.loads(proc.stdout)["items"]
        self.assertEqual([x["status"] for x in rows],["ready","conflict","review"])
        self.assertEqual((rows[1]["previous"],rows[1]["current"],rows[1]["proposed"]),
                         ("旧底本[^C001-N001]","注码 [^C001-N001]。","我的改稿[^C001-N001]"))
        self.assertNotIn("data",rows[2])
        self.assertEqual(before,self.snapshot())

    def test_duplicate_base_mismatch_malformed_bitmap_and_unknown_rows(self):
        payload=self.payload()
        payload["changes"]+=payload["changes"]
        with self.assertRaisesRegex(ValueError,"重复"):
            preflight(self.data,payload)
        payload=self.payload()
        payload["book"]["edition"]="V2"
        with self.assertRaisesRegex(ValueError,"版次"):
            preflight(self.data,payload)
        payload=self.payload()
        payload["images"][0]["data"]="PHN2Zy8+"
        with self.assertRaisesRegex(ValueError,"类型"):
            preflight(self.data,payload)
        payload=self.payload()
        payload["images"][0].update(mime="image/bmp",data=base64.b64encode(b"BM"+bytes(64)).decode("ascii"))
        preview=preflight(self.data,payload)["items"][1]
        self.assertEqual(preview["status"],"preview_only")
        self.assertFalse(preview["compatible"])
        payload=self.payload()
        payload["changes"][0]["id"]="missing"
        payload["images"][0]["original"]="old.png"
        self.assertEqual([x["status"] for x in preflight(self.data,payload)["items"]],["invalid","conflict"])

    def test_old_text_only_bundle_and_note_validation(self):
        payload=self.payload()
        payload["format"]=FORMAT+"1"
        del payload["images"]
        payload["changes"][0].update(id="C001-P002",previous="注码 [^C001-N001]。",text="误删注码")
        self.assertEqual(preflight(self.data,payload)["items"][0]["status"],"invalid")
        malformed=self.data/"malformed.json"
        malformed.write_text('{"format":"one","format":"two"}')
        with self.assertRaisesRegex(ValueError,"重复"):
            read(malformed)

    @unittest.skipUnless(os.environ.get("OPENBOOK_BROWSER_TESTS")=="1","set OPENBOOK_BROWSER_TESTS=1 for Chromium")
    def test_browser_edits_and_figure_only_export_use_real_menu(self):
        from playwright.sync_api import expect, sync_playwright
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            port=sock.getsockname()[1]
        server=subprocess.Popen([sys.executable,"library.py","serve","--port",str(port)],
                                cwd=APP,env={**os.environ,"OBL_DATA":str(self.data),"OBL_BOOKS_DIR":""},
                                stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        self.addCleanup(server.wait,5)
        self.addCleanup(server.terminate)
        url=f"http://127.0.0.1:{port}/"
        for _ in range(100):
            try:
                with urllib.request.urlopen(url,timeout=1):
                    break
            except OSError:
                time.sleep(.05)
        else:
            self.fail("书架未启动")
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.environ.get("CHROMIUM","/usr/bin/chromium"),
                                       args=["--no-sandbox"])
            page=browser.new_page(viewport={"width":1280,"height":800},accept_downloads=True)
            errors=[]
            page.set_default_timeout(5500)
            page.on("pageerror",lambda err: errors.append(str(err)))

            def open_book(name):
                page.goto(url+"?mode=desk#/read/"+name+"/C001")
                expect(page).to_have_title(name+" · OpenBook Project",timeout=5500)
                page.locator("#content .blk-figure").wait_for()

            def drop_figure():
                page.locator("#content .blk-figure").evaluate("""(fig, data)=>{
                  const dt=new DataTransfer();
                  dt.items.add(new File([Uint8Array.from(atob(data),x=>x.charCodeAt(0))],'draft.png',{type:'image/png'}));
                  fig.dispatchEvent(new DragEvent('drop',{bubbles:true,cancelable:true,dataTransfer:dt}));
                }""",base64.b64encode(PNG).decode("ascii"))
                page.locator("#content .blk-figure.has-draft").wait_for()

            def export():
                page.click("#more")
                with page.expect_download() as info:
                    page.click("#exportDraft")
                return json.loads(info.value.path().read_text())

            open_book("exchange-demo")
            drop_figure()
            figure_only=export()
            self.assertEqual(figure_only["changes"],[])
            self.assertEqual(figure_only["images"][0]["original"],ORIGINAL)
            self.assertEqual(base64.b64decode(figure_only["images"][0]["data"]),PNG)
            draft=page.locator('#content .blk[data-id="C001-P001"][contenteditable=true]')
            draft.fill("我读得很开心。")
            draft.press("Tab")
            both=export()
            self.assertEqual(both["changes"][0]["text"],"我读得很开心。")
            self.assertEqual([i["status"] for i in preflight(self.data,both)["items"]],["ready","review"])
            open_book("other-demo")
            other=page.locator('#content .blk[data-id="C001-P001"][contenteditable=true]')
            other.fill("独立书稿。")
            other.press("Tab")
            second=export()
            self.assertEqual(second["book"]["id"],"other-demo")
            self.assertEqual(second["images"],[])
            self.assertEqual(second["changes"][0]["text"],"独立书稿。")
            self.assertEqual(errors,[])
            browser.close()
