"""Run against the real CLI and HTTP server using temporary, synthetic books."""
import base64
import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.error
import urllib.request
from contextlib import contextmanager
from pathlib import Path

APP = Path(__file__).resolve().parents[1]
PASSWORD = "temporary admin password"
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLbtAAAAABJRU5ErkJggg==")


def dump(path, value):
    path.parent.mkdir(parents=True,exist_ok=True)
    path.write_text(json.dumps(value,ensure_ascii=False),encoding="utf8")


class BatchPublication(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)
        self.store = self.dir/"site"
        self.env = dict(os.environ,OBL_DATA=str(self.store),PYTHONIOENCODING="utf-8")
        self.env.pop("OBL_BOOKS_DIR",None)
        self.manifest = self.dir/"batch.json"

    def cli(self,*args,inp=None,code=0):
        result = subprocess.run([sys.executable,"library.py",*args], input=inp,text=True,
                                capture_output=True,env=self.env,cwd=APP,timeout=15)
        self.assertEqual(result.returncode,code,result.stdout+result.stderr)
        return result.stdout

    def batch(self,rows,*flags,code=0):
        dump(self.manifest,rows)
        output = self.cli("batch","--manifest",str(self.manifest),*flags,code=code)
        return json.loads(output)["items"]

    def book(self,name):
        data = self.dir/name/"数据"
        dump(data/"原文/C001.json",[
            {"id":"h1","kind":"heading","level":1,"text":"A summer letter"},
            {"id":"p1","kind":"paragraph","text":"Not translated."},
            {"id":"i1","kind":"figure","asset":"数据/资源/picture.png"},
            {"id":"i2","kind":"figure","asset":"数据/资源/absent.png"},
        ])
        dump(data/"V1/C001.json",{"h1":"夏日来信"})
        (data/"资源").mkdir()
        (data/"资源/picture.png").write_bytes(PNG)
        (data/"资源/封面.png").write_bytes(PNG)
        return dict(book_id=name,path=name,edition="V1",chapters=["C001"])

    @contextmanager
    def site(self):
        with socket.socket() as listener:
            listener.bind(("127.0.0.1",0))
            port = listener.getsockname()[1]
        self.base = f"http://127.0.0.1:{port}"
        with tempfile.TemporaryFile("w+b") as logs:
            proc = subprocess.Popen([sys.executable,"library.py","serve","--site-only","--port",str(port)],
                                    cwd=APP,env=self.env,stdout=logs,stderr=logs)
            try:
                for _ in range(120):
                    try:
                        if self.request("/api/books")[0]==200:
                            break
                    except OSError:
                        pass
                    if proc.poll() is not None:
                        break
                    time.sleep(.05)
                else:
                    self.fail("HTTP server never ready")
                if proc.poll() is not None:
                    logs.seek(0)
                    self.fail(logs.read().decode())
                yield
            finally:
                proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(5)

    def request(self,path,method="GET",body=None,cookie=None):
        headers = {}
        if body is not None:
            headers.update({"Content-Type":"application/json","X-OBL":"1"})
        if cookie:
            headers["Cookie"] = cookie
        req = urllib.request.Request(self.base+path,
                                     data=None if body is None else json.dumps(body).encode(),
                                     headers=headers,method=method)
        try:
            res = urllib.request.urlopen(req,timeout=2)
        except urllib.error.HTTPError as err:
            res = err
        with res:
            return res.status,res.read(),res.headers

    def login(self):
        code,_,headers = self.request("/api/login","POST",{"password":PASSWORD})
        self.assertEqual(code,200)
        return headers["Set-Cookie"].split(";",1)[0]

    def test_preview_apply_retry_and_independent_failure(self):
        good = self.book("good")
        bad = self.book("bad")
        dump(self.dir/"bad/数据/原文/C002.json",[{"id":"p1","kind":"paragraph","text":"duplicate"}])
        good_digest = hashlib.sha256((self.dir/"good/数据/原文/C001.json").read_bytes()).hexdigest()
        bad_chapter = dict(good,book_id="orphan",chapters=["C001","C003"])
        malformed = {"path":"does-not-exist","book_id":"n/a"}
        rows = [bad,bad_chapter,malformed,good]
        preview = self.batch(rows,code=2)
        self.assertEqual([r["status"] for r in preview],["failed","failed","failed","validated"])
        self.assertIn("重复",preview[0]["error"])
        self.assertIn("缺少原文章节：C003",preview[1]["error"])
        self.assertEqual(preview[3]["first_chapter"]["excerpt"][0]["translation"],"夏日来信")
        self.assertEqual(preview[3]["cover"],"数据/资源/封面.png")
        self.assertEqual(len(preview[3]["warnings"]),2)
        self.assertFalse(self.store.exists())
        applied = self.batch(rows,"--apply",code=2)
        key = applied[-1]["id"]
        self.assertEqual(applied[-1]["status"],"imported")
        self.assertEqual(good_digest,hashlib.sha256((self.dir/"good/数据/原文/C001.json").read_bytes()).hexdigest())
        self.assertEqual([p.name for p in (self.store/"books").iterdir()],[key])
        (self.dir/"bad/数据/原文/C002.json").unlink()
        retried = self.batch([bad,good],"--apply")
        self.assertEqual([rec["status"] for rec in retried],["imported","existing"])
        self.assertEqual(retried[1]["id"],key)
        dump(self.dir/"good/数据/V2/C001.json",{"h1":"新译"})
        newer = self.batch([dict(good,edition="V2")],"--apply")[0]
        self.assertNotEqual(newer["id"],key)
        dump(self.dir/"good/数据/V1/C001.json",{"h1":"不同内容"})
        changed = self.batch([good],"--apply",code=2)[0]
        self.assertEqual(changed["status"],"failed")
        persisted = json.loads((self.store/"books"/key/"数据/V1/C001.json").read_bytes())
        self.assertEqual(persisted["h1"],"夏日来信")

    def test_damaged_existing_catalog_isolated_from_next_book(self):
        existing = self.book("existing")
        good = self.book("good")
        staged = self.batch([existing],"--apply")[0]
        damaged = self.store/"books"/staged["id"]/"book.json"
        dump(damaged,[])
        before = damaged.read_bytes()
        retried = self.batch([existing,good],"--apply",code=2)
        self.assertEqual([item["status"] for item in retried],["failed","imported"])
        self.assertIn("记录格式有误",retried[0]["error"])
        self.assertEqual(damaged.read_bytes(),before)
        self.assertTrue((self.store/"books"/retried[1]["id"]/"book.json").is_file())

    def test_demo_publication_and_persistent_restore(self):
        with self.site():
            _,body,_ = self.request("/api/books")
            self.assertEqual([r["id"] for r in json.loads(body)["books"]],["sample"])
            self.assertEqual(self.request("/api/book/sample/chapter/C001")[0],200)
        good = self.book("good")
        new = self.batch([good],"--apply")[0]
        key = new["id"]
        prefix = f"/api/book/{key}"
        chapter = prefix+"/chapter/C001"
        self.cli("password",inp=(PASSWORD+"\n")*2)
        with self.site():
            cookie = self.login()
            code,body,_ = self.request(chapter,cookie=cookie)
            self.assertEqual(code,200)
            blocks = json.loads(body)
            image = prefix+"/image/"+next(b["image"] for b in blocks if b["id"]=="i1")
            self.assertEqual(next(b["translated"] for b in blocks if b["id"]=="p1"),"")
            self.assertEqual(next(b["text"] for b in blocks if b["id"]=="p1"),"Not translated.")
            for path in (prefix,chapter,image,prefix+"/cover"):
                self.assertEqual(self.request(path)[0],404,path)
                self.assertEqual(self.request(path,cookie=cookie)[0],200,path)
            patch = {"id":"h1","previous":"夏日来信","text":"校订来信"}
            self.assertEqual(self.request(prefix,"PUT",{"public":True})[0],403)
            self.assertEqual(self.request(chapter,"PATCH",patch)[0],403)
            self.assertEqual(self.request(prefix,"PUT",{"public":True},cookie)[0],200)
            self.assertEqual(self.request(chapter,"PATCH",patch,cookie)[0],200)
            self.assertEqual(self.request(chapter,"PATCH",patch,cookie)[0],409)
            for path in (prefix,chapter,image,prefix+"/cover"):
                self.assertEqual(self.request(path)[0],200,path)
        backup = self.dir/"backup"
        shutil.copytree(self.store,backup)
        with self.site():
            self.assertEqual(self.request(prefix+"/cover")[0],200)
            self.assertIn("校订来信",self.request(chapter)[1].decode())
        self.env["OBL_DATA"] = str(backup)
        with self.site():
            self.assertIn("校订来信",self.request(chapter)[1].decode())
            self.assertEqual(self.request(prefix,"PUT",{"public":False},self.login())[0],200)
            self.assertEqual(self.request(chapter)[0],404)
            self.assertEqual(self.request(image)[0],404)
            self.assertEqual(self.request(prefix+"/cover")[0],404)
