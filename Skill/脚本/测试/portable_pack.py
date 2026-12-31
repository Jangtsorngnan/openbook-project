"""Real ZIP CLI fixtures; no network or persistent input modifications."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

CLI = Path(__file__).resolve().parents[1] / "pack_book.py"


def write(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes((json.dumps(obj, ensure_ascii=False) + "\n").encode())


class PackTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.book = self.root / "离线书"
        self.data = self.book / "数据"
        write(self.data / "项目.json", dict(title="示范书", source_language="en",
              edition="V1", edition_languages={"V1":"zh","V2":"zh","JA":"ja"}))
        write(self.data / "原文/C001.json", [
              dict(id="p1",kind="paragraph",text="Hello."),
              dict(id="p2",kind="figure",asset="数据/资源/原文/图片/cover.png")])
        write(self.data / "原文/C002.json", [dict(id="p3",kind="paragraph",text="World.")])
        write(self.data / "译文/zh/V1/C001.json", {"p1":"你好。"})
        write(self.data / "译文/zh/V1/C002.json", {"p3":"世界。"})
        write(self.data / "译文/zh/V2/C001.json", {"p1":""})
        write(self.data / "译文/ja/JA/C001.json", {"p1":"こんにちは。"})
        write(self.data / "参考/版本继承/V2.json", {"base":"V1","pending":{}})
        write(self.data / "术语库.json", [{"source":"world","target":"世界"}])
        write(self.data / "_工作/private.json", {"password":"NOT_A_BOOK_FILE"})
        write(self.book / "app/config.json", {"token":"NOT_A_BOOK_FILE"})
        write(self.data / "参考/other.json", {"password":"NOT_A_BOOK_FILE"})
        write(self.book / "manifest.json", {"id":"known-book"})
        (self.data/"进度.md").write_text("本书进度", encoding="utf8")
        (self.data/"参考/本书约定.md").write_text("本书规则",encoding="utf8")
        img = self.data/"资源/原文/图片/cover.png"
        img.parent.mkdir(parents=True)
        img.write_bytes(b"\x89PNG\r\n\x1a\nfixture")
        self.out = self.root/"portable.zip"

    def cli(self, expected=True, output=None):
        result = subprocess.run([sys.executable,"-B",str(CLI),str(self.book),"--out",str(output or self.out)],
                                capture_output=True)
        self.assertEqual(result.returncode==0, expected, result.stderr.decode(errors="replace"))
        return result

    def test_full_book_preserves_bytes_and_identity(self):
        before = {p.relative_to(self.book).as_posix():p.read_bytes()
                  for p in self.book.rglob("*") if p.is_file()}
        self.cli()
        after = {p.relative_to(self.book).as_posix():p.read_bytes() for p in self.book.rglob("*") if p.is_file()}
        self.assertEqual(before, after)
        with zipfile.ZipFile(self.out) as z:
            self.assertIsNone(z.testzip())
            prefix = "离线书/"
            manifest = json.loads(z.read(prefix+"manifest.json"))
            self.assertEqual(manifest["schema"], 1)
            self.assertEqual(manifest["id"],"known-book")
            self.assertEqual(manifest["edition"],"V1")
            self.assertEqual(manifest["chapters"],["C001","C002"])
            members = {f["path"] for f in manifest["files"]}
            self.assertEqual(set(z.namelist()),{prefix+"manifest.json"}|{prefix+p for p in members})
            self.assertEqual(members, {p for p in before if p.startswith("数据/") and
                             p not in {"数据/_工作/private.json","数据/参考/other.json"}})
            for item in manifest["files"]:
                content=z.read(prefix+item["path"])
                self.assertEqual(content, before[item["path"]])
                self.assertEqual(item["bytes"],len(content))
                self.assertEqual(item["sha256"],hashlib.sha256(content).hexdigest())
            self.assertEqual(manifest["bytes"],sum(f["bytes"] for f in manifest["files"]))
            self.assertFalse(any(info.is_dir() for info in z.infolist()))
            self.assertTrue(all(info.compress_type in (zipfile.ZIP_STORED,zipfile.ZIP_DEFLATED) for info in z.infolist()))

    def test_refuses_overwrite_and_output_within_book(self):
        self.out.write_bytes(b"mine")
        self.cli(False)
        self.assertEqual(self.out.read_bytes(),b"mine")
        self.cli(False,self.book/"inside.zip")
        self.assertFalse((self.book/"inside.zip").exists())

    def test_rejects_secrets_bad_ids_missing_assets(self):
        meta_path = self.data/"项目.json"
        meta = json.loads(meta_path.read_bytes())
        write(meta_path, dict(meta, api_key="credential"))
        self.cli(False)
        self.assertFalse(self.out.exists())
        write(meta_path,dict(meta,year=float("nan")))
        self.cli(False)
        write(meta_path,meta)
        write(self.data/"译文/zh/V2/C001.json",{"unknown":"bad"})
        self.cli(False)
        write(self.data/"译文/zh/V2/C001.json",{"p1":""})
        (self.data/"资源/原文/图片/cover.png").unlink()
        self.cli(False)
        self.assertFalse(self.out.exists())

    def test_rejects_nonlowercase_json_extensions(self):
        for rel in ("原文/C003.JSON","译文/zh/V2/C002.Json","参考/版本继承/V1.JSON"):
            path = self.data / rel
            write(path, {"unexpected":"should not enter portable package"})
            self.cli(False)
            self.assertFalse(self.out.exists())
            path.unlink()
        self.cli()

    def test_rejects_normalized_directory_collision(self):
        paths = [self.data/"资源"/"café"/"one.png", self.data/"资源"/"cafe\u0301"/"two.png"]
        for path in paths:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"test")
        if paths[0].parent.samefile(paths[1].parent):
            self.skipTest("filesystem normalizes Unicode paths")
        self.cli(False)
        self.assertFalse(self.out.exists())

    def test_refuses_oversize(self):
        with (self.data/"资源/large.png").open("wb") as output:
            output.truncate((32<<20)+1)
        self.cli(False)
        self.assertFalse(self.out.exists())

    @unittest.skipIf(os.name=="nt","symlink creation may require privileges")
    def test_refuses_symlink(self):
        outside=self.root/"outside.png"
        outside.write_bytes(b"outside")
        (self.data/"资源/link.png").symlink_to(outside)
        self.cli(False)
        self.assertFalse(self.out.exists())

    def test_legacy_source_only(self):
        import shutil
        for name in ("译文/zh/V1","译文/zh/V2","译文/ja/JA","参考/版本继承"):
            shutil.rmtree(self.data/name)
        self.cli()
        with zipfile.ZipFile(self.out) as z:
            manifest=json.loads(z.read("离线书/manifest.json"))
            self.assertEqual(manifest["edition"],"V1")
            self.assertFalse(any("/V1/" in p for p in z.namelist()))


if __name__ == "__main__":
    unittest.main()
