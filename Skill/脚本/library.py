"""书库维护。默认只读，--apply 仅对确定的格式修复写入。"""
from pathlib import Path
from collections import Counter, defaultdict
from datetime import datetime
import os
import argparse
import hashlib
import json
import shutil
import tempfile

from book_records import read_json, read_chapters, TRANSLATABLE
from legacy_import import Projection

from book_layout import ROOT, CFG, RECORD, source_dir, versions, backup_root, with_folder_languages
from migrate_data import install
from editions import pending, inherited


def config(book):
    for path in (book/CFG,book/"对照/项目.json"):
        if path.is_file():
            return with_folder_languages(book, read_json(path))
    return {}


def projects(root):
    for book in sorted(root.iterdir()):
        if (book.is_dir() and book.resolve().parent == root and not book.is_symlink()
                and not book.name.startswith((".", "_")) and not (book / "SKILL.md").is_file()):
            yield book


def dump(data):
    return (json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False)+"\n").encode()


def atomic(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent,delete=False) as f:
        temp = Path(f.name)
        try:
            f.write(data)
            f.close()
            os.replace(temp,path)
        finally:
            temp.unlink(missing_ok=True)


def digest(data):
    return hashlib.sha256(data).hexdigest() if data is not None else None


def commit(book, changes, run):
    """预检、备份、逐文件原子替换。失败时仅撤销本次已写文件。"""
    journal = run/book.name
    existing, log = {}, {}
    for rel,new in changes.items():
        target = book/rel
        if (not target.resolve().is_relative_to(book) or target.is_symlink()
                or Path(rel).parts[0] not in ("原文","译文","对照")):
            raise ValueError(f"非工作稿路径 {target}")
        old = target.read_bytes() if target.exists() else None
        if old == new:
            continue
        if old is not None:
            atomic(journal/rel,old)
        existing[rel] = old
        log[rel] = [digest(old),digest(new)]
    if not log:
        return
    atomic(journal/"变更.json",dump(log))
    done = []
    try:
        for rel in log:
            path = book/rel
            if (path.read_bytes() if path.exists() else None) != existing[rel]:
                raise ValueError(f"文件已发生变动 {path}")
            if changes[rel] is None:
                path.unlink()
            else:
                atomic(path,changes[rel])
            done.append(rel)
    except Exception:
        for rel in reversed(done):
            path = book/rel
            if existing[rel] is None:
                path.unlink(missing_ok=True)
            else:
                atomic(path,existing[rel])
        raise


def plan(book, rule):
    changes = {}
    folder = source_dir(book)
    files = sorted(folder.glob("*.json"))
    if not files:
        if rule.get("layout") and not (book/RECORD).exists():
            built = Projection(book,rule).build()
            for rel,data in built.items():
                if (book/rel).exists():
                    raise ValueError(f"已有同名数据，未覆盖 {rel}")
                changes[rel] = dump(data)
        return changes
    skip = rule.get("archive",[])
    for f in files:
        rel = f.relative_to(book).as_posix()
        if f.name in skip:
            # 只归档配置中明确登记的临时切片，不按短文件名猜测。
            if not f.stem.endswith("_src") or not (folder/(f.stem.split("_")[0]+".json")).exists():
                raise ValueError(f"缺少对应整章 {f.name}")
            changes[rel] = None
            continue
        src = read_json(f)
        rows = src.get("blocks") if isinstance(src,dict) else src
        if not isinstance(rows,list) or not all(isinstance(x,dict) and x.get("id") for x in rows):
            raise ValueError(f"{f.name} 原文结构异常")
        ids = {x["id"] for x in rows}
        if len(ids) != len(rows):
            raise ValueError(f"{f.name} 重号，保留原状")
        if rule.get("trim"):
            keep = {b["id"] for b in rows if b.get("text","").strip()}
            rows = [b for b in rows if b.get("text","").strip() or b.get("_merged_into") not in keep]
            if len(rows)<len(ids):
                changes[rel] = dump({**src,"blocks":rows} if isinstance(src,dict) else rows)
                ids = {x["id"] for x in rows}
        for version in (book/"译文").glob("*"):
            if not version.is_dir() or version.name.startswith(("_",".")) or version.name in rule.get("reference",[]):
                continue
            target = version/"章节"/f.name
            flat = version/f.name
            if not target.exists() and not (flat.exists() and version.name[:1].lower()=="v"):
                continue
            obj = read_json(target if target.exists() else flat)
            if not isinstance(obj,dict) or not all(isinstance(v,str) for v in obj.values()):
                continue
            extra = obj.keys() - ids
            if extra and rule.get("trim") and all(obj[k] == "" for k in extra):
                obj = {k:v for k,v in obj.items() if k in ids}
            elif extra or target.exists():
                continue
            if obj and obj.keys() <= ids:
                changes[target.relative_to(book).as_posix()] = dump(obj)
    return changes


def inventory(book, info, scripts):
    groups = Counter()
    for folder, dirs, files in book.walk():
        dirs[:] = [n for n in dirs if not n.startswith((".","备份","__")) and n not in ("node_modules","venv","交付","05_交付书稿")]
        for file in files:
            p = folder/file
            if p.suffix in (".py",".ps1",".bat",".cmd") and not p.is_symlink():
                groups["脚本"] += 1
                scripts[digest(p.read_bytes())].append(p.relative_to(book.parent).as_posix())
            elif file.startswith(("_tmp","_dump","~$")) or file.endswith((".bak",".tmp")):
                groups["临时文件"] += 1
    info["inventory"] = dict(groups)


def inspect_book(book, apply, run, scripts):
    info = dict(book=book.name,status="专用",chapters=0,blocks=0,versions={},issues=[],plan=[])
    errors = info["issues"]
    try:
        rule = config(book)
        info["memo"] = rule.get("memo","")
        info["terms"] = [f.name for f in sorted((book/"对照").glob("*术语*")) if f.is_file() and f.suffix in (".json",".md",".csv")]
        modern = (book/"数据/原文").is_dir()
        changes = {} if modern else plan(book,rule)
        info["plan"] = list(changes)
        migrate = not modern and (any(source_dir(book).glob("*.json")) or "对照/迁移记录.json" in changes)
        if migrate:
            info["plan"].append("数据/")
        if apply:
            if changes:
                commit(book,changes,run)
            if migrate:
                archive=backup_root(book.parent)/"原件"/run.name/book.name
                install(book,source_dir(book),rule,archive)
                info["archive"]=str(archive)
                rule=config(book)
                modern=True
        if modern:
            info["terms"] = ["数据/术语库.json"] if (book/"数据/术语库.json").is_file() else []
            if info["terms"]:
                info["term_count"]=len(read_json(book/"数据/术语库.json"))
            else:
                errors.append("缺少 数据/术语库.json")
        if migrate and not apply:
            info["status"]="可迁移"
        if changes and not apply:
            info["status"]="可迁移" if "对照/迁移记录.json" in changes else "待修复"
        folder = source_dir(book)
        if any(folder.glob("*.json")):
            chapters = read_chapters(book,folder,errors)
            info.update(chapters=len(chapters),blocks=sum(map(len,chapters.values())))
            skip = set(rule.get("skip",[]))
            info["skip"] = sorted(skip)
            expected = {c:{b["id"] for b in rows if b["kind"] in TRANSLATABLE} for c,rows in chapters.items() if c not in skip}
            wanted = sum(map(len, expected.values()))
            info["translatable"] = wanted
            for name, version_folder in versions(book):
                if name in rule.get("reference",[]):
                    continue
                files = list(version_folder.glob("*.json"))
                if not files:
                    continue
                done, resume = 0,None
                markers = pending(book,name)
                copied = set()
                present = set()
                for path in files:
                    cid = path.stem
                    data = read_json(path)
                    label = f"{name}/{path.name}"
                    if not isinstance(data,dict) or any(not isinstance(v,str) for v in data.values()):
                        errors.append(f"{label} 不是字符串映射")
                        continue
                    if cid not in chapters:
                        errors.append(f"{label} 找不到原文章")
                        continue
                    other = data.keys() - {b["id"] for b in chapters[cid]}
                    if other:
                        errors.append(f"{label} 多出 {len(other)} 个编号，如 {sorted(other)[0]}")
                    if cid in expected:
                        present.update(k for k,t in data.items() if k in expected[cid] and t.strip())
                        copied.update(k for k,t in data.items() if k in expected[cid] and inherited(markers,k,t))
                done = len(present)
                present -= copied
                resume = next((b["id"] for cid,rows in chapters.items() if cid in expected for b in rows
                               if b["id"] in expected[cid] and b["id"] not in present),None)
                info["versions"][name] = dict(files=len(files),filled=done,total=wanted,first_gap=resume)
                if markers:
                    info["versions"][name].update(inherited=len(copied),reviewed=len(present))
            if not info["plan"] or apply:
                info["status"] = "已接入" if info["versions"] else "仅原文"
            if (book/RECORD).is_file():
                record = read_json(book/RECORD)
                info["migration"] = record["warnings"]
        elif not changes:
            if modern:
                info["status"]="待清洗"
            elif (book/RECORD).exists():
                errors.append("有迁移记录但标准原文缺失，请从归档恢复")
            elif any((book/"译文").glob("草稿*")):
                errors.append("未配置旧稿字段和阅读顺序，保留旧稿")
            elif not info["memo"]:
                info["memo"] = "单语编校、讲稿或独立工程，保留现有结构。" if any(book.iterdir()) else "空目录，可用 init 初始化。"
        inventory(book, info, scripts)
    except (OSError,ValueError,KeyError,TypeError,IndexError,AttributeError) as e:
        errors.append(f"{type(e).__name__} {e}")
    if errors and (not info["plan"] or apply):
        info["status"]="需处理"
    return info


def audit(root, books, apply=False, report=None):
    scripts = defaultdict(list)
    stamp = datetime.now().strftime("%Y%m%d_%H%M%S_%f")
    run = backup_root(root)/"记录"/stamp
    data = [inspect_book(b,apply,run,scripts) for b in books]
    duplicates = [ps for ps in scripts.values() if len(ps)>1]
    counts = Counter(d["status"] for d in data)
    changes = sum(len(d["plan"]) for d in data)
    summary = f"{len(data)} 个项目，" + "，".join(f"{k} {v}" for k,v in counts.items())
    summary += f"。{'执行' if apply else '计划'}变动 {changes} 项。"
    lines = ["# 书库结构盘点","",summary,"",
             "按章节文件与非空译文编号计数。只反映已录入的范围，未作译文或交付质量判定。专用项目保留独立工作方式。","",
             "| 书目 | 状态 | 章 / 块 | 各版已填 / 范围内可译块 | 说明 |","|---|---|---:|---|---|"]
    for d in data:
        versions = " · ".join(f"{v} {m['filled']}/{m['total']}" for v,m in d["versions"].items())
        note = " ".join(d["issues"][:2]) or d.get("memo","")
        lines.append(f"| {d['book']} | {d['status']} | {d['chapters']} / {d['blocks']} | {versions or '—'} | {note.replace('|','／')} |")
    lines.extend(["","## 内容相同的脚本","",*(["、".join(group) for group in duplicates] or ["无。"])])
    if (backup_root(root)/"原件"/stamp).exists():
        lines.extend(["",f"原目录归档于 {backup_root(root) / '原件' / stamp}。"])
    if run.exists():
        lines.extend(["",f"备份与变更清单位于 {run}。"])
    print(summary)
    for d in data:
        if not report or d["issues"]:
            print(d["book"],d["status"],len(d["plan"]),str(d["issues"][:2])[:320])
            if len(data)==1:
                print(json.dumps(d["versions"],ensure_ascii=False,indent=2))
    if report:
        report = report.resolve()
        if report.suffix.lower() != ".md" or "交付" in report.parts:
            raise ValueError("报告请使用交付目录以外的 .md 文件")
        atomic(report,("\n".join(lines)+"\n").encode())
        atomic(report.with_suffix(".json"),dump(dict(projects=data,duplicates=duplicates)))
    return int(any(d["status"]=="需处理" for d in data))


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root",type=Path,default=ROOT)
    parser.add_argument("--book",type=Path,help="指定单书目录，默认全库")
    parser.add_argument("--apply",action="store_true",help="执行确定的迁移和格式修复")
    parser.add_argument("--report",type=Path,help="指定 .md 路径，另存同名 JSON")
    args=parser.parse_args()
    root=args.root.resolve()
    if args.book:
        book=args.book.resolve()
        if not book.is_dir() or book==root:
            parser.error("请指定一本书的目录")
        root=book.parent
        books=[book]
    else:
        books=list(projects(root))
    raise SystemExit(audit(root,books,args.apply,args.report))
