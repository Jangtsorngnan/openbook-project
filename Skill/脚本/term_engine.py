# -*- coding: utf-8 -*-
"""
term_engine.py - 通用学术术语管理与滚动注入引擎。
支持：
  1. 术语库加载与多格式导出 (JSON / CSV / DOCX)
  2. 针对待译文本片段的命中词精准检索（按需注入，杜绝全量术语灌水）
  3. 滚动术语沉淀（从各批次输出中动态抽取、累积新术语并更新项目术语库）
"""

import csv
import io
import json
import re
import sys
from pathlib import Path


HAN = re.compile(r"[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\U00020000-\U000323af]")

# 确保在 Windows 控制台输出中文时不乱码
if sys.platform == "win32":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass


class TermEngine:
    def __init__(self, project_root, glossary=None):
        self.root = Path(project_root)
        options = [self.root/"数据/术语库.json"] + [self.root/"对照"/name for name in (
            "核心术语表.json", "术语表.json", "核心术语对照表.json", "术语表_主.json")]
        self.glossary_json = Path(glossary) if glossary else next((p for p in options if p.is_file()), options[0])
        if glossary and not self.glossary_json.is_file():
            raise FileNotFoundError(glossary)
        self.custom = bool(glossary)
        self.glossary_csv = self.root / "对照" / "术语表.csv"
        if not self.glossary_csv.exists():
            self.glossary_csv = self.root / "交付" / "术语表.csv"

        self.terms = self.load_terms()

    def load_terms(self):
        """加载现有术语字典：返回列表 [{"en": ..., "cn": ..., "de": ..., "note": ...}, ...]"""
        items = []
        if self.glossary_json.exists():
            data = json.loads(self.glossary_json.read_text(encoding="utf-8-sig"))
            if isinstance(data,dict) and "terms" in data:
                data = data["terms"]
            def collect(value, key="", entry=False):
                if isinstance(value,list):
                    for item in value:
                        if isinstance(item,dict):
                            collect(item,entry=True)
                elif isinstance(value,dict):
                    target = value.get("cn") or value.get("zh") or value.get("cn_standard")
                    source = value.get("en") or value.get("term") or value.get("de") or value.get("fr") or key
                    # Recognize paired aliases on array entries only; a bare dictionary remains a word map.
                    if entry and isinstance(value.get("source"),str) and isinstance(value.get("target"),str):
                        source,target=source or value["source"],target or value["target"]
                    if isinstance(target,str) and isinstance(source,str) and source.strip():
                        items.append({**value,"en":source.strip(),"cn":target})
                    elif not target:
                        for k,v in value.items():
                            if k in ("meta","note","description","说明"):
                                continue
                            if isinstance(v,str) and v.strip():
                                items.append({"en":k,"cn":v})
                            elif isinstance(v,(dict,list)):
                                collect(v,k)
            collect(data)
            return items

        if self.glossary_csv.exists():
            try:
                with open(self.glossary_csv, "r", encoding="utf-8-sig") as f:
                    reader = csv.DictReader(f)
                    for row in reader:
                        en = row.get("en") or row.get("英文") or row.get("原文") or ""
                        cn = row.get("cn") or row.get("中文") or row.get("定译") or ""
                        de = row.get("de") or row.get("德文") or ""
                        note = row.get("note") or row.get("说明") or ""
                        case_raw = (row.get("caseSensitive") or "").strip().lower()
                        case_sensitive = case_raw in ("true", "1", "yes", "y")
                        if en and cn:
                            items.append({
                                "en": en.strip(),
                                "cn": cn.strip(),
                                "de": de.strip(),
                                "note": note.strip(),
                                "caseSensitive": case_sensitive,
                            })
                return items
            except Exception as e:
                print(f"[警告] 读取 CSV 术语表失败: {e}", file=sys.stderr)

        return items

    def save_terms(self, terms_list=None):
        """保存术语库至 JSON 与 CSV。"""
        if self.custom:
            raise ValueError("专项术语表为只读")
        if terms_list is not None:
            self.terms = terms_list

        if (self.root/"数据").is_dir():
            from library import atomic, dump
            atomic(self.root/"数据/术语库.json", dump(self.terms))
            return
        self.root.joinpath("对照").mkdir(parents=True, exist_ok=True)
        # 保存 JSON
        out_json = self.root / "对照" / "核心术语表.json"
        out_json.write_text(json.dumps(self.terms, ensure_ascii=False, indent=2), encoding="utf-8")

        # 保存 CSV
        out_csv = self.root / "对照" / "术语表.csv"
        fieldnames = ["en", "cn", "de", "note", "caseSensitive"]
        with open(out_csv, "w", encoding="utf-8-sig", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=fieldnames)
            writer.writeheader()
            for t in self.terms:
                writer.writerow({
                    "en": t.get("en", ""),
                    "cn": t.get("cn", ""),
                    "de": t.get("de", ""),
                    "note": t.get("note", ""),
                    "caseSensitive": "true" if t.get("caseSensitive") else "false",
                })

    def match_relevant_terms(self, text, max_terms=15):
        """从待译文本中检索匹配的核心术语，返回命中列表供 Prompt 注入。

        术语条目可选 `caseSensitive: true`：此时按原大小写全词匹配，
        用于区分 the Other（大他者）与 the other / other（他者、他人）。
        """
        if not text or not self.terms:
            return []

        matched = []
        text_lower = text.lower()
        # 长词优先；同长度时区分大小写的条目优先
        sorted_terms = sorted(
            self.terms,
            key=lambda x: (len(x.get("en", "")), bool(x.get("caseSensitive"))),
            reverse=True,
        )
        # 同一中文译法下，若短词的命中完全落在已命中长词范围内，则不重复注入
        covered_spans = {}

        for t in sorted_terms:
            en = t.get("en", "").strip()
            has_han = bool(HAN.search(en))
            if not en or (not has_han and len(en) < 3):
                continue
            case_sensitive = bool(t.get("caseSensitive"))
            haystack = text if case_sensitive else text_lower
            needle = en if case_sensitive else en.lower()
            pattern = re.escape(needle)
            if not has_han:
                pattern = r"\b" + pattern + r"\b"
            spans = [m.span() for m in re.finditer(pattern, haystack)]
            if not spans:
                continue

            cn = t.get("cn", "")
            already = covered_spans.setdefault(cn, [])
            uncovered = [s for s in spans if not any(a <= s[0] and s[1] <= b for a, b in already)]
            if not uncovered:
                continue
            already.extend(uncovered)

            matched.append(t)
            if max_terms is not None and len(matched) >= max_terms:
                break

        return matched

    def build_prompt_constraint(self, text, max_terms=15):
        """生成提示词中用于约束模型的精简术语段落。"""
        matched = self.match_relevant_terms(text, max_terms=max_terms)
        if not matched:
            return ""

        lines = ["【本批次关键术语规范（严谨恪守）】:"]
        for it in matched:
            de_str = f" / {it['de']}" if it.get("de") else ""
            case_str = " [区分大小写]" if it.get("caseSensitive") else ""
            note_str = f" ({it['note']})" if it.get("note") else ""
            lines.append(f"  * {it['en']}{de_str}{case_str} -> {it['cn']}{note_str}")
        return "\n".join(lines)

    def append_rolling_terms(self, new_candidates):
        """动态滚动沉淀新术语。
        new_candidates: [{"en": "...", "cn": "...", ...}, ...]
        """
        def term_key(term):
            en = term.get("en", "").strip()
            if term.get("caseSensitive"):
                return ("case", en)
            return ("ci", en.lower())

        existing_keys = {term_key(t) for t in self.terms}
        added_count = 0
        for cand in new_candidates:
            en = cand.get("en", "").strip()
            cn = cand.get("cn", "").strip()
            case_sensitive = bool(cand.get("caseSensitive"))
            if not en or not cn:
                continue
            key = ("case", en) if case_sensitive else ("ci", en.lower())
            if key not in existing_keys:
                self.terms.append({
                    "en": en,
                    "cn": cn,
                    "de": cand.get("de", "").strip(),
                    "note": cand.get("note", "自动滚动沉淀").strip(),
                    "caseSensitive": case_sensitive,
                })
                existing_keys.add(key)
                added_count += 1

        if added_count > 0:
            self.save_terms()
            print(f"[术语滚动引擎] 新增沉淀 {added_count} 条核心术语，已保存更新。")
        return added_count


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description="学术术语管理与注入引擎")
    parser.add_argument("path", nargs="?", default=".", help="项目根目录路径")
    inputs = parser.add_mutually_exclusive_group()
    inputs.add_argument("--test-match", type=str, help="查询短文本的术语命中")
    inputs.add_argument("--text-file", type=Path, help="查询 UTF-8 文本文件，使用 - 从标准输入读取")
    parser.add_argument("--json", action="store_true", help="将命中项输出为 JSON")
    args = parser.parse_args()

    text = args.test_match
    if args.text_file is not None:
        try:
            if args.text_file == Path("-"):
                text = sys.stdin.buffer.read().decode("utf-8-sig")
            else:
                text = args.text_file.read_text(encoding="utf-8-sig")
        except (OSError, UnicodeError) as exc:
            parser.error(f"无法读取待查原文：{exc}")
    if args.json and text is None:
        parser.error("--json 需要 --test-match 或 --text-file")

    engine = TermEngine(args.path)
    if args.json:
        print(json.dumps(engine.match_relevant_terms(text), ensure_ascii=False))
        sys.exit(0)

    print(f"加载项目术语表: 共 {len(engine.terms)} 条术语")
    if text is not None:
        res = engine.match_relevant_terms(text)
        print(f"匹配命中 {len(res)} 条:")
        for r in res:
            print(f"  - {r.get('en')} -> {r.get('cn')}")
