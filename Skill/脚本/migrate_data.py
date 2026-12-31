"""旧目录转入 数据。只在完整构建并通过结构检查后切换，旧稿和脚本按原相对路径存档。"""
from pathlib import Path
import json
import re
import shutil
import tempfile
from datetime import datetime

from book_layout import CFG, SKILL, valid_version, backup_root, edition_language
from book_records import read_chapters, read_json, TRANSLATABLE
from term_engine import TermEngine


def json_file(path, obj):
    path.parent.mkdir(parents=True,exist_ok=True)
    path.write_text(json.dumps(obj,ensure_ascii=False,indent=2,allow_nan=False)+"\n","utf-8")


def copy(src,dst):
    dst.parent.mkdir(parents=True,exist_ok=True)
    if src.is_symlink() or src.is_junction():
        raise ValueError(f"链接需单独处理 {src}")
    if src.is_dir():
        shutil.copytree(src,dst,dirs_exist_ok=True)
    else:
        shutil.copy2(src,dst)


def md_terms(path):
    terms = []
    for line in path.read_text("utf-8-sig").splitlines():
        if not line.startswith("|") or "---" in line or ":---" in line:
            continue
        fields = [s.strip().replace("**","") for s in line.strip("|").split("|")]
        if len(fields)<3 or "译法" in fields[1] or "中文译名" in fields[-2]:
            continue
        keys = {3:["en","cn","note"],4:["en","fr","cn","note"],5:["de","en","fr","cn","note"]}.get(len(fields))
        if keys:
            terms.append(dict(zip(keys,fields)))
    return terms


def glossary(book, stage, rule):
    engine = TermEngine(book)
    terms = engine.terms
    source = engine.glossary_json
    alt = book/"对照/核心术语表_学术建议版.json"
    if not terms and alt.exists():
        rule["glossary_status"]="专项学术建议，保留参考属性，未经确认不升级为定译"
        source = alt
        terms = TermEngine(book,alt).terms
    if not terms:
        for choice in ("哀悼、欲望与自我的形成/术语表.json","03_术语库/术语表.md","术语表.md"):
            path = book/choice
            if path.exists():
                source = path
                terms = md_terms(path) if path.suffix==".md" else TermEngine(book,path).terms
                break
    if source.exists():
        rule["glossary_source"] = source.relative_to(book).as_posix()
    json_file(stage/"数据/术语库.json",terms)


def stage_data(book, stage, source, rule):
    data = stage/"数据"
    refs = data/"参考"
    refs.mkdir(parents=True)
    rule = dict(rule)
    rule["schema"]=2
    for key in ("archive","trim","versions","source","order","notes","refs","layout","reference"):
        rule.pop(key,None)
    glossary(book,stage,rule)
    for path in sorted((book/"对照").glob("*")):
        if path.name=="项目.json" or path.name.startswith(("_","tmp","jit_")) or path.name in ("parts","核心术语表.json","术语表.json","术语表.csv","核心术语对照表.json","术语表_主.json"):
            continue
        if path.name=="迁移记录.json" or path.is_dir() or path.suffix in (".md",".csv",".html") or "术语" in path.name:
            copy(path,refs/path.name)
    if (book/"AGENTS.md").is_file():
        text = (book/"AGENTS.md").read_text("utf-8-sig")
        text = re.sub(r"D:/AI-Coding/通用长文档翻译引擎/academic-book-translator", SKILL.as_posix(),text)
        (refs/"本书约定.md").write_text("> 迁移前记录。沿用本书的语言、文风、范围与特殊版式。旧目录、程序入口和历史进度以现行数据和根技能为准。\n\n"+text,"utf-8")
    for p in (book/"进度.md",book/"润色交接.md",book/"哀悼、欲望与自我的形成/翻译进度.md"):
        if p.is_file():
            copy(p,refs/("旧"+p.name))
    if rule.get("reader"):
        page = rule["reader"]["page"]
        if Path(page).name!=page:
            raise ValueError("页面名无效")
        copy(book/page,refs/page)
    # 保存源书和必要资源，阅读只索引章节与图片。
    for p in (book/"原文").glob("*"):
        if p.name in ("清洗","章节"):
            continue
        if p.name in ("图","图片","images","assets"):
            copy(p,data/"资源/原文"/p.name)
        else:
            copy(p,data/"源文件"/p.name)
    for p in book.iterdir():
        if p.is_file() and p.suffix.lower() in (".epub",".pdf",".mobi") and not p.with_suffix(".docx").exists():
            copy(p,data/"源文件"/p.name)
    if (book/"原始材料").is_dir():
        copy(book/"原始材料",data/"源文件/原始材料")
    for folder in ("对照","注释","注解"):
        p=book/"译文"/folder
        if p.is_dir() and any(p.iterdir()):
            copy(p,refs/("旧译文_"+folder))
    chapters = {}
    for f in sorted(source.glob("*.json")):
        record = read_json(f)
        rows = record if isinstance(record,list) else record["blocks"]
        for block in rows:
            if block.get("kind")=="figure":
                asset=Path(block["asset"])
                if asset.anchor or ".." in asset.parts or not (book/asset).resolve().is_relative_to(book):
                    raise ValueError("插图路径越界")
                dest = Path("数据/资源")/asset
                if not (stage/dest).exists():
                    copy(book/asset,stage/dest)
                block["asset"]=dest.as_posix()
        json_file(data/"原文"/f.name,record)
        chapters[f.stem]={b["id"] for b in rows}
    errors=[]
    read_chapters(stage,data/"原文",errors)
    if errors:
        raise ValueError("；".join(errors[:3]))
    counts={}
    for old in sorted((book/"译文").glob("*")):
        if not (old/"章节").is_dir() or old.name=="对照" or old.name.startswith((".","_")):
            continue
        name = "V0" if old.name=="草稿" else old.name
        if not valid_version(name) or name in counts:
            raise ValueError(f"无法确定版次 {old.name}")
        for f in sorted((old/"章节").glob("*.json")):
            obj = read_json(f)
            if not isinstance(obj,dict) or any(not isinstance(v,str) for v in obj.values()) or f.stem not in chapters or not obj.keys()<=chapters[f.stem]:
                raise ValueError(f"译文章节结构异常 {f}")
            copy(f,data/"译文"/(edition_language(rule,name) or "und")/name/f.name)
            counts[name]=counts.get(name,0)+1
        for p in old.glob("*.md"):
            if "须知" in p.name or "规范" in p.name:
                copy(p,refs/(name+"_"+p.name))
    if not counts:
        (data/"译文"/(edition_language(rule,"V1") or "und")/"V1").mkdir(parents=True,exist_ok=True)
    json_file(stage/CFG,rule)
    progress = "# "+book.name+"\n\n标准数据已接入。当前录入 "+str(len(chapters))+" 章。各版文件数为 "
    progress += "、".join(f"{n} {v} 章" for n,v in counts.items()) if counts else "0"
    progress += "。文件数含未填章节。续做时按编号查看非空稿件，保留旧版。\n\n"
    if rule.get("memo"):
        progress += rule["memo"]+"\n\n"
    progress += "历史记录和本书补充说明见同目录的参考文件夹。新进度在此追加，记下版次、最后完成块号和下一步。\n"
    (data/"进度.md").write_text(progress,"utf-8")
    return counts


def install(book, source, rule, archive):
    book=book.resolve()
    if (book/"数据").exists():
        raise ValueError("已有数据目录，不覆盖")
    if archive.exists() or not archive.resolve().is_relative_to(backup_root(book.parent)/"原件"):
        raise ValueError("归档路径冲突")
    with tempfile.TemporaryDirectory(prefix=".stage-",dir=book) as td:
        stage=Path(td).resolve()
        counts=stage_data(book,stage,source,rule)
        archive.mkdir(parents=True)
        # 仅归档已迁移项目的旧工作目录和工具。主交付与特殊项目成品均保持原路径。
        old={"原文","译文","对照","脚本","备份","tools","_work","_tmp","_pdfwork","__pycache__","原始材料","提取竖版日语","review","AGENTS.md","进度.md","润色交接.md"}
        if rule.get("reader"):
            old.update(("server.py","本地服务.py",rule["reader"]["page"]))
        selected=[p for p in book.iterdir() if p.name in old or (p.is_file() and
                  (p.suffix in (".py",".log") or p.name.startswith(("_dump","_audit","_markers","orig_C003"))
                   or (p.suffix==".md" and any(k in p.name for k in ("报告","样","交接","排版规范")))))]
        if rule.get("reader"):
            for bat in book.glob("启动*.bat"):
                if "server.py" in bat.read_text("utf-8-sig",errors="ignore"):
                    selected.append(bat)
        moved=[]
        installed=[]
        for p in selected:
            if p.resolve().parent!=book or p.is_symlink() or p.is_junction() or (archive/p.name).resolve().parent!=archive.resolve():
                raise ValueError(f"无法安全移动 {p}")
        try:
            for p in selected:
                p.rename(archive/p.name)
                moved.append(p)
            for part in list(stage.iterdir()):
                dest=book/part.name
                if dest.exists() or dest.resolve().parent!=book:
                    raise ValueError(f"目标已存在或位置异常 {dest}")
                part.rename(dest)
                installed.append(dest)
        except Exception:
            for p in reversed(installed):
                p.rename(stage/p.name)
            for p in reversed(moved):
                (archive/p.name).rename(p)
            raise
    return counts
