# -*- coding: utf-8 -*-
"""按章批译。按根技能的正式目录、底本、术语和块号运行，旧草稿需显式指定。"""
import argparse
import json
import os
import sys
import time
from pathlib import Path

from batches import DEFAULT_BATCH_TOKENS, estimate_tokens, tasks, validate, load_map, create_snapshot
from editions import finish, pending, inherited
from book_layout import version_dir
from library import atomic, dump
from term_engine import TermEngine

# ==================== 1. 默认配置项（可通过命令行参数覆盖） ====================
API_KEY = os.environ.get("LLM_API_KEY")
BASE_URL = os.environ.get("LLM_BASE_URL")
MODEL_NAME = os.environ.get("LLM_MODEL_NAME")
LEGACY_BATCH_SIZE = 12  # Unstructured drafts have no single source-text field.
TEMPERATURE = 0.3
# ==============================================================================

META_KEYS = {"id", "kind", "level", "note_id", "type", "page", "bbox", "order", "index", "status", "location", "asset", "texts"}


def build_system_prompt(target_field: str, matched_terms: list) -> str:
    term_block = ""
    if matched_terms:
        lines = [f"- {t['en']} -> {t['cn']}" + (f"（{t['note']}）" if t.get("note") else "") for t in matched_terms]
        term_block = "\n\n【本批命中术语（定译或备选可直接用，为通顺偏离时请在译词后括注原词）】\n" + "\n".join(lines)

    return f"""按请求指定的方向翻译或对照底本精修，遵循 rules 与 terms。保持语义、语气、论证、段号和注码位置。只返回 JSON 数组，每项形如 {{"id":"原编号","{target_field}":"译文"}}。{term_block}"""


def call_ai_api(batch_items, target_field, matched_terms, api_key, base_url, model_name, temperature):
    import requests  # Only needed for an explicitly configured external request.
    user_prompt = json.dumps(batch_items, ensure_ascii=False, separators=(",", ":"))
    payload = {
        "model": model_name,
        "messages": [
            {"role": "system", "content": build_system_prompt(target_field, matched_terms)},
            {"role": "user", "content": user_prompt},
        ],
        "temperature": temperature,
    }
    headers = {"Authorization": f"Bearer {api_key}", "Content-Type": "application/json"}

    for retry in range(3):
        try:
            resp = requests.post(f"{base_url.rstrip('/')}/chat/completions", json=payload, headers=headers, timeout=120)
            if resp.status_code == 200:
                raw_text = resp.json()["choices"][0]["message"]["content"]
                s_idx = raw_text.find("[")
                e_idx = raw_text.rfind("]")
                if s_idx != -1 and e_idx != -1:
                    return json.loads(raw_text[s_idx : e_idx + 1])
            else:
                print(f"  [API 状态码: {resp.status_code}] 响应: {resp.text[:160]}")
        except Exception as e:
            print(f"  [重试 {retry+1}/3] 接口请求异常: {e}")
            time.sleep(3)
    return None


def match_terms(engine, batch_items):
    if not engine:
        return []
    combined = "\n".join(
        str(v) for item in batch_items for k, v in item.items() if k not in META_KEYS and isinstance(v, str)
    )
    try:
        return engine.match_relevant_terms(combined)
    except Exception:
        return []


def process_split_project(project_dir: Path, version: str, args):
    project_dir=project_dir.resolve()
    out=version_dir(project_dir,version)
    count=0
    for batch in tasks(project_dir,version,base=args.base,chapters=args.chapter,size=args.batch_size,tokens=args.tokens,glossary=args.glossary):
        if not count and not args.dry_run:
            create_snapshot(project_dir,version,args.base)
        path=out/(batch["cid"]+".json")
        before=load_map(path)
        count+=1
        source_tokens=sum(estimate_tokens(b["text"]) for b in batch["blocks"])
        print(batch["cid"],version,len(batch["blocks"]),"段，原文约",source_tokens,"tokens，",len(batch["terms"]),"个术语")
        if args.dry_run:
            continue
        result=call_ai_api(batch,version,[],args.api_key,args.base_url,args.model,args.temperature)
        if not isinstance(result,list) or len(result)!=len(batch["keys"]):
            raise ValueError("接口未返回完整批次，保留已完成断点")
        mapping={r["id"]:r.get(version) or r.get("translation") or r.get("target") for r in result}
        validate(batch["blocks"],mapping)
        markers=pending(project_dir,version)
        if load_map(path)!=before or any(before.get(k,"").strip() and not inherited(markers,k,before[k]) for k in mapping):
            raise ValueError(f"{path} 在请求期间发生变化，请重新运行")
        atomic(path,dump({**before,**mapping}))
        finish(project_dir,version,mapping)
        time.sleep(1)
    print(f"{count} 批" + ("，仅预览，未发送请求" if args.dry_run else ""))


def process_legacy_dir(draft_dir: Path, target_field: str, args, project_dir: Path = None):
    engine = TermEngine(project_dir) if (TermEngine and project_dir) else None
    size = args.batch_size or LEGACY_BATCH_SIZE
    files = sorted(draft_dir.glob("*.json"))
    print(f"=== 启动草稿目录批量翻译：{draft_dir} | 目标字段 {target_field} | 共 {len(files)} 章 ===")

    for json_path in files:
        raw = json.loads(json_path.read_text(encoding="utf-8-sig"))
        blocks = raw.get("blocks") if isinstance(raw, dict) else raw
        if not isinstance(blocks, list):
            continue
        pending = [b for b in blocks if not str(b.get(target_field, "")).strip()]
        if not pending:
            print(f"✅ [{json_path.name}] 字段【{target_field}】已完成，跳过。")
            continue

        print(f"\n🚀 开始处理 [{json_path.name}]: 待译 {len(pending)} / 总计 {len(blocks)} 块")
        total_batches = (len(pending) + size - 1) // size
        for b_idx in range(0, len(pending), size):
            batch = pending[b_idx : b_idx + size]
            cur_num = b_idx // size + 1
            batch_input = []
            for b in batch:
                item = {"id": b["id"], "kind": b.get("kind")}
                for k, v in b.items():
                    if k not in META_KEYS and k != target_field:
                        item[k] = v
                batch_input.append(item)

            matched = match_terms(engine, batch_input)
            print(f"  请求批次 {cur_num}/{total_batches} ({batch[0]['id']}..{batch[-1]['id']})...")
            results = call_ai_api(batch_input, target_field, matched, args.api_key, args.base_url, args.model, args.temperature)
            if results:
                res_map = {}
                for r in results:
                    if isinstance(r, dict) and r.get("id"):
                        val = r.get(target_field) or r.get("translation") or r.get("target") or r.get("ch_v5")
                        if isinstance(val, str) and val.strip():
                            res_map[r["id"]] = val.strip()
                applied = 0
                for b in blocks:
                    if b.get("id") in res_map:
                        b[target_field] = res_map[b["id"]]
                        applied += 1
                json_path.write_text(json.dumps(raw, ensure_ascii=False, indent=2), encoding="utf-8")
                print(f"  -> 批次 {cur_num} 已保存，写入 {applied} 段。")
            else:
                print(f"  -> 批次 {cur_num} 失败，保留断点。")
            time.sleep(1)


def main():
    parser = argparse.ArgumentParser(description="通用长文档 AI 批量翻译引擎")
    parser.add_argument("--project", help="书籍工程根目录")
    parser.add_argument("--draft-dir", help="直接指定草稿 JSON 目录")
    parser.add_argument("--version", default="V1", help="目标译本字段或目录版本（默认 V1）")
    parser.add_argument("--api-key", default=API_KEY)
    parser.add_argument("--base-url", default=BASE_URL)
    parser.add_argument("--model", default=MODEL_NAME)
    limits = parser.add_mutually_exclusive_group()
    limits.add_argument("--tokens", type=int, help=f"正式书稿每批待译原文的估算 token 数，默认 {DEFAULT_BATCH_TOKENS}；不拆长段")
    limits.add_argument("--batch-size", type=int, help=f"改按完整段数分批；旧格式 --draft-dir 默认 {LEGACY_BATCH_SIZE} 段")
    parser.add_argument("--temperature", type=float, default=TEMPERATURE)
    parser.add_argument("--chapter",action="append",help="只处理指定章，可重复")
    parser.add_argument("--base",action="append",help="指定底本，可重复，按顺序回退")
    parser.add_argument("--glossary",type=Path,help="本次专项术语表")
    parser.add_argument("--dry-run",action="store_true",help="只列出待处理批次，不调用 API")
    args = parser.parse_args()
    if any(x is not None and x < 1 for x in (args.batch_size, args.tokens)):
        parser.error("每批预算必须大于零")
    if args.draft_dir and args.tokens is not None:
        parser.error("--tokens 仅用于有标准原文字段的 --project；旧草稿可用 --batch-size")
    if args.dry_run and not args.project:
        parser.error("预览请使用 --project")


    if not args.dry_run and (not args.base_url or not args.model):
        parser.error("未发送：请显式设置 --base-url 和 --model（或 LLM_BASE_URL / LLM_MODEL_NAME）。如沿用旧 DeepSeek 配置，可指定 --base-url https://api.deepseek.com/v1 --model deepseek-chat。")
    if not args.dry_run and (not args.api_key or args.api_key == "YOUR_API_KEY_HERE"):
        parser.error("未发送：请通过 --api-key 或环境变量 LLM_API_KEY 提供有效的 API Key。")

    if args.project:
        proj = Path(args.project)
        if (proj/"数据/原文").is_dir() or (proj/"原文/清洗/章节").is_dir():
            process_split_project(proj,args.version,args)
        else:
            parser.error("没有找到正式原文。旧书请用 library.py 迁移，传统草稿可显式指定 --draft-dir")
    elif args.draft_dir:
        process_legacy_dir(Path(args.draft_dir), args.version, args)
    else:
        parser.print_help()


if __name__ == "__main__":
    main()
