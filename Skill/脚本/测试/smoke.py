"""独立临时书验证，新书入库、断点续作、脚注、版本继承均不触碰真实稿件。"""
import json
import tempfile
import sys
from pathlib import Path

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from book_records import read_json
from library import atomic, dump, audit
from init_book import initialize
from clean_book import freeze
from batches import prepare, merge, tasks, validate


def test():
    with tempfile.TemporaryDirectory() as folder:
        root=Path(folder).resolve()
        book=root/"样本"
        initialize(book,"样本")
        assert not (book/"AGENTS.md").exists()
        assert (book/"数据/进度.md").is_file()
        src=[dict(id="a",kind="heading",level=1,location="p1",text="Test"),
             dict(id="b",kind="paragraph",location="p1",text="Theory[^n] and practice[^m]."),
             dict(id="n",kind="note",location="p1",text="Note 1"),
             dict(id="m",kind="note",location="p1",text="Note 2")]
        atomic(book/"清洗/章节/C001.json",dump(src))
        atomic(book/"数据/术语库.json",dump([{"en":"Theory","cn":"理论","strict":True}]))
        freeze(book, True)
        initialize(book,"样本")
        assert read_json(book/"数据/原文/C001.json")==src
        short=list(tasks(book,"V1",words=2))
        assert [t["keys"] for t in short]==[["a"],["b"],["n"],["m"]]
        assert [t["cn"] for t in short[1]["terms"]]==["理论"]
        legacy=read_json(book/"数据/项目.json")
        legacy.pop("target_language")
        atomic(book/"数据/项目.json",dump(legacy))
        old=next(tasks(book,"V1"))
        assert old["target_language"]=="zh" and [t["cn"] for t in old["terms"]]==["理论"]
        assert short[1]["title_hint"]=="Test" and short[1]["context"]["before"][0]["id"]=="a"
        assert [x["id"] for x in short[1]["context"]["after"]]==["n","m"]
        legacy["target_language"]="zh"
        atomic(book/"数据/项目.json",dump(legacy))
        prepare(book,"V1",size=2)
        run=next((book/"数据/_工作/V1").iterdir())
        for p in (run/"输入").glob("*.json"):
            b=read_json(p)
            if "b" in b["keys"]:
                assert b["terms"][0]["cn"]=="理论"
            out={item["id"]:"译 "+item["text"] for item in b["blocks"]}
            atomic(run/b["output_path"],dump(out))
        stored={p.name:p.read_bytes() for p in (run/"输出").glob("*.json")}
        prepare(book,"V1",size=2)
        assert stored=={p.name:p.read_bytes() for p in (run/"输出").glob("*.json")}
        bad={"b":"译[^m][^n]"}
        try:
            validate([src[1]],bad)
        except ValueError:
            pass
        else:
            raise AssertionError("脚注顺序")
        merge(book,run)
        merge(book,run)
        assert not list(tasks(book,"V1"))
        atomic(book/"数据/译文/zh/V2/C001.json",dump({"a":"标题"}))
        resumed=next(tasks(book,"V2",size=1))
        assert resumed["keys"]==["b"] and resumed["context"]["before"][0]["current"]=="标题"
        later=list(tasks(book,"V3"))[0]["blocks"]
        assert [b["base_version"] for b in later]==["V2","V1","V1","V1"]
        copy=root/"继承"
        initialize(copy,"继承")
        atomic(copy/"数据/原文/C001.json",dump(src))
        atomic(copy/"数据/译文/zh/V1/C001.json",dump(read_json(book/"数据/译文/zh/V1/C001.json")))
        prepare(copy,"V2")
        snap=copy/"数据/译文/zh/V2/C001.json"
        assert snap.read_bytes()==(copy/"数据/译文/zh/V1/C001.json").read_bytes()
        job=next((copy/"数据/_工作/V2").iterdir())
        revised={**read_json(snap),"a":"新标题"}
        atomic(job/"输出/0001_C001.json",dump(revised))
        assert len(next(tasks(copy,"V2"))["keys"])==4
        merge(copy,job)
        assert not list(tasks(copy,"V2")) and read_json(snap)==revised
        assert read_json(copy/"数据/译文/zh/V1/C001.json")["a"]!="新标题"
        assert audit(root,[book])==0
        from editions import inherit
        from publish_book import export
        info={"title":"样本","author":"作者","source_language":"en","target_language":"zh",
              "edition_languages":{"V1":"zh","V2":"zh","V3":"ja","V4":"ja"},
              "public_tags":[f"tag{i}" for i in range(10)],"private_key":"secret"}
        atomic(book/"数据/项目.json",dump(info))
        japanese=next(tasks(book,"V3"))
        assert japanese["target_language"]=="ja" and all("base" not in b for b in japanese["blocks"])
        assert not japanese["terms"],japanese["terms"]
        terms=root/"日译术语.json"
        atomic(terms,dump([{"en":"Theory","cn":"理論"}]))
        ja=next(tasks(book,"V3",glossary=terms))
        assert [t["cn"] for t in ja["terms"]]==["理論"]
        atomic(terms,dump({"terms":[{"source":"Theory","target":"理論","strict":True}]}))
        aliased=next(tasks(book,"V3",glossary=terms))["terms"]
        assert [(t["en"],t["cn"],t["strict"]) for t in aliased]==[("Theory","理論",True)]
        from term_engine import TermEngine
        atomic(terms,dump([{"en":"Theory","cn":"旧定译","source":"Ignored","target":"不覆盖"},
                           {"en":"Practice","source":"Other","target":"実践"}]))
        assert [(t["en"],t["cn"]) for t in TermEngine(book,terms).terms]==[("Theory","旧定译"),("Practice","実践")]
        atomic(terms,dump({"source":"起源","target":"標的"}))
        assert [(t["en"],t["cn"]) for t in TermEngine(book,terms).terms]==[("source","起源"),("target","標的")]
        for bad in (root/"缺少.json",root/"损坏.json"):
            if bad.name=="损坏.json":
                bad.write_text("{",encoding="utf8")
            try:
                next(tasks(book,"V3",glossary=bad))
            except (FileNotFoundError,json.JSONDecodeError):
                pass
            else:
                raise AssertionError("显式术语表读取失败不应静默继续")
        try:
            inherit(book,"V3","V2")
        except ValueError:
            pass
        else:
            raise AssertionError("跨语言继承")
        atomic(book/"数据/译文/ja/V3/C001.json",dump({"a":"日本語"}))
        inherit(book,"V4","V3")
        assert read_json(book/"数据/译文/ja/V4/C001.json")=={"a":"日本語"}
        exported=root/"公开导出"
        export(book,"V3",exported)
        metadata=read_json(exported/"数据/项目.json")
        assert metadata["source_language"]=="en" and metadata["target_language"]=="ja"
        assert metadata["edition_languages"]=={"V3":"ja"} and "private_key" not in metadata
        print("临时项目测试通过")


if __name__=="__main__":
    test()
