"""Exercise CLI batching and one-pass API translation without any network access."""
import contextlib
import io
import json
import runpy
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

S = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(S))
from batches import DEFAULT_BATCH_TOKENS, chunks, estimate_tokens, tasks
from init_book import initialize
from library import atomic, dump


class OnePass(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.book = Path(temp.name) / "样本"
        initialize(self.book, "样本")
        rows = [dict(id=str(i), kind="paragraph", text=text, location="p1")
                for i, text in enumerate(("言葉", "ふたつ", "三个汉字。", "끝", "日本語"))]
        atomic(self.book / "数据/原文/C001.json", dump(rows))

    def cli(self, script, *args):
        with patch.object(sys, "argv", [script, *map(str, args)]), \
             contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(out):
            runpy.run_path(str(S / script), run_name="__main__")
            return out.getvalue()

    def test_character_limit(self):
        self.cli("batches.py", "prepare", self.book, "--version", "V1", "--chars", 4)
        batches = sorted((self.book / "数据/_工作/V1").glob("*/输入/*.json"))
        keys = [json.loads(p.read_text())["keys"] for p in batches]
        self.assertEqual(keys, [["0"], ["1"], ["2"], ["3", "4"]])
        with self.assertRaises(SystemExit):
            self.cli("batches.py", "prepare", self.book, "--version", "V1", "--chars", 4, "--words", 4)

    def test_default_budget_and_indivisible_source(self):
        texts = ["短文。"] * 29 + ["plain English text", "日本語", "𠮷🙂漢字" * 1000, "終"]
        rows = [dict(id=str(i), kind="paragraph", location="p1", text=t) for i,t in enumerate(texts)]
        atomic(self.book / "数据/原文/C001.json", dump(rows))
        self.cli("batches.py", "prepare", self.book, "--version", "V1")
        inputs = sorted((self.book / "数据/_工作/V1").glob("*/输入/*.json"))
        generated = [json.loads(p.read_text()) for p in inputs]
        self.assertEqual(DEFAULT_BATCH_TOKENS, 5000)
        self.assertEqual([len(b["blocks"]) for b in generated], [31, 1, 1])
        self.assertEqual([r["text"] for b in generated for r in b["blocks"]], texts)
        self.assertGreater(estimate_tokens(texts[-2]), DEFAULT_BATCH_TOKENS)
        self.assertEqual([len(b["keys"]) for b in tasks(self.book,"V1",size=24)], [24, 9])
        self.assertEqual(generated[0]["context"]["after"][0]["text"], texts[-2])

    def test_explicit_tokens_and_boundaries(self):
        rows = [{"text":t} for t in ("hello", "你好", "日本語", "𠮷🙂")]
        budget = sum(estimate_tokens(i["text"]) for i in rows[:2])
        self.assertGreater(estimate_tokens("言葉"*10), estimate_tokens("hi"))
        self.assertEqual(next(chunks(rows,tokens=budget)), rows[:2])
        self.assertEqual(list(chunks(rows,tokens=1)), [[r] for r in rows])
        self.cli("batches.py", "prepare", self.book, "--version", "V1", "--tokens", 1)
        self.assertEqual(len(list((self.book/"数据/_工作/V1").glob("*/输入/*.json"))), 5)
        for arg in ("--size", "--chars", "--words"):
            with self.subTest(arg=arg), self.assertRaises(SystemExit):
                self.cli("batches.py", "prepare", self.book, "--version", "V1", "--tokens", 2, arg, 1)
        with self.assertRaises(ValueError):
            list(tasks(self.book, "V1", tokens=0))

    def test_dry_run_and_unspecified_provider(self):
        request = Mock()
        with patch.dict("os.environ", {}, clear=True), patch.dict(sys.modules, {"requests": request}):
            self.assertIn("仅预览", self.cli("api_batch_translator.py", "--project", self.book, "--dry-run"))
            with self.assertRaises(SystemExit):
                self.cli("api_batch_translator.py", "--project", self.book, "--api-key", "test-key")
        request.post.assert_not_called()
        self.assertFalse((self.book / "数据/译文/zh/V1/C001.json").exists())

    def test_retry_only_failed_batch_then_no_repeat(self):
        calls = []
        fail_once = [True]
        def reply(url, **kwargs):
            self.assertEqual(url, "https://example.invalid/api/chat/completions")
            payload = kwargs["json"]
            self.assertEqual(payload["model"], "mock")
            batch = json.loads(payload["messages"][1]["content"])
            self.assertIn("context", batch)
            calls.extend(batch["keys"])
            answer = [dict(id=row["id"], V1="译" + row["text"]) for row in batch["blocks"]]
            if "2" in batch["keys"] and fail_once:
                fail_once.clear()
                answer.pop()
            return SimpleNamespace(status_code=200, json=lambda: {"choices":[{"message":{"content":json.dumps(answer)}}]})
        request = SimpleNamespace(post=Mock(side_effect=reply))
        args = ["--project", self.book, "--batch-size", 2]
        env = {"LLM_BASE_URL":"https://example.invalid/api","LLM_MODEL_NAME":"mock","LLM_API_KEY":"test-key"}
        with patch.dict("os.environ", env, clear=True), patch.dict(sys.modules, {"requests":request}), patch("time.sleep"):
            target = self.book / "数据/译文/zh/V1/C001.json"
            with self.assertRaisesRegex(ValueError, "未返回完整批次"):
                self.cli("api_batch_translator.py", *args)
            self.assertEqual(set(json.loads(target.read_bytes())), {"0", "1"})
            self.cli("api_batch_translator.py", *args)
            before = target.read_bytes()
            self.assertIn("0 批", self.cli("api_batch_translator.py", *args))
            self.assertEqual(before, target.read_bytes())
        self.assertEqual(calls, list("0123234"))
        self.assertEqual(request.post.call_count, 4)


if __name__ == "__main__":
    unittest.main()
