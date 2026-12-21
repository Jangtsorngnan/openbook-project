"""将已核对的旧稿投影为独立章节。只生成内存中的候选，不写旧项目。"""
import hashlib
import re
from collections import defaultdict, Counter
from pathlib import Path

from book_records import read_json, NOTE_REF, TRANSLATABLE


def natural(path):
    return [int(x) if x.isdigit() else x for x in re.split(r"(\d+)", path.name)]


def clean(s):
    if not isinstance(s, str):
        raise ValueError("文本不是字符串")
    return re.sub(r"[\r\n]+", " ", s).strip()


class Projection:
    def __init__(self, book, rule):
        self.book, self.rule = book, rule
        self.src, self.targets, self.inputs, self.warnings = {}, {}, {}, Counter()
        self.links = defaultdict(dict)

    def load(self, path):
        p = self.book / path
        if not p.resolve().is_relative_to(self.book):
            raise ValueError(f"项目外文件 {path}")
        self.inputs[p.relative_to(self.book).as_posix()] = hashlib.sha256(p.read_bytes()).hexdigest()
        return read_json(p) if p.suffix == ".json" else p.read_text("utf-8-sig")

    def chapter(self, origin):
        self.cid = f"C{len(self.src)+1:03d}"
        self.origin = origin
        self.src[self.cid] = []

    def add(self, kind, text, translations, level=1, **metadata):
        rows = self.src[self.cid]
        bid = f"{self.cid}-B{len(rows)+1:04d}"
        if kind not in ("gap", "figure") and not clean(text):
            raise ValueError(f"{self.origin} {bid} 原文缺失")
        block = dict(id=bid, kind=kind, text=text, location=f"{self.origin} · {len(rows)+1}", **metadata)
        if kind == "heading":
            block["level"] = int(level or 1)
        if kind == "figure" and not (self.book / block["asset"]).is_file():
            raise ValueError(f"无插图 {block['asset']}")
        rows.append(block)
        for version, target in translations.items():
            chapter = self.targets.setdefault(version, {}).setdefault(self.cid, {})
            if kind in TRANSLATABLE and target and clean(target):
                if "\n" in target or "\r" in target:
                    self.warnings["阅读副本将译文段内换行转为空格，原格式见旧稿"] += 1
                chapter[bid] = clean(target)
        return bid

    def link(self, scope, key, bid):
        key = str(key)
        if key in self.links[scope]:
            self.warnings["重号注记，保留旧标记"] += 1
            bid = None
        self.links[scope][key] = bid

    def anchors(self, pattern, shared=False, required=False):
        regex = re.compile(pattern)
        for cid, rows in self.src.items():
            table = self.links["all" if shared else cid]
            for b in rows:
                if b["kind"] not in TRANSLATABLE or b["kind"] == "note":
                    continue
                bid = b["id"]
                fields = [(b, "text")] + [(v.get(cid, {}), bid) for v in self.targets.values() if bid in v.get(cid, {})]
                matches = [regex.findall(m[k]) for m, k in fields]
                if not any(matches):
                    continue
                if any(x != matches[0] for x in matches) or any(not table.get(x) for x in matches[0]):
                    if required:
                        raise ValueError(f"{bid} 旧注码不一致或无对应注")
                    self.warnings["旧式数字注无法逐项确定，保留原样"] += 1
                    b["legacy_refs"] = matches
                    continue
                for mapping, key in fields:
                    mapping[key] = regex.sub(lambda x: "[^" + table[x[1]] + "]", mapping[key])

    def rows(self):
        r = self.rule
        draft = self.book / "译文/草稿"
        files = []
        for glob in r["order"].split():
            selected = sorted((p for p in draft.glob(glob+".json") if not p.stem.endswith("_raw")), key=natural)
            if not selected or set(files).intersection(selected):
                raise ValueError(f"章序无法唯一匹配 {glob}")
            files.extend(selected)
        for path in files:
            self.chapter("译文/草稿/" + path.name)
            obj = self.load(path)
            rows = obj if isinstance(obj, list) else obj["blocks"]
            sources = {"草稿": rows}
            fields = list(r["versions"].values()) + list(r.get("refs", {}).values())
            for spec in fields:
                folder, key = spec.split("/")
                if folder not in sources:
                    alt = self.load(draft.parent / folder / path.name)
                    alt = alt if isinstance(alt, list) else alt["blocks"]
                    if len(rows) != len(alt) or any(
                        x.get("id") != y.get("id") or x[r["source"]] != y[r["source"]]
                        for x, y in zip(rows, alt)
                    ):
                        raise ValueError(f"跨版原文或编号有差异 {path.name} {folder}")
                    sources[folder] = alt
            for i, x in enumerate(rows):
                def field(spec):
                    folder, key = spec.split("/")
                    return sources[folder][i].get(key)
                kind = {"para":"paragraph", "code":"quote", "part":"heading", "footnote":"note"}.get(x["kind"], x["kind"])
                src = x.get(r["source"], "")
                trans = {v:field(k) for v,k in r["versions"].items()}
                meta = {k:x[k] for k in ("page","note_id") if k in x}
                meta.update(legacy_id=x.get("id", i+1), legacy_kind=x["kind"])
                if r.get("refs"):
                    meta["texts"] = {v:field(k) for v,k in r["refs"].items()}
                if not src and "中译本" in trans:
                    self.warnings["仅中译本有此段，缺外文，见 texts.cn"] += 1
                    bid = self.add("gap", "", {}, texts={"cn":trans["中译本"]}, **meta)
                    self.targets.setdefault("中译本",{}).setdefault(self.cid,{})[bid] = clean(trans["中译本"])
                    continue
                bid = self.add(kind, src, trans, x.get("level"), **meta)
                if kind == "note" and r.get("notes"):
                    scope = "all" if r["notes"] == "global" else self.cid
                    self.link(scope, x.get("note_id", x["id"]), bid)
            if isinstance(obj, dict) and obj.get("footnotes"):
                cn = obj.get("footnotes_cn", {})
                for n, note in obj["footnotes"].items():
                    self.link(self.cid, n, self.add("note", note, {"V1":cn.get(n)}, note_id=n))
                for n in cn.keys() - obj["footnotes"].keys():
                    self.add("gap", "", {}, note_id=n, texts={"cn":cn[n]}, legacy_kind="translator_note")
                    self.warnings["译者注单列于 texts.cn，沿用原书编排"] += 1
        if r.get("notes"):
            self.anchors(r"[\[［](\d+)[\]］]", r["notes"]=="global")

    def aligned(self):
        tr = {}
        for f in sorted((self.book/"edition/translated").glob("*.json")):
            data = self.load(f)
            if tr.keys() & data.keys():
                raise ValueError(f"{f.name} 重复章")
            tr.update(data)
        for section in self.load("edition/extracted/aligned.json"):
            name = section["id"]
            v = tr.pop(name)
            self.chapter(f"edition/extracted/aligned.json · {name}")
            self.add("heading", v["title_en"], {"V1":v["title_zh"]})
            for i, (p, zh) in enumerate(zip(section["paragraphs"],v["zh"],strict=True),1):
                if str(i) in v.get("headings", {}):
                    cn, en = v["headings"][str(i)]
                    self.add("heading", en, {"V1":cn}, 2)
                self.add("quote" if i in v.get("quotes",[]) else "paragraph", p["en"], {"V1":zh}, legacy_id=p["id"])
            if section["notes"].keys() != v["notes"].keys():
                raise ValueError(f"{name} 注释表不一致")
            for k, note in section["notes"].items():
                self.link(self.cid,k,self.add("note",note,{"V1":v["notes"][k]},legacy_id=k))
        if tr:
            raise ValueError(f"有未对齐的章 {list(tr)}")
        self.anchors(r"\[\[N:(\d+)\]\]", required=True)

    def anthology(self):
        for f in sorted((self.book/"04_翻译稿").glob("*.json")):
            self.chapter(f"04_翻译稿/{f.name}")
            for x in self.load(f)["items"]:
                kind = {"doc_title":"heading","h2":"heading","h3":"heading","footnote":"note"}.get(x["type"],"paragraph")
                src, dst = x["original"], x["translated"]
                if kind == "note":
                    m = re.match(r"^\[\^([^\]]+)\]:\s*",src)
                    if m and dst.startswith(m[0].rstrip()):
                        self.link(self.cid, m[1], f"{self.cid}-B{len(self.src[self.cid])+1:04d}")
                        src, dst = src[m.end():], dst[len(m[0].rstrip()):].lstrip()
                self.add(kind,src,{"V1":dst},{"h2":2,"h3":3}.get(x["type"],1),legacy_id=x["id"],legacy_kind=x["type"])
        # 这些是仅译本带有的编者注。保存真实注号并保留缺定义者的原标记。
        for cid, rows in self.src.items():
            target = self.targets["V1"][cid]
            for b in rows:
                def ref(match):
                    key = self.links[cid].get(match[1])
                    if not key:
                        self.warnings["译注无定义，保留原标记"] += 1
                        return match[0]
                    return f"[^{key}]"
                target[b["id"]] = NOTE_REF.sub(ref, target[b["id"]])
                if NOTE_REF.search(target[b["id"]]):
                    b["translation_notes"] = NOTE_REF.findall(target[b["id"]])

    def pairs(self):
        grouped = defaultdict(dict)
        notes = {}
        for f in sorted((self.book/"译文/草稿").glob("batch_*_trans.json")):
            data = self.load(f)
            for x in data.get("items",[]):
                group = grouped[x["doc_id"]]
                if x["el_idx"] in group:
                    raise ValueError("重复的 EPUB 元素")
                group[x["el_idx"]] = (f.name,x)
            for n in data.get("notes",[]):
                if n["fn_id"] in notes:
                    raise ValueError("重复的脚注")
                notes[n["fn_id"]] = n
        for doc, items in sorted(grouped.items()):
            self.chapter(doc)
            for i, (file,x) in sorted(items.items()):
                tag = x["tag"]
                kind = {"p":"paragraph","blockquote":"quote","h1":"heading","h2":"heading"}[tag]
                text = " ".join(p["en"].strip() for p in x["pairs"])
                polish = "".join(p.get("vz1") or p["zh"] for p in x["pairs"])
                self.add(kind,text,{"V1":x["paragraph_zh"],"VZ1":polish},int(tag[1]) if tag.startswith("h") else 1,
                         legacy_id=i, legacy_file=file, legacy_refs=[n["ref_id"] for n in x.get("footnotes",[])])
        self.chapter("译文/草稿/batch_fn_pt*_trans.json")
        for key,n in notes.items():
            self.link("all",key,self.add("note",n["text_en"],{"V1":n["text_zh"],"VZ1":n["text_vz1"]}, legacy_id=key))
        for rows in self.src.values():
            for b in rows:
                if b.get("legacy_refs"):
                    b["related_notes"] = [self.links["all"].get(k) for k in b["legacy_refs"]]
                    self.warnings["原注为行内数字，保留与段落的关联，注位待核"] += 1

    def plates(self):
        captions = {item["num"]:item for item in self.load("images/plates_manifest.json")}
        for f in sorted((self.book/"译文/草稿").glob("*.json")):
            if "skeleton" in f.name:
                continue
            self.chapter("译文/草稿/" + f.name)
            for i, x in enumerate(self.load(f)["elements"],1):
                kind = {"paragraph":"paragraph","heading":"heading","illustration":"caption","list_item":"list"}[x["type"]]
                if kind == "caption":
                    self.add("figure","",{},asset=f"images/plate_{x['figure_num']:02d}.png")
                src = x.get("fr_text") or x.get("fr") or " ".join(p["fr"] for p in x["pairs"])
                zh = x.get("zh_text") or x.get("zh")
                self.add(kind,src,{"V1":zh,"VZ1":x.get("vz1") or zh},x.get("level"),legacy_id=i,pages=x.get("pdf_pages"))
                for n in x.get("footnotes",[]):
                    self.add("note",n["note_fr"],{"V1":n["note_zh"],"VZ1":n.get("note_vz1") or n["note_zh"]},
                             legacy_parent=i,legacy_ref=n.get("ref"))
                    self.warnings["随段注保留原始序号，注位待核"] += 1

            if f.stem == "06_chapitre6":
                for number in (1, 2):
                    item = captions[number]
                    self.add("figure", "", {}, asset=f"images/plate_{number:02d}.png")
                    self.add("caption",item["title_fr"],{"V1":item["title_zh"],"VZ1":item["title_zh"]},legacy_plate=number)

    def units(self):
        structure = self.load("原文/书结构.json")
        images = {(x["chapter"],x["unit_index"]): x for x in self.load("交付/assets/image_map.json")}
        for i, section in enumerate(structure["sections"],1):
            code = f"ch{i:02d}"
            self.chapter("译文/草稿/"+code+".json")
            for j, x in enumerate(self.load(self.origin)["units"]):
                if x["kind"] == "img":
                    file = images[(code,j)]["file"]
                    self.add("figure","",{},asset="交付/assets/"+file,page=x["page"],legacy_caption=x.get("cn",""))
                    continue
                kind = {"head":"heading","p":"paragraph","quote":"quote","sep":"paragraph"}[x["kind"]]
                self.add(kind,x["en"],{"V1":x.get("cn")},page=x["page"],legacy_refs=x["refs"])
                if x["refs"]:
                    self.warnings["原文注位为字符偏移，中译注位待核"] += 1
            notes = self.load("译文/注释/"+code+".txt")
            cn = dict(re.findall(r"(?ms)^¶(\d+)\s*\n(.*?)(?=^¶|\Z)", notes))
            for n in structure["notes"][section["title"]]:
                key = str(n["n"])
                self.link(self.cid,key,self.add("note",n["text"],{"V1":cn.get(key)}, legacy_id=key))

    def freud(self):
        path = "哀悼、欲望与自我的形成/统一翻译底稿_术语版.json"
        x = self.load(path)
        notes = {a["id"]:a["pairs"] for a in x["footnotes"]}
        for idx,b in enumerate(x["blocks"]):
            t = b["type"]
            if t == "heading" and b["level"] == 1:
                self.chapter(path + " · " + b["zh"])
            if t == "image":
                self.add("figure","",{},asset=Path(b["path"]).resolve().relative_to(self.book).as_posix())
                continue
            if t == "diagram":
                items = [v for v in b.values() if isinstance(v,dict) and "en" in v]
                self.add("table"," | ".join(v["en"] for v in items), {"术语版":" | ".join(v["zh"] for v in items)},diagram=b)
                self.warnings["关系图在阅读视图中按文字显示"] += 1
                continue
            kind = {"quotation":"quote","work_title":"heading","bibliography":"list"}.get(t,t)
            if "pairs" not in b:
                self.add(kind,b["en"],{"术语版":b["zh"]},b.get("level",2),legacy_id=idx)
                continue
            anchors = b.get("footnote_anchors",[])
            pairs = [list(pair) for pair in b["pairs"]]
            for j,pair in enumerate(pairs):
                inserts = [[],[]]
                for a in anchors:
                    if a["pair_index"] != j:
                        continue
                    terms = [a["en_after"],a["zh_after"]]
                    if all(word and text.count(word)==1 for text,word in zip(pair,terms)):
                        for k,word in enumerate(terms):
                            inserts[k].append((pair[k].index(word)+len(word),a["id"]))
                    else:
                        self.warnings["原锚点存在歧义，保留 footnote_anchors 待核"] += 1
                if [n for _,n in sorted(inserts[0])] != [n for _,n in sorted(inserts[1])]:
                    self.warnings["双语注位顺序不同，保留原锚点待核"] += 1
                    continue
                for k,marks in enumerate(inserts):
                    for pos,key in sorted(marks,reverse=True):
                        pair[k] = pair[k][:pos] + "[^"+key+"]" + pair[k][pos:]
            self.add(kind," ".join(q[0] for q in pairs),{"术语版":"".join(q[1] for q in pairs)},legacy_id=idx,footnote_anchors=anchors)
            for a in anchors:
                pairs = notes.pop(a["id"])
                self.link("all",a["id"],self.add("note"," ".join(q[0] for q in pairs),
                          {"术语版":"".join(q[1] for q in pairs)},legacy_id=a["id"]))
        if notes:
            raise ValueError(f"{len(notes)} 个注释未进入章节")
        self.anchors(r"\[\^([^\]]+)\]", shared=True, required=True)

    def build(self):
        handlers = {fn.__name__:fn for fn in (self.aligned,self.rows,self.anthology,self.units,self.pairs,self.plates,self.freud)}
        handlers[self.rule["layout"]]()
        if not self.src or not self.targets or not all(self.src.values()):
            raise ValueError("投影为空，停止写入")
        output = {}
        for cid,rows in self.src.items():
            for b in rows:
                if b["kind"] not in TRANSLATABLE | {"figure","gap"}:
                    raise ValueError(f"{cid} 未知块 {b['kind']}")
                for version, data in self.targets.items():
                    target = data.get(cid,{}).get(b["id"])
                    if target and NOTE_REF.findall(target) != b.get("translation_notes", NOTE_REF.findall(b["text"])):
                        raise ValueError(f"{version}/{b['id']} 脚注不一致")
            output[f"原文/清洗/章节/{cid}.json"] = rows
        for version, chapters in self.targets.items():
            for cid, data in chapters.items():
                if data:
                    output[f"译文/{version}/章节/{cid}.json"] = data
        output["对照/迁移记录.json"] = dict(rule=self.rule, inputs=self.inputs, warnings=self.warnings,
                                      chapters={k:v[0]["location"] for k,v in self.src.items()})
        return output
