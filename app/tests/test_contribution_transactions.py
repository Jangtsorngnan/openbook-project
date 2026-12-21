"""Synthetic single-chapter transaction checks against the real FastAPI routes."""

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

APP_DIR = Path(__file__).resolve().parent.parent
sys.path.insert(0,str(APP_DIR))
import test_contributions as fixture_data


class ContributionTransactions(unittest.TestCase):
    def setUp(self):
        self.fixture=fixture_data.Contributions("test_old_text_only_bundle_and_note_validation")
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.data=self.fixture.data
        self.path=self.fixture.book/"数据/V1/C001.json"
        self.original=self.fixture.book/"数据/原文/C001.json"
        self.password="fictional-transaction-fixture"
        configure=subprocess.run([sys.executable,"-c",
                                  "import app; app.set_password("+repr(self.password)+")"], cwd=APP_DIR,
                                 env={**os.environ,"OBL_DATA":str(self.data)},capture_output=True,text=True)
        self.assertEqual(configure.returncode,0,configure.stderr)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            self.port=sock.getsockname()[1]
        self.url=f"http://127.0.0.1:{self.port}/"
        self.api="api/book/exchange-demo/chapter/C001"
        self.server=None
        self.addCleanup(self.stop)
        self.start()

    def start(self):
        self.server=subprocess.Popen([sys.executable,"library.py","serve","--port",str(self.port)],cwd=APP_DIR,
                                     env={**os.environ,"OBL_DATA":str(self.data)},
                                     stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        for _ in range(100):
            try:
                with urllib.request.urlopen(self.url,timeout=1):
                    return
            except OSError:
                time.sleep(.05)
        self.fail("书架未启动")

    def stop(self):
        if self.server and self.server.poll() is None:
            self.server.terminate()
            self.server.wait(5)

    def request(self,path,method="GET",data=None,cookie=None):
        headers={"X-OBL":"1","Content-Type":"application/json"}
        if cookie:
            headers["Cookie"]=cookie
        req=urllib.request.Request(self.url+path,method=method,
                                   headers=headers,data=None if data is None else json.dumps(data).encode())
        try:
            with urllib.request.urlopen(req) as response:
                return response.status,json.load(response),response.headers.get("Set-Cookie")
        except urllib.error.HTTPError as err:
            return err.code,json.load(err),None

    def login(self):
        status,_,cookie=self.request("api/login","POST",{"password":self.password})
        self.assertEqual(status,200)
        return cookie.split(";",1)[0]

    def patch(self,cookie,*rows,version="V1"):
        return self.request(self.api+"/contributions","PATCH",{"edition":version,"selected":list(rows)},cookie)

    def test_selection_atomic_stale_guard_and_durable_undo(self):
        first={"id":"C001-P001","previous":"我读书。","text":"读得开心。"}
        second={"id":"C001-P002","previous":"较旧的注码[^C001-N001]。","text":"新注码[^C001-N001]。"}
        original=self.original.read_bytes()
        before=json.loads(self.path.read_bytes())
        self.assertEqual(self.patch(None,first)[0],403)
        cookie=self.login()
        self.assertEqual(self.patch(cookie,first,version="V2")[0],409)
        self.assertEqual(self.patch(cookie,first,second)[0],409)
        self.assertEqual(json.loads(self.path.read_bytes()),before)
        status,result,_=self.patch(cookie,first)
        self.assertEqual(status,200,result)
        self.assertEqual(json.loads(self.path.read_bytes()),{**before,"C001-P001":first["text"]})
        self.assertEqual(self.original.read_bytes(),original)
        self.assertTrue((self.fixture.book/"数据/资源"/fixture_data.ORIGINAL).is_file())
        self.stop()
        self.start()
        cookie=self.login()
        undo={"edition":"V1","transaction":result["transaction"]}
        self.assertEqual(self.request(self.api+"/contributions/undo","PATCH",undo,cookie)[0],200)
        self.assertEqual(json.loads(self.path.read_bytes()),before)
        self.assertEqual(self.request(self.api+"/contributions/undo","PATCH",undo,cookie)[0],404)

    def test_no_undo_after_subsequent_edit(self):
        cookie=self.login()
        first={"id":"C001-P001","previous":"我读书。","text":"读得开心。"}
        status,result,_=self.patch(cookie,first)
        self.assertEqual(status,200)
        later={"id":"C001-P002","previous":"注码 [^C001-N001]。","text":"后续校订 [^C001-N001]。"}
        self.assertEqual(self.request(self.api,"PATCH",later,cookie)[0],200)
        undo={"edition":"V1","transaction":result["transaction"]}
        self.assertEqual(self.request(self.api+"/contributions/undo","PATCH",undo,cookie)[0],409)
        self.assertEqual(json.loads(self.path.read_bytes())["C001-P002"],later["text"])

    @unittest.skipUnless(os.environ.get("OPENBOOK_BROWSER_TESTS")=="1","set OPENBOOK_BROWSER_TESTS=1 for Chromium")
    def test_browser_previews_conflict_and_merges_only_checked_paragraph_then_undoes(self):
        from playwright.sync_api import expect, sync_playwright
        original=json.loads(self.path.read_bytes())
        payload=self.fixture.payload()
        payload["changes"].append({"chapter":"C001","id":"C001-P002","previous":"旧底本[^C001-N001]",
                                   "text":"不应被合入[^C001-N001]"})
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.environ.get("CHROMIUM","/usr/bin/chromium"),args=["--no-sandbox"])
            page=browser.new_page(viewport={"width":1280,"height":800})
            page.set_default_timeout(6500)
            page.goto(self.url)
            page.click("#account")
            page.fill("#password",self.password)
            page.locator("#loginForm .ok").click()
            expect(page.locator("#account")).to_have_text("退出管理")
            page.goto(self.url+"?mode=desk#/read/exchange-demo/C001")
            expect(page).to_have_title("exchange-demo · OpenBook Project")
            page.click("#more")
            page.click("#reviewContribution")
            dialog=page.locator("#contribution-dialog")
            dialog.locator("input[type=file]").set_input_files({
                "name":"draft.json","mimeType":"application/json","buffer":json.dumps(payload).encode()})
            expect(dialog.get_by_text("C001-P002 · 底本已变化，需人工核对")).to_be_visible()
            expect(dialog.locator('input[type=checkbox]').nth(1)).to_be_disabled()
            dialog.locator("input[type=checkbox]").first.check()
            dialog.get_by_role("button",name="合入选中段落").click()
            expect(dialog.get_by_text("已合入 1 段。",exact=False)).to_be_visible()
            self.assertEqual(json.loads(self.path.read_bytes())["C001-P002"],original["C001-P002"])
            page.once("dialog",lambda confirm: confirm.accept())
            dialog.get_by_role("button",name="撤销上次合入").click()
            expect(dialog.get_by_text("已撤销。",exact=False)).to_be_visible()
            self.assertEqual(json.loads(self.path.read_bytes()),original)
            browser.close()
