"""Offline CLI test: generate/review/apply a new book patch in a throwaway Git library."""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

CLI = Path(__file__).resolve().parents[1] / "prepare_book_pr.py"


def run(*args, cwd=None, check=True, env=None):
    r = subprocess.run(args, cwd=cwd, capture_output=True, env=env)
    if check and r.returncode:
        raise RuntimeError(f"{args}: {r.stderr.decode(errors='replace')}")
    return r


def write(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes((json.dumps(obj, ensure_ascii=False)+"\n").encode())


class BookPR(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.repo = self.tmp/"library"
        run("git","init","-q","-b","main",self.repo)
        self.git("config","user.name","Fixture")
        self.git("config","user.email","fixture@example.invalid")
        self.git("config","core.autocrlf","true")
        self.catalog = {"schema":1,"books":[],"extra":"keep me"}
        write(self.repo/"catalog.json",self.catalog)
        self.git("add","catalog.json")
        self.git("commit","-qm","empty library")
        self.book = self.tmp/"private-work"
        self.data = self.book/"数据"
        write(self.data/"项目.json",dict(title="同名作品",author="公开作者",source_language="en",
            target_language="zh",public_tags=[f"标签{i}" for i in range(10)],private_extra="PRIVATE-FIELD"))
        write(self.data/"原文"/"C001.json",[dict(id="p1",kind="paragraph",text="A new story.",location=r"C:\PRIVATE-PATH\original.pdf")])
        write(self.data/"译文/zh/V1"/"C001.json",{"p1":"一部新作。"})
        write(self.data/"_工作"/"draft.json",{"private":"PRIVATE-DRAFT"})
        (self.data/"资源").mkdir()
        (self.data/"资源"/"封面.png").write_bytes(b"\x89PNG\r\n\x1a\n\x00binary-fixture\r\n")
        self.rights = self.tmp/"notice.md"
        self.rights.write_text("Synthetic original, translation, and illustration.",encoding="utf8")
        self.patch = self.tmp/"review.patch"

    def git(self,*args):
        return run("git",*args,cwd=self.repo).stdout

    def cli(self,key="test-book",expect=True,edition="V1",append=False):
        r = run(sys.executable,"-B",str(CLI),str(self.book),"--edition",edition,"--id",key,
                "--repo",str(self.repo),"--rights",str(self.rights),"--patch",str(self.patch),*(["--append-edition"] if append else []),check=False)
        self.assertEqual(r.returncode == 0,expect,r.stderr.decode(errors="replace"))
        return r

    def test_independent_publication(self):
        self.cli()
        self.assertEqual(self.git("status","--porcelain"),b"")
        self.assertNotIn(b"PRIVATE",self.patch.read_bytes())
        self.git("switch","-qc","submit")
        self.git("apply","--check",str(self.patch))
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        self.git("commit","-qm","proposed book")
        self.assertEqual(json.loads(self.git("show","main:catalog.json"))["books"],[])
        self.git("switch","-q","main")
        self.git("merge","--ff-only","submit")
        clone = self.tmp/"reader"
        run("git","clone","--quiet","--no-local",self.repo,clone)
        catalog=json.loads((clone/"catalog.json").read_bytes())
        self.assertEqual(catalog["extra"],"keep me")
        [entry]=catalog["books"]
        self.assertEqual(entry["translation_languages"],["zh"])
        self.assertNotIn("description", entry)  # Legacy metadata never needs migration.
        blob=(clone/entry["locator"]["manifest"]).read_bytes()
        self.assertEqual(hashlib.sha256(blob).hexdigest(),entry["locator"]["sha256"])
        manifest=json.loads(blob)
        self.assertEqual(manifest["id"],entry["id"])
        self.assertEqual(manifest["chapters"],["C001"])
        self.assertEqual(entry["bytes"],sum(f["bytes"] for f in manifest["files"]))
        for f in manifest["files"]:
            data=(clone/entry["path"]/f["path"]).read_bytes()
            self.assertEqual(len(data),f["bytes"])
            self.assertEqual(hashlib.sha256(data).hexdigest(),f["sha256"])
        self.assertEqual(json.loads((clone/"test-book"/"数据/译文/zh/V1"/"C001.json").read_bytes())["p1"],"一部新作。")
        self.assertTrue((clone/"test-book"/"RIGHTS.md").is_file())
        self.assertNotIn("location",json.loads((clone/"test-book"/"数据"/"原文"/"C001.json").read_bytes())[0])
        # Optional actual reader gate; required by the existing Linux CI build.
        if os.environ.get("OPENBOOK_RUST_BIN"):
            sys.path.insert(0,str(CLI.parents[2]/"app"/"tests"))
            from contract import request, server
            binary=Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
            with server(self.tmp,self.tmp/"reader-data",binary,direct=clone) as port:
                status,headers,body=request(port,"/api/books")
                self.assertEqual(status,200)
                self.assertEqual(headers["x-openbook-backend"],"rust")
                shelf=json.loads(body)
                self.assertTrue(shelf["direct_view"])
                book=next(b for b in shelf["books"] if b["title"]=="同名作品")
                status,_,body=request(port,f"/api/book/{book['id']}/chapter/C001?edition=V1")
                self.assertEqual(status,200)
                [paragraph]=json.loads(body)
                self.assertEqual(paragraph["text"],"A new story.")
                self.assertEqual(paragraph["translated"],"一部新作。")
            self.assertEqual(run("git","status","--porcelain",cwd=clone).stdout,b"")
            print("PASS Rust reader HTTP from independently merged book checkout")
        self.patch.unlink()
        self.cli(expect=False)  # Existing ID/folder retained, no patch on failure.
        self.assertFalse(self.patch.exists())
        self.cli("same-title-new-id")  # A second work with the same title is independent.
        self.git("apply","--check",str(self.patch))
        self.assertEqual(self.git("status","--porcelain"),b"")

    def test_public_metadata_and_scoped_edition(self):
        path = self.data/"项目.json"
        info = json.loads(path.read_bytes())
        description = "作品介绍。" * 80
        info.update(description=description, isbn="PRIVATE-LEGACY-ISBN",
            source_edition=dict(title="Actual source",year=1926,pages="230–306",isbn="0-306-40615-2",
                                source_url="https://example.org/archive#p230",private_path="PRIVATE-SOURCE"),
            edition_metadata={"V1":dict(translator="AI 辅助",description="基于原文初译",coverage="第一部分",private="PRIVATE-EDITION"),
                              "V2":dict(description="PRIVATE-OTHER-EDITION",isbn="9780306406157")},
            reference_editions=[dict(title="Reference",isbn="978-0-14-032872-1",language="English",private="PRIVATE-REF"),
                                dict(isbn="9780306406158",year=True,source_url="https://user:PRIVATE@example.org/query"),
                                dict(source_url="https://localhost/a"), dict(source_url="https://example.org/?token=PRIVATE")])
        write(path,info)
        self.cli()
        self.assertNotIn(b"PRIVATE",self.patch.read_bytes())
        self.git("apply","--check",str(self.patch))
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        [entry] = json.loads((self.repo/"catalog.json").read_bytes())["books"]
        self.assertEqual(entry["description"],description[:280])
        self.assertFalse({"isbn","source_edition","edition_metadata","reference_editions"} & entry.keys())
        meta = json.loads((self.repo/"test-book/数据/项目.json").read_bytes())
        self.assertEqual(meta["description"],description)
        self.assertEqual(meta["source_edition"],dict(title="Actual source",year=1926,pages="230–306",isbn="0306406152",source_url="https://example.org/archive#p230"))
        self.assertEqual(meta["edition_metadata"],{"V1":dict(translator="AI 辅助",description="基于原文初译",coverage="第一部分")})
        self.assertEqual(meta["reference_editions"],[dict(title="Reference",isbn="9780140328721",language="en")])
        self.assertNotIn("isbn",meta)
        self.assertEqual(json.loads(path.read_bytes()),info)  # Working draft is never modified.
        # Exercise the actual Rust reader on the reviewed output in Linux CI.
        if os.environ.get("OPENBOOK_RUST_BIN"):
            sys.path.insert(0,str(CLI.parents[2]/"app"/"tests"))
            from contract import request, server
            binary=Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
            with server(self.tmp,self.tmp/"bibliography-data",binary,direct=self.repo) as port:
                status,headers,body=request(port,"/api/books")
                self.assertEqual(status,200)
                self.assertEqual(headers["x-openbook-backend"],"rust")
                book=next(b for b in json.loads(body)["books"] if b["title"]=="同名作品")
                self.assertFalse({"description","source_edition","edition_metadata","reference_editions","isbn"} & book.keys())
                status,_,body=request(port,f"/api/book/{book['id']}?edition=V1")
                self.assertEqual(status,200)
                details=json.loads(body)
                for field in ("description","source_edition","edition_metadata","reference_editions"):
                    self.assertEqual(details[field],meta[field])
                self.assertNotIn(b"PRIVATE",body)
                self.assertNotIn("isbn",details)
            print("PASS Rust reader HTTP bibliography from reviewed book output")

    def test_invalid_optional_metadata_does_not_block_legacy_publication(self):
        path = self.data/"项目.json"
        info = json.loads(path.read_bytes())
        info.update(description="x" * 2001,source_edition={"year":True,"title":[],"isbn":"invalid","source_url":"file:///PRIVATE"},
                    edition_metadata={"V1":{"translator":" ","description":42},"V2":{"title":"PRIVATE"}},reference_editions={"isbn":"PRIVATE"})
        write(path,info)
        self.cli()
        self.assertNotIn(b"PRIVATE",self.patch.read_bytes())
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        [entry] = json.loads((self.repo/"catalog.json").read_bytes())["books"]
        meta = json.loads((self.repo/"test-book/数据/项目.json").read_bytes())
        optional = {"description","source_edition","edition_metadata","reference_editions"}
        self.assertFalse(optional & entry.keys())
        self.assertFalse(optional & meta.keys())

    def test_refuses_registered_and_untracked_collisions(self):
        self.catalog["books"]=[{"id":"test-book","path":"different"}]
        write(self.repo/"catalog.json",self.catalog)
        self.git("commit","-qam","register id")
        self.cli(expect=False)
        self.assertFalse(self.patch.exists())
        (self.repo/"my-untracked-book").mkdir()
        self.cli("my-untracked-book",expect=False)
        self.assertFalse(self.patch.exists())

    def test_refuses_bad_data_and_missing_rights(self):
        write(self.data/"原文"/"C001.json",[{"id":"p1","kind":"heading","level":"bad","text":"Title"}])
        self.cli(expect=False)
        self.assertFalse(self.patch.exists())
        self.rights.write_text("")
        self.cli(expect=False)
        self.assertFalse(self.patch.exists())
        self.assertEqual(self.git("status","--porcelain"),b"")

    def publish_base(self):
        self.cli()
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        self.git("commit","-qm","approved base book")
        self.patch.unlink()
        # In a real public library the stable ID is not necessarily the Chinese directory name.
        self.git("mv","test-book","同名作品")
        catalog = json.loads((self.repo/"catalog.json").read_bytes())
        entry = catalog["books"][0]
        entry["path"] = "同名作品"
        entry["locator"]["manifest"] = "同名作品/manifest.json"
        entry["source"] = "Keep existing catalog metadata"
        write(self.repo/"catalog.json",catalog)
        self.git("add","catalog.json")
        self.git("commit","-qm","published book uses its own path")
        return self.repo/"同名作品"

    def draft_edition(self, name, lang, translation):
        info = json.loads((self.data/"项目.json").read_bytes())
        info["edition_languages"] = {name:lang}
        info["edition_metadata"] = {name:{"translator":"New translator","description":"AI draft","private":"PRIVATE-NEW"},
                                    "other":{"translator":"PRIVATE-OTHER"}}
        info["description"] = "不覆盖原书"
        write(self.data/"项目.json",info)
        write(self.data/"译文"/lang/name/"C001.json",{"p1":translation})

    def test_append_same_and_cross_language_keeps_published_book(self):
        folder = self.publish_base()
        initial = {f.relative_to(folder).as_posix(): f.read_bytes() for f in folder.rglob("*") if f.is_file()}
        old_head = self.git("rev-parse","HEAD")
        self.draft_edition("V2","zh","新版译文。")
        prepared = self.cli(edition="V2",append=True)
        self.assertIn(old_head.strip(),prepared.stdout)
        self.assertNotIn(b"PRIVATE",self.patch.read_bytes())
        self.assertEqual(self.git("rev-parse","HEAD"),old_head)
        self.assertEqual(self.git("status","--porcelain"),b"")
        self.git("apply","--check",str(self.patch))
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        self.git("commit","-qm","approved second Chinese edition")
        self.patch.unlink()
        self.draft_edition("JA","ja","新しい物語。")
        self.cli(edition="JA",append=True)
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        self.git("commit","-qm","approved Japanese edition")
        self.patch.unlink()
        self.assertEqual(self.git("status","--porcelain"),b"")
        for path, body in initial.items():
            if path not in {"manifest.json","数据/项目.json"}:
                self.assertEqual((folder/path).read_bytes(),body,path)
        catalog = json.loads((self.repo/"catalog.json").read_bytes())
        [entry] = catalog["books"]
        self.assertEqual(entry["id"],"test-book")
        self.assertEqual(entry["path"],"同名作品")
        self.assertEqual(entry["source"],"Keep existing catalog metadata")
        self.assertEqual(entry["edition"],"V1")
        self.assertEqual(entry["target_language"],"zh")
        self.assertEqual(entry["translation_languages"],["zh","ja"])
        meta = json.loads((folder/"数据/项目.json").read_bytes())
        self.assertEqual(meta["edition_languages"],{"V1":"zh","V2":"zh","JA":"ja"})
        self.assertEqual(meta["edition"],"V1")
        self.assertEqual(set(meta["edition_metadata"]),{"V2","JA"})
        self.assertNotIn("description",meta)
        self.assertTrue((folder/"RIGHTS/V2.md").is_file())
        self.assertTrue((folder/"RIGHTS/JA.md").is_file())
        for version in ("V2","JA"):
            self.assertEqual(json.loads((folder/f"数据/参考/版本继承/{version}.json").read_bytes()),
                             {"base":"source","pending":{}})
        clone = self.tmp/"other-reader"
        run("git","clone","--quiet","--no-local",self.repo,clone)
        clone_book = clone / entry["path"]
        blob = (clone/entry["locator"]["manifest"]).read_bytes()
        self.assertEqual(hashlib.sha256(blob).hexdigest(),entry["locator"]["sha256"])
        manifest = json.loads(blob)
        self.assertEqual(manifest["edition"],"V1")
        self.assertEqual(manifest["chapters"],["C001"])
        self.assertEqual(entry["bytes"],sum(f["bytes"] for f in manifest["files"]))
        for item in manifest["files"]:
            body = (clone_book/item["path"]).read_bytes()
            self.assertEqual(len(body),item["bytes"])
            self.assertEqual(hashlib.sha256(body).hexdigest(),item["sha256"])
        self.assertEqual(json.loads((clone_book/"数据/译文/zh/V2/C001.json").read_bytes()),{"p1":"新版译文。"})
        self.assertEqual(json.loads((clone_book/"数据/译文/ja/JA/C001.json").read_bytes()),{"p1":"新しい物語。"})
        if os.environ.get("OPENBOOK_RUST_BIN"):
            sys.path.insert(0,str(CLI.parents[2]/"app"/"tests"))
            from contract import request, server
            with server(self.tmp,self.tmp/"multi-data",Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True),direct=clone) as port:
                status,_,body=request(port,"/api/books")
                self.assertEqual(status,200)
                book=next(b for b in json.loads(body)["books"] if b["title"]=="同名作品")
                for edition, expected in (("V1","一部新作。"),("V2","新版译文。"),("JA","新しい物語。")):
                    status,_,body=request(port,f"/api/book/{book['id']}/chapter/C001?edition={edition}")
                    self.assertEqual(status,200)
                    self.assertEqual(json.loads(body)[0]["translated"],expected)
        self.cli(edition="JA",append=True,expect=False)
        self.cli(edition="ja",append=True,expect=False)
        self.draft_edition("V0","zh","旧版不能插入。")
        self.cli(edition="V0",append=True,expect=False)
        self.assertFalse(self.patch.exists())

    def test_append_refuses_invalid_draft_or_tampered_public_book(self):
        folder = self.publish_base()
        self.draft_edition("V2","zh","")
        self.cli(edition="V2",append=True,expect=False)
        self.assertFalse(self.patch.exists())
        self.draft_edition("V2","zh","完整译文。")
        write(self.data/"原文/C001.json",[dict(id="p1",kind="paragraph",text="Wrong source.")])
        self.cli(edition="V2",append=True,expect=False)
        self.assertFalse(self.patch.exists())
        write(self.data/"原文/C001.json",[dict(id="p1",kind="paragraph",text="A new story.")])
        # Current checkout edits are not read; committed tampering must fail.
        write(folder/"数据/译文/zh/V1/C001.json",{"p1":"changed"})
        self.cli(edition="V2",append=True)
        self.patch.unlink()
        self.git("add","同名作品/数据/译文/zh/V1/C001.json")
        self.git("commit","-qm","tampered published file")
        self.cli(edition="V2",append=True,expect=False)
        self.assertFalse(self.patch.exists())

    def test_multichapter_publication_and_review_boundary(self):
        # Real disposable Git repository: never submit or request a remote.
        # This fixture switches between divergent branches, so keep the
        # catalog worktree LF as required by the documented --index apply.
        self.git("config", "core.autocrlf", "false")
        image = self.data/"资源"/"illustration.png"
        picture = base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGNkaGBgYGBgYmBgYGBgAAAGKgCE5tEtPAAAAABJRU5ErkJggg==")
        image.write_bytes(picture)
        (self.data/"资源"/"封面.png").write_bytes(picture)
        original1 = self.data/"原文/C001.json"
        original2 = self.data/"原文/C002.json"
        write(original1, [
            dict(id="p1", kind="paragraph", text="First note [^1].",
                 location=r"D:\PRIVATE-LOCAL\draft.pdf"),
            dict(id="leave", kind="paragraph", text="Keep me."),
            dict(id="1", kind="note", text="Footnote body."),
        ])
        second = [
            dict(id="p2", kind="paragraph", text="Second chapter."),
            dict(id="figure2", kind="figure", text="", asset="数据/资源/illustration.png"),
        ]
        write(original2, second)
        write(self.data/"译文/zh/V1/C001.json", {"p1": "第一段[^1]。", "leave": "保持。", "1": "脚注。"})
        write(self.data/"译文/zh/V1/C002.json", {"p2": "第二章。"})
        private_before = {f.relative_to(self.book).as_posix(): f.read_bytes()
                          for f in self.book.rglob("*") if f.is_file()}
        result = self.cli()
        base_head = self.git("rev-parse", "HEAD").strip()
        self.assertIn(base_head, result.stdout)
        self.assertNotIn(b"PRIVATE", self.patch.read_bytes())
        # A divergent catalog must be regenerated instead of blindly applying.
        self.git("switch", "-qc", "diverged")
        write(self.repo/"catalog.json", {"schema": 1, "books": [], "extra": "new base"})
        self.git("commit", "-qam", "someone changed catalog")
        divergent_head = self.git("rev-parse", "HEAD").strip()
        self.assertNotEqual(divergent_head, base_head)
        stale = run("git", "apply", "--check", str(self.patch), cwd=self.repo, check=False)
        self.assertNotEqual(stale.returncode, 0)
        self.assertEqual(self.git("status", "--porcelain"), b"")
        self.assertEqual(self.git("rev-parse", "HEAD").strip(), divergent_head)
        self.git("switch", "-q", "main")
        self.assertEqual(self.git("rev-parse", "HEAD").strip(), base_head)
        self.git("switch", "-qc", "submission")
        self.git("apply", "--check", str(self.patch))
        self.git("-c", "core.autocrlf=false", "apply", "--index", str(self.patch))
        self.git("commit", "-qm", "approved two-chapter work")
        self.git("switch", "-q", "main")
        self.assertEqual(json.loads((self.repo/"catalog.json").read_bytes())["books"], [])
        self.git("merge", "--ff-only", "submission")
        self.patch.unlink()
        self.assertEqual({f.relative_to(self.book).as_posix(): f.read_bytes()
                          for f in self.book.rglob("*") if f.is_file()}, private_before)
        folder = self.repo/"test-book"
        before = {f.relative_to(folder).as_posix(): f.read_bytes()
                  for f in folder.rglob("*") if f.is_file()}
        self.assertEqual(before["数据/资源/illustration.png"], picture)
        self.assertNotIn("location", json.loads(before["数据/原文/C001.json"])[0])

        self.draft_edition("JA", "ja", "最初の段落[^1]。")
        write(self.data/"译文/ja/JA/C001.json", {"p1": "最初の段落[^1]。", "leave": "そのまま。", "1": "脚注。"})
        published_head = self.git("rev-parse", "HEAD")
        self.cli(edition="JA", append=True, expect=False)  # Entire C002 missing.
        self.assertFalse(self.patch.exists())
        write(self.data/"译文/ja/JA/C002.json", {"p2": "第二章。"})
        image.write_bytes(picture + b"changed")
        self.cli(edition="JA", append=True, expect=False)  # Original illustration altered.
        self.assertFalse(self.patch.exists())
        image.write_bytes(picture)
        write(original2, [dict(second[0], text="Changed source."), second[1]])
        self.cli(edition="JA", append=True, expect=False)
        self.assertFalse(self.patch.exists())
        write(original2, second)
        write(self.data/"译文/ja/JA/C001.json", {"p1": "注が欠落。", "leave": "そのまま。", "1": "脚注。"})
        self.cli(edition="JA", append=True, expect=False)
        self.assertFalse(self.patch.exists())
        write(self.data/"译文/ja/JA/C001.json", {"p1": "最初の段落[^1]。", "leave": "そのまま。", "1": "脚注。"})
        self.assertEqual(self.git("rev-parse", "HEAD"), published_head)
        self.assertEqual(self.git("status", "--porcelain"), b"")
        self.cli(edition="JA", append=True)
        self.assertNotIn(b"PRIVATE", self.patch.read_bytes())
        self.git("apply", "--check", str(self.patch))
        self.git("-c", "core.autocrlf=false", "apply", "--index", str(self.patch))
        self.git("commit", "-qm", "approved complete new edition")
        self.patch.unlink()
        for path, content in before.items():
            if path not in {"manifest.json", "数据/项目.json"}:
                self.assertEqual((folder/path).read_bytes(), content, path)
        [entry] = json.loads((self.repo/"catalog.json").read_bytes())["books"]
        manifest_bytes = (folder/"manifest.json").read_bytes()
        manifest = json.loads(manifest_bytes)
        self.assertEqual(manifest["chapters"], ["C001", "C002"])
        self.assertEqual(manifest["edition"], "V1")
        self.assertEqual(entry["translation_languages"], ["zh", "ja"])
        self.assertEqual(hashlib.sha256(manifest_bytes).hexdigest(), entry["locator"]["sha256"])
        for item in manifest["files"]:
            body = (folder/item["path"]).read_bytes()
            self.assertEqual(len(body), item["bytes"])
            self.assertEqual(hashlib.sha256(body).hexdigest(), item["sha256"])
        self.git("switch", "-qc", "bad-manifest")
        altered = json.loads(manifest_bytes)
        altered["files"][0]["sha256"] = "0"*64
        write(folder/"manifest.json", altered)
        revised_catalog = json.loads((self.repo/"catalog.json").read_bytes())
        revised_catalog["books"][0]["locator"]["sha256"] = hashlib.sha256(
            (folder/"manifest.json").read_bytes()).hexdigest()
        write(self.repo/"catalog.json", revised_catalog)
        self.git("commit", "-qam", "bad inner hash with matching outer hash")
        bad_head = self.git("rev-parse", "HEAD")
        self.draft_edition("V2", "zh", "第二译文[^1]。")
        write(self.data/"译文/zh/V2/C001.json", {"p1": "第二译文[^1]。", "leave": "保持。", "1": "脚注。"})
        write(self.data/"译文/zh/V2/C002.json", {"p2": "第二章。"})
        self.cli(edition="V2", append=True, expect=False)
        self.assertFalse(self.patch.exists())
        self.assertEqual(self.git("rev-parse", "HEAD"), bad_head)
        self.assertEqual(self.git("status", "--porcelain"), b"")
        self.git("switch", "-q", "main")
        if os.environ.get("OPENBOOK_RUST_BIN"):
            self.review_published_fixture(folder, picture)
        self.assertEqual(self.git("status", "--porcelain"), b"")

    def review_published_fixture(self, folder, picture):
        """Linux CI runs the real importer, preflight CLI, and HTTP reviewer."""
        sys.path.insert(0, str(CLI.parents[2]/"app"/"tests"))
        from contract import account_fixture, PASSWORD, request, server, snapshot
        binary = Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True)
        data = self.tmp/"reviewer-site"
        env = {k: v for k, v in os.environ.items() if not k.startswith("OBL_")}
        env["OBL_DATA"] = str(data)
        args = (str(binary), "import", "--path", str(folder),
                "--edition", "V1", "--book-id", "fixture-work")
        app = CLI.parents[2]/"app"
        preview = json.loads(run(*args, cwd=app, env=env).stdout)
        self.assertEqual(preview["status"], "validated")
        self.assertFalse((data/"books").exists())
        imported = json.loads(run(*args, "--apply", cwd=app, env=env).stdout)
        self.assertEqual(imported["status"], "imported")
        key = imported["id"]
        book = data/"books"/key
        site_before = snapshot(book)
        chapter_rel = "数据/译文/zh/V1/C001.json"
        original_bytes = (book/chapter_rel).read_bytes()
        original_translation = json.loads(original_bytes)
        self.assertEqual(original_translation, {"p1": "第一段[^1]。", "leave": "保持。", "1": "脚注。"})
        site_tree_before = snapshot(data)
        self.assertEqual(json.loads(run(*args, "--apply", cwd=app, env=env).stdout)["status"], "existing")
        self.assertEqual(snapshot(book), site_before)
        source2 = json.loads((book/"数据/原文/C002.json").read_bytes())
        figure = next(row for row in source2 if row["id"] == "figure2")
        bundle = self.tmp/"reviewed.json"
        change1 = dict(chapter="C001", id="p1", previous="第一段[^1]。", text="校订第一段[^1]。")
        change2 = dict(chapter="C002", id="p2", previous="第二章。", text="校订第二章。")
        edit_image = dict(chapter="C002", id="figure2", original=figure["image"],
                          data=base64.b64encode(picture).decode(), mime="image/png")
        def preflight(changes, images, code, edition="V1"):
            write(bundle, dict(format="open-book-library/revisions/2", book=dict(id=key, edition=edition),
                               changes=changes, images=images))
            check = run(str(binary), "preflight", str(bundle), "--data", str(data), cwd=app, env=env, check=False)
            self.assertEqual(check.returncode, code, check.stderr.decode(errors="replace"))
            self.assertEqual(snapshot(data), site_tree_before)
            return json.loads(check.stdout) if code != 1 else None

        problematic = preflight([
            change1, dict(change2, previous="stale"),
            dict(chapter="C999", id="wrong", previous="", text="Wrong chapter"),
            dict(chapter="C002", id="unknown", previous="", text="Wrong segment"),
            dict(chapter="C001", id="leave", previous="保持。", text="Wrong note[^9]"),
        ], [dict(edit_image, action="delete")], 1)  # delete cannot carry replacement bytes
        self.assertIsNone(problematic)
        report = preflight([
            change1, dict(change2, previous="stale"),
            dict(chapter="C999", id="wrong", previous="", text="Wrong chapter"),
            dict(chapter="C002", id="unknown", previous="", text="Wrong segment"),
            dict(chapter="C001", id="leave", previous="保持。", text="Wrong note[^9]"),
        ], [edit_image], 2)
        self.assertEqual([r["status"] for r in report["items"]],
                         ["ready", "conflict", "invalid", "invalid", "invalid", "review"])
        report = preflight([change1, change2], [dict(chapter="C002", id="figure2",
                            original=figure["image"], action="delete")], 0)
        self.assertEqual([r["status"] for r in report["items"]], ["ready", "ready", "review"])
        self.assertIsNone(preflight([change1], [], 1, edition="JA"))
        account_fixture(data)
        h = {"Content-Type": "application/json", "X-OBL": "1"}
        with server(self.tmp, data, binary) as port:
            base = f"/api/book/{key}/chapter"
            endpoint = base+"/C001/contributions"
            def post(url, payload, auth=None):
                return request(port, url, "PATCH", json.dumps(payload), h | (auth or {}))
            def selection(*changes, edition="V1"):
                return dict(edition=edition, selected=[
                    {k: v for k, v in change.items() if k != "chapter"} for change in changes])
            before_guest = snapshot(data)
            self.assertIn(post(endpoint, selection(change1))[0], (403, 404))
            self.assertEqual(snapshot(data), before_guest)
            status, headers, _ = request(port, "/api/login", "POST", json.dumps({"password": PASSWORD}), h)
            self.assertEqual(status, 200)
            auth = {"Cookie": headers["set-cookie"].split(";", 1)[0]}
            before_failures = snapshot(data)
            self.assertEqual(post(endpoint, selection(change1, change2), auth)[0], 400)
            self.assertEqual(post(endpoint, selection(change1, edition="JA"), auth)[0], 409)
            self.assertEqual(post(base+"/C002/contributions", selection({
                "id": "figure2", "previous": "", "text": "try overwrite figure"}), auth)[0], 400)
            self.assertEqual(snapshot(data), before_failures)
            status, _, body = post(endpoint, selection(change1), auth)
            self.assertEqual(status, 200, body)
            txn = json.loads(body)["transaction"]
            after = snapshot(book)
            self.assertEqual(set(after), set(site_before))
            self.assertEqual({p for p in after if after[p] != site_before[p]}, {chapter_rel})
            self.assertEqual(json.loads((book/chapter_rel).read_bytes()),
                             {"p1": change1["text"], "leave": "保持。", "1": "脚注。"})
            journal = data/"contribution-undo"/f"{txn}.json"
            self.assertTrue(journal.is_file())
            self.assertEqual(json.loads(journal.read_bytes())["previous"], original_translation)
            after_tree = snapshot(data)
            self.assertEqual(post(endpoint, selection(change1), auth)[0], 409)
            undo = dict(edition="V1", transaction=txn)
            self.assertEqual(post(base+"/C002/contributions/undo", undo, auth)[0], 404)
            self.assertEqual(snapshot(data), after_tree)
            status, _, body = post(endpoint+"/undo", undo, auth)
            self.assertEqual(status, 200, body)
            restored = snapshot(book)
            self.assertEqual(set(restored), set(site_before))
            self.assertEqual({p: v for p, v in restored.items() if p != chapter_rel},
                             {p: v for p, v in site_before.items() if p != chapter_rel})
            restored_bytes = (book/chapter_rel).read_bytes()
            self.assertEqual(json.loads(restored_bytes), original_translation)
            # The importer may omit a terminal LF; undo's JSON writer emits one.
            # Do not allow changes to any other byte, including keys or values.
            allowed = [original_bytes]
            if not original_bytes.endswith(b"\n"):
                allowed.append(original_bytes + b"\n")
            self.assertIn(restored_bytes, allowed)
            self.assertFalse(journal.exists())
            undone_tree = snapshot(data)
            self.assertEqual(post(endpoint+"/undo", undo, auth)[0], 404)
            self.assertEqual(snapshot(data), undone_tree)
            status, _, body = post(endpoint, selection(change1), auth)
            self.assertEqual(status, 200, body)
            previous_txn = json.loads(body)["transaction"]
            change3 = dict(change1, previous=change1["text"], text="再次校订[^1]。")
            self.assertEqual(post(endpoint, selection(change3), auth)[0], 200)
            after_second = snapshot(data)
            self.assertEqual(post(endpoint+"/undo", dict(edition="V1", transaction=previous_txn), auth)[0], 409)
            self.assertEqual(snapshot(data), after_second)
        print("PASS real site importer, read-only preflight, single-chapter review/undo")

    def test_single_chapter_git_revision_patch(self):
        write(self.data/"原文/C001.json", [
            dict(id="p1", kind="paragraph", text="Original[^1]"),
            dict(id="1", kind="note", text="Note"),
            dict(id="keep", kind="paragraph", text="Keep"),
        ])
        write(self.data/"译文/zh/V1/C001.json", {"p1":"原译[^1]","1":"注","keep":"不改"})
        write(self.data/"原文/C002.json", [dict(id="p2",kind="paragraph",text="Other")])
        write(self.data/"译文/zh/V1/C002.json", {"p2":"第二章"})
        folder = self.publish_base()
        self.draft_edition("JA", "ja", "訳文[^1]")
        write(self.data/"译文/ja/JA/C001.json", {"p1":"訳文[^1]","1":"注釈","keep":"維持"})
        write(self.data/"译文/ja/JA/C002.json", {"p2":"第二章"})
        self.cli(edition="JA", append=True)
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        self.git("commit","-qm","approved Japanese")
        self.patch.unlink()
        # Existing book's exact committed bytes, including independent language.
        baseline = {f.relative_to(folder).as_posix():f.read_bytes()
                    for f in folder.rglob("*") if f.is_file()}
        head = self.git("rev-parse","HEAD").decode().strip()
        locator = json.loads((self.repo/"catalog.json").read_bytes())["books"][0]["locator"]["sha256"]
        bundle = self.tmp/"revision.json"
        change = {"chapter":"C001","id":"p1","previous":"原译[^1]","text":"校订[^1]"}
        payload = {"format":"open-book-library/revisions/2","book":{"id":"test-book","edition":"V1","title":"Private local label"},
                   "changes":[change],"images":[]}
        def invoke(p=payload, base=head, sha=locator, rights=True, source=None, expect=True):
            write(bundle,p)
            result=run(sys.executable,"-B",str(CLI.with_name("prepare_revision_pr.py")),str(bundle),
                "--repo",str(self.repo),"--id","test-book","--edition","V1","--chapter","C001",
                "--base-head",base,"--base-manifest",sha,"--patch",str(self.patch),
                *(["--confirm-public-rights"] if rights else []),*(["--source-catalog-url",source] if source else []),check=False)
            self.assertEqual(result.returncode==0,expect,result.stderr.decode(errors="replace"))
            self.assertEqual(self.git("status","--porcelain"),b"")
            return result
        for invalid in [
            dict(payload,changes=[dict(change,previous="stale")]),
            dict(payload,changes=[dict(change,text="missing note")]),
            dict(payload,changes=[dict(change,text="")]),
            dict(payload,changes=[dict(change,id="unknown")]),
            dict(payload,changes=[change,dict(change,chapter="C002",id="p2")]),
            dict(payload,changes=[change,change]),
            dict(payload,changes=[dict(change,private="SECRET")]),
            dict(payload,images=[{"chapter":"C001","id":"figure"}]),
            dict(payload,imagesUnavailable=True),
            dict(payload,book={"id":"wrong","edition":"V1"}),
            dict(payload,book={"id":"test-book","edition":"JA"}),
        ]:
            invoke(invalid,expect=False)
            self.assertFalse(self.patch.exists())
        invoke(base="0"*40,expect=False)
        invoke(sha="0"*64,expect=False)
        invoke(rights=False,expect=False)
        self.patch.write_bytes(b"keep existing")
        invoke(expect=False)
        self.assertEqual(self.patch.read_bytes(),b"keep existing")
        self.patch.unlink()
        canonical = 'https://raw.githubusercontent.com/example/library/main/catalog.json'
        source_id = hashlib.sha256(canonical.encode()).hexdigest()
        runtime_id = 'r' + hashlib.sha256((source_id+':test-book').encode()).hexdigest()
        reader_bundle = dict(payload,book=dict(payload['book'],id=runtime_id))
        invoke(reader_bundle,expect=False)
        invoke(reader_bundle,source='https://wrong.example/catalog.json',expect=False)
        invoke(source=canonical,expect=False)
        invoke()
        self.patch.unlink()
        result=invoke(reader_bundle,source=canonical)
        self.assertIn(head.encode(),result.stdout)
        self.assertNotIn(b"Private local label",self.patch.read_bytes())
        self.assertEqual(self.git("rev-parse","HEAD").decode().strip(),head)
        self.git("apply","--check",str(self.patch))
        self.git("-c","core.autocrlf=false","apply","--index",str(self.patch))
        changed={p.decode() for p in self.git("diff","--cached","--name-only","-z").split(b"\0") if p}
        self.assertEqual(changed,{"catalog.json","同名作品/manifest.json","同名作品/数据/译文/zh/V1/C001.json"})
        self.assertEqual(json.loads((folder/"数据/译文/zh/V1/C001.json").read_bytes()),
                         {"p1":"校订[^1]","1":"注","keep":"不改"})
        for path,old in baseline.items():
            if path not in {"manifest.json","数据/译文/zh/V1/C001.json"}:
                self.assertEqual((folder/path).read_bytes(),old,path)
        self.git("commit","-qm","reviewed paragraph")
        clone=self.tmp/"revision-reader"
        run("git","clone","--quiet","--no-local",self.repo,clone)
        [entry]=json.loads((clone/"catalog.json").read_bytes())["books"]
        manifest=(clone/entry["locator"]["manifest"]).read_bytes()
        self.assertEqual(hashlib.sha256(manifest).hexdigest(),entry["locator"]["sha256"])
        for item in json.loads(manifest)["files"]:
            data=(clone/entry["path"]/item["path"]).read_bytes()
            self.assertEqual((len(data),hashlib.sha256(data).hexdigest()),(item["bytes"],item["sha256"]))
        if os.environ.get("OPENBOOK_RUST_BIN"):
            sys.path.insert(0,str(CLI.parents[2]/"app"/"tests"))
            from contract import request,server
            with server(self.tmp,self.tmp/"revision-data",Path(os.environ["OPENBOOK_RUST_BIN"]).resolve(strict=True),direct=clone) as port:
                status,_,body=request(port,"/api/books")
                self.assertEqual(status,200)
                book=next(b for b in json.loads(body)["books"] if b["title"]=="同名作品")
                for edition,expected in (("V1","校订[^1]"),("JA","訳文[^1]")):
                    status,_,body=request(port,f"/api/book/{book['id']}/chapter/C001?edition={edition}")
                    self.assertEqual(status,200)
                    self.assertEqual(next(b for b in json.loads(body) if b["id"]=="p1")["translated"],expected)

    def test_git_revision_rejects_change_to_other_edition_fallback(self):
        folder=self.publish_base()
        # Model a legitimate legacy published V2 with no explicit p1,
        # so its effective same-language text inherits V1.
        write(folder/"数据/译文/zh/V2/C001.json",{})
        meta_path=folder/"数据/项目.json"
        meta=json.loads(meta_path.read_bytes())
        meta["edition_languages"]={"V1":"zh","V2":"zh"}
        write(meta_path,meta)
        sys.path.insert(0,str(CLI.parent))
        from prepare_book_pr import entry
        refreshed=entry(folder,"test-book","V1","同名作品")
        catalog=json.loads((self.repo/"catalog.json").read_bytes())
        catalog["books"][0]=refreshed
        write(self.repo/"catalog.json",catalog)
        self.git("add","--all")
        self.git("commit","-qm","sparse historical V2")
        head=self.git("rev-parse","HEAD").decode().strip()
        bundle=self.tmp/"revision.json"
        write(bundle,{"format":"open-book-library/revisions/1","book":{"id":"test-book","edition":"V1"},
                      "changes":[{"chapter":"C001","id":"p1","previous":"一部新作。","text":"新改。"}]})
        result=run(sys.executable,"-B",str(CLI.with_name("prepare_revision_pr.py")),str(bundle),"--repo",str(self.repo),
                   "--id","test-book","--edition","V1","--chapter","C001","--base-head",head,
                   "--base-manifest",refreshed["locator"]["sha256"],"--patch",str(self.patch),"--confirm-public-rights",check=False)
        self.assertNotEqual(result.returncode,0)
        self.assertIn("回退".encode(),result.stderr)
        self.assertFalse(self.patch.exists())
        self.assertEqual(self.git("status","--porcelain"),b"")

    def test_existing_patch_is_untouched(self):
        self.patch.write_bytes(b"mine")
        self.cli(expect=False)
        self.assertEqual(self.patch.read_bytes(),b"mine")


if __name__ == "__main__":
    unittest.main()
