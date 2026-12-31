"""Portable ZIP round trips and independent public-edition export regressions."""
import hashlib
import json
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
import warnings
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from pack_book import pack
from unpack_book import unpack
from publish_book import export


def write(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes((json.dumps(obj, ensure_ascii=False)+"\n").encode())


def tree(folder):
    return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*") if p.is_file()}


class Portable(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.book = self.root/"目录非标题"
        self.data = self.book/"数据"
        write(self.data/"项目.json", dict(title="测试书", author="作者", edition="V2", source_language="en",
            edition_languages={"V1":"zh", "V2":"zh", "JA":"ja"}, public_tags=[f"tag{i}" for i in range(10)],
            reader_id="b0123456789ab"))
        write(self.data/"原文/C001.json", [
            dict(id="a",kind="paragraph",text="First."), dict(id="b",kind="paragraph",text="Second.")])
        write(self.data/"原文/C002.json", [dict(id="c",kind="paragraph",text="Third.")])
        write(self.data/"译文/zh/V1/C001.json", {"a":"旧一", "b":"旧二"})
        write(self.data/"译文/zh/V1/C002.json", {"c":"旧三"})
        write(self.data/"译文/zh/V2/C001.json", {"a":"新一", "b":""})
        write(self.data/"译文/ja/JA/C001.json", {"a":"日本語"})
        write(self.data/"术语库.json", [{"source":"First", "target":"第一"}])
        (self.data/"进度.md").write_text("本地进度", "utf-8")
        write(self.data/"参考/版本继承/JA.json", {"base":"source","pending":{}})
        (self.data/"资源").mkdir()
        (self.data/"资源/封面.png").write_bytes(b"\x89PNG\r\n\x1a\nsample")
        self.target = self.root/"private"
        self.target.mkdir()
        self.zip = self.root/"book.zip"

    def packed(self):
        pack(self.book, self.zip)

    def changed_zip(self, change):
        path = self.root/"bad.zip"
        with zipfile.ZipFile(self.zip) as z:
            entries = {i.filename:z.read(i) for i in z.infolist()}
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as z:
                change(entries,z)
                for name, body in entries.items():
                    z.writestr(name,body)
        return path

    def fails_without_write(self, archive):
        before = tree(self.target)
        with self.assertRaises((ValueError,OSError,zipfile.BadZipFile)):
            unpack(archive,self.target)
        self.assertEqual(tree(self.target),before)
        self.assertFalse(any(p.name.startswith(".openbook-") for p in self.target.iterdir()))

    def test_pack_cli_round_trip_preserves_raw_legacy_chapters_and_versions(self):
        before = tree(self.book)
        self.packed()
        cli = Path(__file__).resolve().parents[1]/"unpack_book.py"
        subprocess.run([sys.executable,"-B",str(cli),str(self.zip),"--root",str(self.target)],check=True)
        restored = self.target/self.book.name
        self.assertEqual(tree(restored/"数据"), tree(self.data))
        self.assertEqual(tree(self.book), before)
        self.fails_without_write(self.zip)

    def test_reject_wrong_hash_path_link_duplicate_and_unknown(self):
        self.packed()
        name = f"{self.book.name}/数据/译文/zh/V1/C001.json"
        def corrupt(entries,z):
            entries[name] = entries[name].replace("旧一".encode(),"坏一".encode())
        def traversal(entries,z): z.writestr("../outside",b"no")
        def link(entries,z):
            item=zipfile.ZipInfo(f"{self.book.name}/数据/资源/link.png")
            item.create_system=3
            item.external_attr=(stat.S_IFLNK|0o777)<<16
            z.writestr(item,b"../../outside")
        def duplicate(entries,z): z.writestr(name,entries[name])
        def unknown(entries,z): z.writestr(f"{self.book.name}/数据/_工作/secret.json",b"{}")
        def uppercase(entries,z): z.writestr(name.replace("V1","v1"),entries[name])
        for mutate in (corrupt,traversal,link,duplicate,unknown,uppercase):
            self.fails_without_write(self.changed_zip(mutate))
        self.assertFalse((self.root/"outside").exists())

    def test_reader_id_collision_and_empty_existing_book_folder(self):
        self.packed()
        existing=self.target/"renamed"
        write(existing/"数据/项目.json", {"reader_id":"b0123456789ab"})
        self.fails_without_write(self.zip)
        shutil.rmtree(existing)
        (self.target/self.book.name).mkdir()
        self.fails_without_write(self.zip)
        self.assertTrue((self.target/self.book.name).is_dir())

    def test_public_sparse_rejects_by_default_and_explicit_materialize(self):
        old=tree(self.book)
        out=self.root/"published"
        with self.assertRaisesRegex(ValueError,"materialize"):
            export(self.book,"V2",out)
        self.assertFalse(out.exists())
        export(self.book,"V2",out,materialize=True)
        self.assertEqual(json.loads((out/"数据/译文/zh/V2/C001.json").read_bytes()),{"a":"新一","b":"旧二"})
        self.assertEqual(json.loads((out/"数据/译文/zh/V2/C002.json").read_bytes()),{"c":"旧三"})
        self.assertTrue((out/"数据/参考/版本继承/V2.json").is_file())
        self.assertFalse((out/"数据/译文/zh/V1").exists())
        self.assertEqual(tree(self.book),old)

    def test_independent_snapshot_clear_and_other_language_never_resurrect(self):
        write(self.data/"参考/版本继承/V2.json", {"base":"V1","pending":{"a":"private-fingerprint"}})
        out=self.root/"independent"
        export(self.book,"V2",out,materialize=True)
        self.assertEqual(json.loads((out/"数据/译文/zh/V2/C001.json").read_bytes()),{"a":"新一","b":""})
        self.assertFalse((out/"数据/译文/zh/V2/C002.json").exists())
        self.assertEqual(json.loads((out/"数据/参考/版本继承/V2.json").read_bytes()),
                         {"base":"source","pending":{}})
        # V3 with no same-language parent: old Chinese V1/V2 may not fill Japanese.
        write(self.data/"译文/ja/V3/C001.json",{"a":"日本語"})
        meta=json.loads((self.data/"项目.json").read_bytes())
        meta["edition_languages"]["V3"]="ja"
        write(self.data/"项目.json",meta)
        ja=self.root/"japanese"
        export(self.book,"V3",ja,materialize=True)
        self.assertEqual(json.loads((ja/"数据/译文/ja/V3/C001.json").read_bytes()),{"a":"日本語"})
        self.assertFalse((ja/"数据/译文/ja/V3/C002.json").exists())

    def test_ambiguous_numeric_rank_or_lowercase_parent_is_not_materialized(self):
        meta=json.loads((self.data/"项目.json").read_bytes())
        meta["edition_languages"]["v0"]="zh"
        write(self.data/"项目.json",meta)
        write(self.data/"译文/zh/v0/C001.json",{"a":"歧义"})
        with self.assertRaisesRegex(ValueError,"歧义"):
            export(self.book,"V2",self.root/"lowercase",materialize=True)
        shutil.rmtree(self.data/"译文/zh/v0")
        meta["edition_languages"]["V02"]="zh"
        write(self.data/"项目.json",meta)
        write(self.data/"译文/zh/V02/C001.json",{"a":"等价"})
        with self.assertRaisesRegex(ValueError,"歧义"):
            export(self.book,"V2",self.root/"equal",materialize=True)
        # Once an explicit standalone snapshot exists, both readers ignore older versions.
        write(self.data/"参考/版本继承/V2.json",{"base":"source","pending":{}})
        out=self.root/"safe-snapshot"
        export(self.book,"V2",out,materialize=True)
        self.assertEqual(json.loads((out/"数据/译文/zh/V2/C001.json").read_bytes()),{"a":"新一","b":""})

    def test_v1_v0_and_out_of_range_numbers_require_explicit_snapshot(self):
        meta=json.loads((self.data/"项目.json").read_bytes())
        meta["edition_languages"]["V0"]="zh"
        write(self.data/"项目.json",meta)
        write(self.data/"译文/zh/V0/C001.json",{"b":"旧零"})
        with self.assertRaisesRegex(ValueError,"歧义"):
            export(self.book,"V1",self.root/"v1-v0",materialize=True)
        huge="V9223372036854775808"
        meta["edition_languages"][huge]="zh"
        write(self.data/"项目.json",meta)
        write(self.data/"译文/zh"/huge/"C001.json",{"a":"大版本号"})
        with self.assertRaisesRegex(ValueError,"整数范围"):
            export(self.book,huge,self.root/"huge",materialize=True)


if __name__=="__main__":
    unittest.main()
