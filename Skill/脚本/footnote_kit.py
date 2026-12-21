# -*- coding: utf-8 -*-
"""真 Word 脚注注入 + 全局段后间距清零（zip 级后处理，移植自 Egress/docxkit.py）。

用法：
  构建 docx 时，在正文段落中用 add_footnote_ref(paragraph, fid) 放置引用；
  保存后调用 postprocess(path, footnotes)：
    footnotes = {fid: [[(text, italic), ...], ...]}  # 每个 fid 一个或多个段落
  postprocess 会：
    1. 生成 word/footnotes.xml（含 separator/continuationSeparator）
    2. 注册 Content Types 与 document rels
    3. 补充 FootnoteText / FootnoteReference 样式（脚注文字 10pt 宋体/Cambria）
    4. 给每个 sectPr 加 footnotePr numRestart=eachSect（脚注编号按章重新从 1 开始）
    5. document.xml 中所有段落强制 w:spacing @w:after="0"（段后间距全为 0）
"""
import shutil
import zipfile

from lxml import etree

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
XML_SPACE = "{http://www.w3.org/XML/1998/namespace}space"


def q(tag):
    return "{%s}%s" % (W, tag)


def add_footnote_ref(paragraph, fid):
    """在 python-docx 段落末尾追加脚注引用 run。"""
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn

    run = paragraph.add_run()
    rPr = run._r.get_or_add_rPr()
    rStyle = OxmlElement("w:rStyle")
    rStyle.set(qn("w:val"), "FootnoteReference")
    rPr.append(rStyle)
    fr = OxmlElement("w:footnoteReference")
    fr.set(qn("w:id"), str(fid))
    run._r.append(fr)


def _footnotes_xml(footnotes):
    nsmap = {"w": W, "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships"}
    root = etree.Element(q("footnotes"), nsmap=nsmap)

    def mkfootnote(fid, typ=None):
        f = etree.SubElement(root, q("footnote"))
        f.set(q("id"), str(fid))
        if typ:
            f.set(q("type"), typ)
        return f

    def mkp(parent):
        p = etree.SubElement(parent, q("p"))
        pPr = etree.SubElement(p, q("pPr"))
        ps = etree.SubElement(pPr, q("pStyle"))
        ps.set(q("val"), "FootnoteText")
        sp = etree.SubElement(pPr, q("spacing"))
        sp.set(q("after"), "0")
        sp.set(q("line"), "240")
        sp.set(q("lineRule"), "auto")
        ind = etree.SubElement(pPr, q("ind"))
        ind.set(q("left"), "0")
        ind.set(q("firstLine"), "0")
        jc = etree.SubElement(pPr, q("jc"))
        jc.set(q("val"), "left")
        return p

    def mkrun(parent, text=None, italic=False, ref=False, sup=False):
        r = etree.SubElement(parent, q("r"))
        rPr = etree.SubElement(r, q("rPr"))
        rf = etree.SubElement(rPr, q("rFonts"))
        for a in ("ascii", "hAnsi", "cs"):
            rf.set(q(a), "Cambria")
        rf.set(q("eastAsia"), "宋体")
        sz = etree.SubElement(rPr, q("sz"))
        sz.set(q("val"), "18")
        szc = etree.SubElement(rPr, q("szCs"))
        szc.set(q("val"), "18")
        if sup:
            va = etree.SubElement(rPr, q("vertAlign"))
            va.set(q("val"), "superscript")
        if italic:
            etree.SubElement(rPr, q("i"))
        if ref:
            etree.SubElement(r, q("footnoteRef"))
        if text is not None:
            t = etree.SubElement(r, q("t"))
            t.set(XML_SPACE, "preserve")
            t.text = text
        return r

    # 分隔符脚注（Word 约定 id -1 / 0）
    fs = mkfootnote(-1, "separator")
    p = mkp(fs)
    r = etree.SubElement(p, q("r"))
    etree.SubElement(r, q("separator"))
    fc = mkfootnote(0, "continuationSeparator")
    p = mkp(fc)
    r = etree.SubElement(p, q("r"))
    etree.SubElement(r, q("continuationSeparator"))

    for fid, paras in sorted(footnotes.items()):
        f = mkfootnote(fid)
        for pi, runs in enumerate(paras):
            p = mkp(f)
            if pi == 0:
                mkrun(p, ref=True, sup=True)
                mkrun(p, text=" ")
            for txt, it in runs:
                mkrun(p, text=txt, italic=it)
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8", standalone=True)


def postprocess(path, footnotes):
    tmp = str(path) + ".tmp"
    with zipfile.ZipFile(path, "r") as zin:
        names = zin.namelist()
        data = {n: zin.read(n) for n in names}

    data["word/footnotes.xml"] = _footnotes_xml(footnotes)

    # [Content_Types].xml
    ct = etree.fromstring(data["[Content_Types].xml"])
    ctn = ct.nsmap[None]
    if not any(o.get("PartName") == "/word/footnotes.xml" for o in ct.findall("{%s}Override" % ctn)):
        ov = etree.SubElement(ct, "{%s}Override" % ctn)
        ov.set("PartName", "/word/footnotes.xml")
        ov.set("ContentType", "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml")
    data["[Content_Types].xml"] = etree.tostring(ct, xml_declaration=True, encoding="UTF-8", standalone=True)

    # word/_rels/document.xml.rels
    rels = etree.fromstring(data["word/_rels/document.xml.rels"])
    rn = rels.nsmap[None]
    if not any(r.get("Target") == "footnotes.xml" for r in rels):
        ids = [int(r.get("Id")[3:]) for r in rels if r.get("Id", "").startswith("rId") and r.get("Id")[3:].isdigit()]
        rid = "rId%d" % (max(ids + [0]) + 1)
        rel = etree.SubElement(rels, "{%s}Relationship" % rn)
        rel.set("Id", rid)
        rel.set("Type", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes")
        rel.set("Target", "footnotes.xml")
    data["word/_rels/document.xml.rels"] = etree.tostring(rels, xml_declaration=True, encoding="UTF-8", standalone=True)

    # word/styles.xml：补 FootnoteText / FootnoteReference
    styles = etree.fromstring(data["word/styles.xml"])
    wn = styles.nsmap["w"]
    have = {s.get("{%s}styleId" % wn) for s in styles.findall("{%s}style" % wn)}

    def add_style(sid, typ, name, para):
        if sid in have:
            return
        st = etree.SubElement(styles, "{%s}style" % wn)
        st.set("{%s}type" % wn, typ)
        st.set("{%s}styleId" % wn, sid)
        nm = etree.SubElement(st, "{%s}name" % wn)
        nm.set("{%s}val" % wn, name)
        if typ == "paragraph":
            bo = etree.SubElement(st, "{%s}basedOn" % wn)
            bo.set("{%s}val" % wn, "Normal")
        etree.SubElement(st, "{%s}qFormat" % wn)
        if para:
            pPr = etree.SubElement(st, "{%s}pPr" % wn)
            sp = etree.SubElement(pPr, "{%s}spacing" % wn)
            sp.set("{%s}after" % wn, "0")
            sp.set("{%s}line" % wn, "240")
            sp.set("{%s}lineRule" % wn, "auto")
        rPr = etree.SubElement(st, "{%s}rPr" % wn)
        rf = etree.SubElement(rPr, "{%s}rFonts" % wn)
        for a in ("ascii", "hAnsi", "cs"):
            rf.set("{%s}%s" % (wn, a), "Cambria")
        rf.set("{%s}eastAsia" % wn, "宋体")
        sz = etree.SubElement(rPr, "{%s}sz" % wn)
        sz.set("{%s}val" % wn, "18")
        szc = etree.SubElement(rPr, "{%s}szCs" % wn)
        szc.set("{%s}val" % wn, "18")
        if typ == "character":
            va = etree.SubElement(rPr, "{%s}vertAlign" % wn)
            va.set("{%s}val" % wn, "superscript")

    add_style("FootnoteText", "paragraph", "footnote text", True)
    add_style("FootnoteReference", "character", "footnote reference", False)

    def add_toc_style(sid, name, indent_dxa):
        st = None
        for s in styles.findall("{%s}style" % wn):
            if s.get("{%s}styleId" % wn) == sid:
                st = s
                break
        if st is None:
            st = etree.SubElement(styles, "{%s}style" % wn)
            st.set("{%s}type" % wn, "paragraph")
            st.set("{%s}styleId" % wn, sid)
            nm = etree.SubElement(st, "{%s}name" % wn)
            nm.set("{%s}val" % wn, name)
            bo = etree.SubElement(st, "{%s}basedOn" % wn)
            bo.set("{%s}val" % wn, "Normal")
            etree.SubElement(st, "{%s}qFormat" % wn)
        pPr = st.find("{%s}pPr" % wn)
        if pPr is None:
            pPr = etree.SubElement(st, "{%s}pPr" % wn)
        sp = pPr.find("{%s}spacing" % wn)
        if sp is None:
            sp = etree.SubElement(pPr, "{%s}spacing" % wn)
        sp.set("{%s}before" % wn, "0")
        sp.set("{%s}after" % wn, "0")
        sp.set("{%s}line" % wn, "240")
        sp.set("{%s}lineRule" % wn, "auto")
        if indent_dxa > 0:
            ind = pPr.find("{%s}ind" % wn)
            if ind is None:
                ind = etree.SubElement(pPr, "{%s}ind" % wn)
            ind.set("{%s}left" % wn, str(indent_dxa))
        tabs = pPr.find("{%s}tabs" % wn)
        if tabs is None:
            tabs = etree.SubElement(pPr, "{%s}tabs" % wn)
        tab = tabs.find("{%s}tab" % wn)
        if tab is None:
            tab = etree.SubElement(tabs, "{%s}tab" % wn)
        tab.set("{%s}val" % wn, "right")
        tab.set("{%s}leader" % wn, "dot")
        tab.set("{%s}pos" % wn, "6120")
        
        rPr = st.find("{%s}rPr" % wn)
        if rPr is None:
            rPr = etree.SubElement(st, "{%s}rPr" % wn)
        rf = rPr.find("{%s}rFonts" % wn)
        if rf is None:
            rf = etree.SubElement(rPr, "{%s}rFonts" % wn)
        for a in ("ascii", "hAnsi", "cs"):
            rf.set("{%s}%s" % (wn, a), "Cambria")
        rf.set("{%s}eastAsia" % wn, "宋体")
        sz = rPr.find("{%s}sz" % wn)
        if sz is None:
            sz = etree.SubElement(rPr, "{%s}sz" % wn)
        sz.set("{%s}val" % wn, "21")

    add_toc_style("toc1", "toc 1", 0)
    add_toc_style("toc2", "toc 2", 280)
    add_toc_style("toc3", "toc 3", 560)
    add_toc_style("TOC1", "TOC 1", 0)
    add_toc_style("TOC2", "TOC 2", 280)
    add_toc_style("TOC3", "TOC 3", 560)

    data["word/styles.xml"] = etree.tostring(styles, xml_declaration=True, encoding="UTF-8", standalone=True)

    # document.xml：sectPr 加 numRestart=eachSect；所有段落 spacing after=0
    doc = etree.fromstring(data["word/document.xml"])
    for sect in doc.iter(q("sectPr")):
        if sect.find(q("footnotePr")) is None:
            fp = etree.Element(q("footnotePr"))
            nr = etree.SubElement(fp, q("numRestart"))
            nr.set(q("val"), "eachSect")
            stop_tags = {"endnotePr", "type", "pgSz", "pgMar", "paperSrc", "pgBorders",
                         "lnNumType", "pgNumType", "cols", "docGrid"}
            idx = len(sect)
            for i, child in enumerate(sect):
                if etree.QName(child).localname in stop_tags:
                    idx = i
                    break
            sect.insert(idx, fp)

    after_tags = ("ind", "jc", "textAlignment", "rPr", "sectPr")
    n_p = 0
    for p in doc.iter(q("p")):
        n_p += 1
        pPr = p.find(q("pPr"))
        if pPr is None:
            pPr = etree.Element(q("pPr"))
            p.insert(0, pPr)
        sp = pPr.find(q("spacing"))
        if sp is None:
            sp = etree.Element(q("spacing"))
            idx = len(pPr)
            for i, child in enumerate(pPr):
                if etree.QName(child).localname in after_tags:
                    idx = i
                    break
            pPr.insert(idx, sp)
        sp.set(q("after"), "0")
    data["word/document.xml"] = etree.tostring(doc, xml_declaration=True, encoding="UTF-8", standalone=True)

    # word/settings.xml：确保 updateFields=true，启用 F9 域更新与动态刷新
    if "word/settings.xml" in data:
        settings = etree.fromstring(data["word/settings.xml"])
        sn = settings.nsmap.get("w", W)
        if settings.find(f"{{{sn}}}updateFields") is None:
            uf = etree.SubElement(settings, f"{{{sn}}}updateFields")
            uf.set(f"{{{sn}}}val", "true")
            data["word/settings.xml"] = etree.tostring(settings, xml_declaration=True, encoding="UTF-8", standalone=True)

    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for n in names:
            zout.writestr(n, data[n])
        if "word/footnotes.xml" not in names:
            zout.writestr("word/footnotes.xml", data["word/footnotes.xml"])
    shutil.move(tmp, path)
    return {"footnotes": len(footnotes), "paragraphs_spaced": n_p}
