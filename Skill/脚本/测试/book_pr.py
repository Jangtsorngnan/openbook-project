"""Offline CLI test: generate/review/apply a new book patch in a throwaway Git library."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

CLI = Path(__file__).resolve().parents[1] / "prepare_book_pr.py"


def run(*args, cwd=None, check=True):
    r = subprocess.run(args, cwd=cwd, capture_output=True)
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
        write(self.data/"V1"/"C001.json",{"p1":"一部新作。"})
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
        self.assertEqual(json.loads((clone/"test-book"/"数据"/"V1"/"C001.json").read_bytes())["p1"],"一部新作。")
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
        write(self.data/name/"C001.json",{"p1":translation})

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
        self.assertEqual(json.loads((clone_book/"数据/V2/C001.json").read_bytes()),{"p1":"新版译文。"})
        self.assertEqual(json.loads((clone_book/"数据/JA/C001.json").read_bytes()),{"p1":"新しい物語。"})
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
        write(folder/"数据/V1/C001.json",{"p1":"changed"})
        self.cli(edition="V2",append=True)
        self.patch.unlink()
        self.git("add","同名作品/数据/V1/C001.json")
        self.git("commit","-qm","tampered published file")
        self.cli(edition="V2",append=True,expect=False)
        self.assertFalse(self.patch.exists())

    def test_existing_patch_is_untouched(self):
        self.patch.write_bytes(b"mine")
        self.cli(expect=False)
        self.assertEqual(self.patch.read_bytes(),b"mine")


if __name__ == "__main__":
    unittest.main()
