"""按章准备 V1 或后续版批次，合并已完成的片段。不会调用外部模型。"""
import argparse
from pathlib import Path
import re
from book_layout import source_dir, version_dir, edition_language, normalize_language
from book_records import read_chapters, read_json, NOTE_REF, TRANSLATABLE
from library import atomic, dump, config
from term_engine import TermEngine
from editions import pending as pending_edits, inherited, inherit, finish, record

RULES = [
    "只翻译 blocks，逐一返回 keys 中的段号和整段译文。context 仅供参照。保留注码顺序和相对位置，不拆合段或插入换行。",
    "用目标语言自然表达，保留原意、语气、限定和论断力度。精修时对照原文与底稿，保留准确自然的句子。",
]
ZH_DEFAULTS = [
    "默认文风服从本书约定。用简洁、自然的现代中文和全角标点。若非必要，尽量少用破折号和分号。",
    "默认沿用定译或备选。为通顺另译时在译词后括注原词。表外核心术语全书首现括注原词。",
]


def previous(version, base, info=None):
    info = info or {}
    language = edition_language(info, version)
    if base:
        if base != ["source"] and any(edition_language(info, parent) != language for parent in base):
            raise ValueError("不同语言译本不可继承；请使用 --base source")
        return base
    m = re.fullmatch(r"V(\d+)",version)
    if not m:
        raise ValueError("非数字版请用 --base 指定底本，首次翻译可用 --base source")
    return [parent for i in range(int(m[1])-1,0,-1) if edition_language(info, parent := "V"+str(i)) == language]


def load_map(path):
    data=read_json(path) if path.exists() else {}
    if not isinstance(data,dict) or any(not isinstance(t,str) for t in data.values()):
        raise ValueError(f"无效译文映射 {path}")
    return data


def validate(rows, mapping):
    if not isinstance(mapping,dict) or mapping.keys()!={b["id"] for b in rows}:
        raise ValueError("返回的段号集合与批次不一致")
    for b in rows:
        text=mapping[b["id"]]
        if not isinstance(text,str) or not text.strip() or text.strip()!=text or "\n" in text or "\r" in text:
            raise ValueError(f"{b['id']} 译文为空或含换行、首尾空白")
        if NOTE_REF.findall(text)!=b.get("translation_notes",NOTE_REF.findall(b["text"])):
            raise ValueError(f"{b['id']} 脚注标记序列不一致")


DEFAULT_BATCH_TOKENS = 5000


def estimate_tokens(text):
    """Rough source-text budget, not a provider tokenizer or billing counter."""
    ascii_chars = len(text) if text.isascii() else len(text.encode("ascii", "ignore"))
    other_bytes = len(text.encode("utf-8")) - ascii_chars if ascii_chars != len(text) else 0
    # ~3 ASCII characters or ~2 non-ASCII UTF-8 bytes per token, rounded per block.
    return (2 * ascii_chars + 3 * other_bytes + 5) // 6


def batch_policy(size=None, words=None, chars=None, tokens=None):
    supplied = [v for v in (size, words, chars, tokens) if v is not None]
    if len(supplied) > 1 or any(v < 1 for v in supplied):
        raise ValueError("请选择一种正数批次限制：块数、词数、字符数或估算 token 数")
    if size is not None:
        return size, lambda text: 1
    if words is not None:
        return words, lambda text: len(text.split())
    if chars is not None:
        return chars, len
    return tokens or DEFAULT_BATCH_TOKENS, estimate_tokens


def grouped(items, limit, measure):
    group, total = [], 0
    for item in items:
        weight = measure(item["text"])
        if group and total + weight > limit:
            yield group
            group, total = [], 0
        group.append(item)
        total += weight
    if group:
        yield group


def chunks(items, size=None, words=None, chars=None, tokens=None):
    return grouped(items, *batch_policy(size, words, chars, tokens))


def tasks(book, version, base=None, chapters=None, size=None, glossary=None, words=None, chars=None, tokens=None):
    limit, measure = batch_policy(size, words, chars, tokens)
    out=version_dir(book,version)
    parents=previous(version,base,config(book))
    if parents==["source"]:
        parents=[]
    if version.casefold() in [v.casefold() for v in parents]:
        raise ValueError("不能覆盖底本")
    errors=[]
    src=read_chapters(book,source_dir(book),errors)
    if errors:
        raise ValueError("\n".join(errors[:6]))
    rule=config(book)
    target=edition_language(rule,version)
    if target is None:
        mapping=rule.get("edition_languages")
        if isinstance(mapping,dict) and version in mapping:
            raise ValueError("请明确该译本的语言")
        legacy=rule.get("target_language","zh")
        if not isinstance(legacy,str):
            raise ValueError("请明确目标语言")
        target=legacy
    defaults=ZH_DEFAULTS if target.lower().startswith(("zh","中文","汉语")) else []
    rules=RULES+defaults+rule.get("rules",[])
    notes={b["id"]:b["text"] for rows in src.values() for b in rows if b["kind"]=="note"}
    if chapters and set(chapters)-src.keys():
        raise ValueError("未知章节")
    # The shared glossary belongs to the book's default target, not every edition.
    shared_target=normalize_language(rule.get("target_language","zh"))
    engine=TermEngine(book,glossary) if glossary or normalize_language(target)==shared_target else None
    markers=pending_edits(book,version)
    selected = set(chapters) if chapters else src.keys() - set(rule.get("skip", []))
    for cid,rows in src.items():
        if cid not in selected:
            continue
        file=cid+".json"
        done=load_map(out/file)
        if done.keys() - {r["id"] for r in rows}:
            raise ValueError(f"{cid} 目标版含额外块")
        choices={p:load_map(version_dir(book,p)/file) for p in parents}
        title=next((b["text"] for b in rows if b["kind"]=="heading"),cid)
        items, pending, positions = [], [], {}
        for b in rows:
            bid=b["id"]
            if b["kind"] not in TRANSLATABLE:
                continue
            item={"id":bid,"kind":b["kind"],"text":b["text"]}
            positions[bid]=len(items)
            items.append(item)
            if "translation_notes" in b:
                item["translation_notes"]=b["translation_notes"]
            if done.get(bid,"").strip() and not inherited(markers,bid,done[bid]):
                item["current"]=done[bid]
                continue
            if choices:
                match=next((v for v,m in choices.items() if m.get(bid,"").strip()),None)
                if not match:
                    raise ValueError(f"{version}/{bid} 缺少底稿，请限定已译章节或明确底本")
                item.update(base_version=match,base=choices[match][bid])
            pending.append(item)
        for chunk in grouped(pending,limit,measure):
            start=positions[chunk[0]["id"]]
            stop=positions[chunk[-1]["id"]]+1
            before,after=items[max(0,start-2):start],items[stop:stop+2]
            visible={x["id"] for x in before+chunk+after}
            linked={n:notes[n] for x in chunk for n in NOTE_REF.findall(x["text"]) if n not in visible}
            context=dict(before=before,after=after,notes=linked)
            terms=engine.match_relevant_terms("\n".join(x["text"] for x in chunk),max_terms=None) if engine else []
            yield dict(cid=cid,title_hint=title,version=version,source_language=rule.get("source_language","auto"),
                       target_language=target,rules=rules,terms=terms,context=context,
                       blocks=chunk,keys=[b["id"] for b in chunk])


def create_snapshot(book,version,base=None):
    parents=previous(version,base,config(book))
    if (parents and parents!=["source"] and (book/"数据/原文").is_dir()
            and not any(version_dir(book,version).glob("*.json")) and not record(book,version).exists()):
        for parent in parents:
            if any(version_dir(book,parent).glob("*.json")):
                inherit(book,version,parent)
                break


def prepare(book,version,**options):
    import hashlib
    work=book/"数据/_工作"/version
    batches=list(tasks(book,version,**options))
    if not batches:
        print("指定范围没有待填块")
        return
    create_snapshot(book,version,options.get("base"))
    key=hashlib.sha256(dump(batches)).hexdigest()[:16]
    folder=work/key
    if not folder.resolve().is_relative_to(book):
        raise ValueError("批次路径越界")
    (folder/"输出").mkdir(parents=True,exist_ok=True)
    for i,task in enumerate(batches,1):
        name=f"{i:04}_{task['cid']}.json"
        task["output_path"]="输出/"+name
        atomic(folder/"输入"/name,dump(task))
    atomic(folder/"manifest.json",dump(dict(version=version,count=len(batches),key=key)))
    print(folder)


def merge(book, folder):
    import hashlib
    folder=folder.resolve()
    if not folder.is_relative_to(book/"数据/_工作"):
        raise ValueError("批次须位于当前书的 数据/_工作")
    manifest=read_json(folder/"manifest.json")
    version=manifest["version"]
    dest=version_dir(book,version)
    tasks_in=[read_json(p) for p in sorted((folder/"输入").glob("*.json"))]
    files=[task.pop("output_path") for task in tasks_in]
    if (len(tasks_in)!=manifest["count"] or hashlib.sha256(dump(tasks_in)).hexdigest()[:16]!=manifest["key"]
            or folder.name!=manifest["key"]):
        raise ValueError("输入批次被更改，请重新准备")
    errors=[]
    src=read_chapters(book,source_dir(book),errors)
    if errors:
        raise ValueError("\n".join(errors[:5]))
    output,known,bases={},{},{}
    markers=pending_edits(book,version)
    for n,(task,rel) in enumerate(zip(tasks_in,files),1):
        cid=task["cid"]
        if rel!=f"输出/{n:04}_{cid}.json" or task["version"]!=version:
            raise ValueError("片段路径或版本异常")
        mapping=read_json(folder/rel)
        validate(task["blocks"],mapping)
        if cid not in output:
            output[cid]=load_map(dest/(cid+".json"))
            known[cid]={b["id"]:b["text"] for b in src[cid] if b["kind"] in TRANSLATABLE}
        for b in task["blocks"]:
            bid=b["id"]
            if b["text"]!=known[cid].get(bid):
                raise ValueError(f"{bid} 原文已变化")
            if "base_version" in b:
                key=(cid,b["base_version"])
                if key not in bases:
                    bases[key]=load_map(version_dir(book,key[1])/(cid+".json"))
                if bases[key].get(bid)!=b["base"]:
                    raise ValueError(f"{bid} 底稿已变化")
            current=output[cid].get(bid,"")
            if current.strip() and current!=mapping[bid] and not inherited(markers,bid,current):
                raise ValueError(f"{bid} 目标版已有不同译文，停止覆盖")
            output[cid][bid]=mapping[bid]
    for cid,data in output.items():
        if set(known[cid])-data.keys() or data.keys()-{b["id"] for b in src[cid]}:
            raise ValueError(f"{cid} 章号集合不符")
    for cid,data in output.items():
        target=dest/(cid+".json")
        if data!=load_map(target):
            atomic(target,dump(data))
    finish(book,version,(b["id"] for task in tasks_in for b in task["blocks"]))
    print(f"{version} 已合并 {len(tasks_in)} 批，共 {len(output)} 章")


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    sub=parser.add_subparsers(required=True,dest="action")
    new=sub.add_parser("prepare")
    new.add_argument("book",type=Path)
    new.add_argument("--version",required=True)
    new.add_argument("--base",action="append",help="可重复指定，按顺序逐段回退")
    new.add_argument("--chapter",action="append")
    limit=new.add_mutually_exclusive_group()
    limit.add_argument("--size",type=int,help="按可译块数分批，不估算 token")
    limit.add_argument("--tokens",type=int,help=f"原文估算 token 数，默认 {DEFAULT_BATCH_TOKENS}；不拆段，不含上下文、术语及输出")
    limit.add_argument("--words",type=int,help="按原文空白分词估算每批词数，整段保留")
    limit.add_argument("--chars",type=int,help="按原文 Unicode 字符数分批（含标点与空白），整段保留")
    new.add_argument("--glossary",type=Path)
    join=sub.add_parser("merge")
    join.add_argument("book",type=Path)
    join.add_argument("folder",type=Path)
    a=parser.parse_args()
    if a.action=="prepare":
        prepare(a.book.resolve(),a.version,base=a.base,chapters=a.chapter,size=a.size,glossary=a.glossary,words=a.words,chars=a.chars,tokens=a.tokens)
    else:
        merge(a.book.resolve(),a.folder)
