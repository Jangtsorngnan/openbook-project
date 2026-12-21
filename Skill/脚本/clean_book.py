"""临时清洗章 → 原文 Word 试排 → 冻结原文。只添加新章，不覆盖旧章。"""
from pathlib import Path
import argparse
import tempfile
import zipfile
from types import SimpleNamespace

from book_records import read_chapters, read_json, asset_for, NOTE_REF, TRANSLATABLE
from library import atomic


def preview(book, chapters, output):
    from docx import Document
    from docx.shared import Mm
    from docx.enum.text import WD_ALIGN_PARAGRAPH
    from docx_builder_kit import set_run, apply_a5_section_format, add_page_number_to_footer, finalize_document
    from footnote_kit import add_footnote_ref
    doc = Document()
    section = doc.sections[0]
    apply_a5_section_format(section)
    add_page_number_to_footer(section)
    notes = {b["id"]:b["text"] for rows in chapters.values() for b in rows if b["kind"]=="note"}
    written, pool = set(), {}
    for rows in chapters.values():
        for b in rows:
            kind = b["kind"]
            if kind=="note":
                continue
            if kind=="figure":
                doc.add_picture(str(asset_for(book,b)), width=Mm(100))
                doc.paragraphs[-1].alignment=WD_ALIGN_PARAGRAPH.CENTER
                if not b["text"]:
                    continue
            if kind=="heading":
                p=doc.add_heading(level=b["level"])
                p.paragraph_format.page_break_before=b["level"]==1 and len(doc.paragraphs)>1
            else:
                p=doc.add_paragraph()
                p.alignment=WD_ALIGN_PARAGRAPH.LEFT
                if kind=="quote":
                    p.paragraph_format.left_indent=Mm(5)
            text=b["text"] if kind!="gap" else f"【原文缺口 · {b['location']}】"
            for i,part in enumerate(NOTE_REF.split(text)):
                if i%2:
                    fid=len(pool)+1
                    pool[fid]=[[(notes[part],False)]]
                    add_footnote_ref(p,fid)
                    written.add(part)
                elif part:
                    set_run(p.add_run(part),size=max(12,19-b["level"]*2) if kind=="heading" else 11,bold=kind=="heading")
    unused=[v for k,v in notes.items() if k not in written]
    if unused:
        doc.add_paragraph("未挂接的原注")
        for v in unused:
            doc.add_paragraph(v)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        f=Path(tmp)/output.name
        finalize_document(doc,f,SimpleNamespace(content=pool))
        with zipfile.ZipFile(f) as z:
            if z.testzip() or z.read("word/document.xml").count(b"<w:footnoteReference ")!=len(pool):
                raise ValueError("试排文件或脚注结构异常")
        atomic(output,f.read_bytes())


def freeze(book, publish=False):
    book=book.resolve()
    clean=book/"清洗"
    stage=clean/"章节"
    final=book/"数据/原文"
    if not final.is_dir() or not final.resolve().is_relative_to(book) or not stage.resolve().is_relative_to(book):
        raise ValueError("请先初始化本书")
    files=sorted(stage.glob("*.json"))
    if not files:
        raise ValueError("清洗/章节/ 下还没有 JSON")
    with tempfile.TemporaryDirectory(dir=clean) as tmp:
        union=Path(tmp)
        for f in [*final.glob("*.json"),*files]:
            dest=union/f.name
            if dest.exists() and read_json(f)!=read_json(dest):
                raise ValueError(f"{f.name} 已定稿，拒绝覆盖")
            dest.write_bytes(f.read_bytes())
        errors=[]
        chapters=read_chapters(book,union,errors)
        if errors:
            raise ValueError("\n".join(errors[:10]))
        for f in files:
            record=read_json(f)
            rows=record if isinstance(record,list) else record["blocks"]
            if not rows or any(not b.get("kind") or not b.get("location") or b.get("_merged_into") for b in rows):
                raise ValueError(f"{f.name} 需完整的 kind、location 且无合并占位")
            for b in rows:
                if b["kind"]=="figure" and not asset_for(book,b).is_relative_to((book/"数据/资源").resolve()):
                    raise ValueError("引用的图片需先存到 数据/资源/")
        preview(book,chapters,clean/"原文试排.docx")
        if publish:
            added=0
            for f in files:
                dest=final/f.name
                if not dest.exists():
                    with dest.open("xb") as stream:
                        stream.write((union/f.name).read_bytes())
                    added+=1
            print(f"已加入 {added} 章，数据/原文 共 {len(chapters)} 章")
        print(clean/"原文试排.docx")


if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("book",type=Path)
    cli.add_argument("--publish",action="store_true")
    args=cli.parse_args()
    freeze(args.book,args.publish)
