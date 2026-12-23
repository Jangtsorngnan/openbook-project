"""Offline CLI coverage for source-token budgeting and unstructured draft compatibility."""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

S = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(S))
import api_batch_translator as api
from init_book import initialize
from library import atomic, dump


class TokenBudgetCLI(unittest.TestCase):
    def run_cli(self, *args):
        with patch.object(sys, "argv", ["api_batch_translator.py", *map(str, args)]), \
             contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(out):
            api.main()
            return out.getvalue()

    def test_standard_and_legacy(self):
        with tempfile.TemporaryDirectory() as tmp:
            book = Path(tmp) / "书"; initialize(book, "书")
            ids = list(map(str, range(27)))
            texts = ["文"] * 25 + ["字" * 9000, "结尾"]
            rows = [dict(id=i, kind="paragraph", text=t, location="p1") for i, t in zip(ids, texts)]
            atomic(book / "数据/原文/C001.json", dump(rows))
            args = ("--project", book)
            call = ("--api-key", "mock", "--base-url", "https://example.invalid", "--model", "mock")
            groups = []
            def mock_reply(batch, field, *unused):
                group = batch["keys"] if isinstance(batch, dict) else [b["id"] for b in batch]
                groups.append(group)
                return [{"id": i, field:"完成"} for i in group]
            with patch.object(api, "call_ai_api", side_effect=mock_reply), patch.object(api.time, "sleep"):
                self.assertIn("3 批", self.run_cli(*args, "--dry-run"))
                self.assertIn("3 批", self.run_cli(*args, "--tokens", 5000, "--dry-run"))
                self.assertIn("6 批", self.run_cli(*args, "--batch-size", 5, "--dry-run"))
                self.assertEqual(groups, [])
                self.run_cli(*args, *call)
                self.assertEqual(groups, [ids[:25], ids[25:26], ids[-1:]])
                self.assertIn("0 批", self.run_cli(*args, *call))
                self.assertEqual(len(groups), 3)
                legacy = Path(tmp) / "legacy"; legacy.mkdir(); path = legacy / "C001.json"
                for overrides, expected in [((), [12, 12, 3]), (("--batch-size", "17"), [17, 10])]:
                    atomic(path, dump([{"id": i, "old_source": t} for i,t in zip(ids,texts)]))
                    groups.clear()
                    self.run_cli("--draft-dir", legacy, *call, *overrides)
                    self.assertEqual([len(g) for g in groups], expected)
                    self.assertTrue(all(b["V1"]=="完成" for b in json.loads(path.read_bytes())))
                for invalid in [("--draft-dir", legacy, "--tokens", 5000),
                                (*args, "--tokens", 0), (*args, "--batch-size", -1),
                                (*args, "--batch-size", 5, "--tokens", 5000)]:
                    with self.assertRaises(SystemExit):
                        self.run_cli(*invalid, *call)


if __name__ == "__main__":
    unittest.main()
