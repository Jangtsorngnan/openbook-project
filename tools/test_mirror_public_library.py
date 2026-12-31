"""离线验收；Git 在两个裸仓库间实际 fetch/push，不使用账号或网络。"""
import contextlib
import hashlib
import io
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import mirror_public_library as mirror


class MirrorTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.src, self.dst, self.w = [base / name for name in ("official", "domestic", "author")]
        for repo in (self.src, self.dst):
            self.git("init", "--bare", "--template=", "-q", str(repo))
        self.git("init", "--template=", "-q", "-b", "main", str(self.w))
        self.publish()

    @staticmethod
    def git(*args, cwd=None):
        return subprocess.check_output(["git", "-c", "user.name=Fixture", "-c", "user.email=test@invalid",
                                        "-c", "core.autocrlf=false", *args], cwd=cwd, stderr=subprocess.PIPE)

    def publish(self, content=b"first", damage=None, edition=None, rights=None):
        def dump(name, value):
            path = self.w / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")
            return hashlib.sha256(path.read_bytes()).hexdigest()
        rel = "数据/原文/C001.json"
        path = self.w / "sample" / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        files = [{"path": rel, "bytes": len(content), "sha256": hashlib.sha256(content).hexdigest()}]
        if damage == "digest":
            files[0]["sha256"] = "0"*64
        if damage == "path":
            files[0]["path"] = "数据/../outside"
        if edition:
            dump("sample/数据/项目.json", {"edition_languages": {edition: "ja"}})
            dump(f"sample/数据/译文/ja/{edition}/C001.json", {"1": "訳"})
            dump(f"sample/数据/参考/版本继承/{edition}.json", {"base": "source", "pending": {}})
            for p in (self.w / "sample" / "数据").rglob("*.json"):
                local = p.relative_to(self.w / "sample").as_posix()
                if local != rel:
                    payload = p.read_bytes()
                    files.append({"path": local, "bytes": len(payload),
                                  "sha256": hashlib.sha256(payload).hexdigest()})
        if rights:
            path = self.w / "sample" / "RIGHTS" / rights[0]
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(rights[1])
        total = sum(f["bytes"] for f in files)
        manifest = dump("sample/manifest.json", dict(schema=1, id="sam", edition="V1", chapters=["C001"],
                                                      bytes=total, files=files))
        dump("catalog.json", dict(schema=1, books=[dict(id="sam", path="sample", title="书", bytes=total,
             locator=dict(kind="repo-relative", manifest="sample/manifest.json",
                          sha256=None if damage == "missing" else manifest))]))
        self.git("add", "--all", cwd=self.w)
        self.git("commit", "-qm", "catalog", cwd=self.w)
        self.git("push", "-q", str(self.src), "main", cwd=self.w)
        return self.git("rev-parse", "HEAD", cwd=self.w).strip()

    def refs(self):
        return self.git("for-each-ref", "--format=%(refname) %(objectname)", cwd=self.dst)

    def run_cli(self, *args):
        # Substitute transport only after URL/visibility validation; same CLI, real Git and integrity checks.
        target = "https://gitee.com/fixture/books.git"
        transport = mirror.sync
        def local(source, dest, apply):
            self.assertEqual((source, dest), (mirror.SOURCE, target))
            return transport(str(self.src), str(self.dst), apply, protocol="file")
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(mirror, "sync", side_effect=local), mock.patch.object(mirror, "require_public") as pub:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                status = mirror.main(["--target", target, *args])
            self.assertEqual(pub.call_count, 2)
        return status, out.getvalue(), err.getvalue()

    def test_dry_apply_idempotent_then_fast_forward(self):
        self.git("tag", "extra-tag", cwd=self.w)
        self.git("push", "-q", str(self.src), "refs/tags/extra-tag", "main:refs/heads/extra", cwd=self.w)
        self.assertEqual(self.run_cli()[0], 0)
        self.assertEqual(self.refs(), b"")
        self.assertEqual(self.run_cli("--apply")[0], 0)
        self.assertIn("已一致", self.run_cli("--apply")[1])
        newer = self.publish(b"new")
        self.assertEqual(self.run_cli("--apply")[0], 0)
        self.assertEqual(self.refs(), b"refs/heads/main " + newer + b"\n")

    def test_bad_data_leaves_previous_tip(self):
        self.assertEqual(self.run_cli("--apply")[0], 0)
        old = self.refs()
        for problem in ("digest", "path", "missing"):
            with self.subTest(problem=problem):
                self.publish(problem.encode(), problem)
                self.assertEqual(self.run_cli("--apply")[0], 1)
                self.assertEqual(self.refs(), old)

    def test_divergent_or_nonempty_without_main(self):
        self.assertEqual(self.run_cli("--apply")[0], 0)
        self.git("commit", "--allow-empty", "-qm", "target-side", cwd=self.w)
        self.git("push", "-q", str(self.dst), "main", cwd=self.w)
        self.git("switch", "--detach", "HEAD~", cwd=self.w)
        self.git("commit", "--allow-empty", "-qm", "source-side", cwd=self.w)
        self.git("push", "-q", str(self.src), "HEAD:refs/heads/main", cwd=self.w)
        old = self.refs()
        self.assertEqual(self.run_cli("--apply")[0], 1)
        self.assertEqual(self.refs(), old)
        self.git("branch", "-m", "main", "other", cwd=self.dst)
        old = self.refs()
        self.assertEqual(self.run_cli("--apply")[0], 1)
        self.assertEqual(self.refs(), old)

    def test_appended_edition_notice(self):
        self.assertEqual(self.run_cli("--apply")[0], 0)
        # Same files created by the append-edition contribution workflow.
        tip = self.publish(edition="JA", rights=("JA.md", "公版翻译来源".encode()))
        self.assertEqual(self.run_cli("--apply")[0], 0)
        self.assertEqual(self.refs(), b"refs/heads/main " + tip + b"\n")
        for bad in (("other.md", b"unregistered"), ("JA.md", b"z" * (32*1024+1)),
                    ("JA.md", b"\xff"), ("JA.md", b"\x00")):
            self.publish(edition="JA", rights=bad)
            self.assertEqual(self.run_cli("--apply")[0], 1)
            self.assertEqual(self.refs(), b"refs/heads/main " + tip + b"\n")
            if bad[0] == "other.md":
                (self.w / "sample" / "RIGHTS" / bad[0]).unlink()

    def test_endpoints_are_explicit_and_public_only(self):
        for bad in ("file:///tmp/x", "https://github.com/test/books.git", "https://gitee.com/a/b.git?token=x",
                    "https://user@gitee.com/a/b.git", "https://gitee.com/a/b.git#main"):
            with self.subTest(url=bad), self.assertRaises(ValueError), mock.patch.object(mirror, "require_public") as pub:
                mirror.endpoints(bad)
            pub.assert_not_called()
        with mock.patch.object(mirror, "require_public", side_effect=ValueError), mock.patch.object(mirror, "sync") as sync:
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(mirror.main(["--target", "https://gitee.com/a/b.git", "--apply"]), 1)
            sync.assert_not_called()
        for option in ("--force", "--source=elsewhere", "--mirror", "--ref=dev"):
            with self.subTest(option=option), self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                mirror.main(["--target", "https://gitee.com/a/b.git", option])


if __name__ == "__main__":
    unittest.main()
