# -*- coding: utf-8 -*-
"""
docx_builder_kit.py - 通用出版级 Word 排版构建套件。
封装了以下核心规范：
  1. A5 文库本 / 32 开标准版式与四周边距
  2. 扉页格式：标题居中，第一页版心最底端严格居中双语题词（浅灰色）
  3. 目录格式：原生 Word 动态目录域（TOC \\o "1-1" \\h \\z \\u），行间距绝对紧凑为 1.0，支持 Word/WPS 打开与 F9 实时全书刷新
  4. 尾页署名：全书最后一页右下角输出浅灰色规范模型署名（翻译模型在上行，润色模型在下行）
  5. 真正的 OpenXML 页下注（Footnotes）挂载
  6. 独立引文楷体缩进排版与西文文献悬挂缩进
"""

import re
import sys
from pathlib import Path

from docx import Document
from docx.enum.section import WD_SECTION_START
from docx.enum.text import WD_ALIGN_PARAGRAPH, WD_TAB_ALIGNMENT, WD_TAB_LEADER
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Inches, Pt, RGBColor

# 引用同一目录下的 footnote_kit
sys.path.insert(0, str(Path(__file__).resolve().parent))
import footnote_kit  # noqa: E402

MARK_RE = re.compile(r"[\[［](\d+)[\]］]")
GRAY_COLOR = RGBColor(0x88, 0x88, 0x88)
DARK_GRAY_COLOR = RGBColor(0x22, 0x22, 0x22)
BLACK_COLOR = RGBColor(0, 0, 0)


def set_run(run, font_cn="宋体", font_en="Cambria", size=12, bold=False, italic=False, color=None):
    """设置 run 的中西文字体、字号与颜色。"""
    run.font.name = font_cn
    rpr = run._element.get_or_add_rPr()
    rfonts = rpr.find(qn("w:rFonts"))
    if rfonts is None:
        rfonts = OxmlElement("w:rFonts")
        rpr.append(rfonts)
    rfonts.set(qn("w:ascii"), font_en)
    rfonts.set(qn("w:hAnsi"), font_en)
    rfonts.set(qn("w:cs"), font_en)
    rfonts.set(qn("w:eastAsia"), font_cn)
    run.font.size = Pt(size)
    run.bold = bold
    run.italic = italic
    if color:
        run.font.color.rgb = color


def apply_a5_section_format(sec, is_first_page=False):
    """应用 A5 (148 x 210 mm) 版式与 20mm (0.79 inch) 边距。"""
    sec.page_width, sec.page_height = Inches(5.83), Inches(8.27)
    for attr in ("left_margin", "right_margin", "top_margin", "bottom_margin"):
        setattr(sec, attr, Inches(0.79))
    sec.footer.is_linked_to_previous = False
    if is_first_page:
        sec.footer.paragraphs[0].text = ""


def add_page_number_to_footer(sec):
    """在页脚添加居中原生页码（Cambria 9pt）。"""
    footer = sec.footer
    footer.is_linked_to_previous = False
    p = footer.paragraphs[0]
    p.text = ""
    p.alignment = WD_ALIGN_PARAGRAPH.CENTER
    fld = OxmlElement("w:fldSimple")
    fld.set(qn("w:instr"), "PAGE")
    r = OxmlElement("w:r")
    rPr = OxmlElement("w:rPr")
    rf = OxmlElement("w:rFonts")
    rf.set(qn("w:ascii"), "Cambria")
    rf.set(qn("w:hAnsi"), "Cambria")
    rPr.append(rf)
    sz = OxmlElement("w:sz")
    sz.set(qn("w:val"), "18")  # 9pt
    rPr.append(sz)
    r.append(rPr)
    t = OxmlElement("w:t")
    t.text = "1"
    r.append(t)
    fld.append(r)
    p._p.append(fld)


def render_cover_page(doc, title, subtitle=None, author=None, translator=None, dedication=True):
    """渲染符合规范的扉页：
    - 垂直居中分布
    - 默认页底中英双语献词，明确要求时可取消（浅灰色）
    """
    sec = doc.sections[0]
    apply_a5_section_format(sec, is_first_page=True)

    # 主副标题
    tp = doc.add_paragraph()
    tp.alignment = WD_ALIGN_PARAGRAPH.CENTER
    tp.paragraph_format.space_before = Pt(80)
    tp.paragraph_format.space_after = Pt(0)
    title_text = f"{title}\n{subtitle}" if subtitle else title
    set_run(tp.add_run(title_text), font_cn="黑体", font_en="Cambria", size=22, bold=True)

    # 作者
    if author:
        sp = doc.add_paragraph()
        sp.alignment = WD_ALIGN_PARAGRAPH.CENTER
        sp.paragraph_format.space_before = Pt(28)
        sp.paragraph_format.space_after = Pt(0)
        set_run(sp.add_run(author), font_cn="宋体", font_en="Cambria", size=14)

    if translator:
        trp = doc.add_paragraph()
        trp.alignment = WD_ALIGN_PARAGRAPH.CENTER
        trp.paragraph_format.space_before = Pt(12)
        trp.paragraph_format.space_after = Pt(0)
        set_run(trp.add_run(translator), font_cn="宋体", font_en="Cambria", size=11, color=DARK_GRAY_COLOR)

    if dedication is not False:
        # 沉底致敬题词（用 framePr 锚定到第1页页面底端，不占版心高度——
        # 标题再长也不会把题词挤到下一页开头，也不会产生第2空白页）
        dp = doc.add_paragraph()
        dp.alignment = WD_ALIGN_PARAGRAPH.CENTER
        dp.paragraph_format.space_before = Pt(0)
        dp.paragraph_format.space_after = Pt(0)
        _pPr = dp._p.get_or_add_pPr()
        _frame = OxmlElement("w:framePr")
        _frame.set(qn("w:w"), "4000")
        _frame.set(qn("w:hSpace"), "0")
        _frame.set(qn("w:vSpace"), "120")
        _frame.set(qn("w:wrap"), "none")
        _frame.set(qn("w:hAnchor"), "page")
        _frame.set(qn("w:vAnchor"), "page")
        _frame.set(qn("w:xAlign"), "center")
        _frame.set(qn("w:yAlign"), "bottom")
        _frame.set(qn("w:y"), "14420")
        _pPr.append(_frame)
        set_run(dp.add_run("献给互联网的广大朋友们\nTo all our friends on the Internet."), font_cn="宋体", font_en="Cambria", size=9.5, color=GRAY_COLOR)


def add_dynamic_toc(doc, toc_entries, depth=1):
    """生成原生可更新动态目录（TOC \\o "1-1" \\h \\z \\u）
    - 包装在 <w:sdt> 控件中
    - 行距强制设定为绝对紧凑 1.0 倍
    - 预渲染各级目录条目并配置点状前导符（w:tab leader="dot"）
    toc_entries: 列表 [(level, title, cached_page_str), ...]
    """
    toc_sec = doc.add_section(WD_SECTION_START.NEW_PAGE)
    # 清理多余空行
    if len(doc.paragraphs) > 0:
        p_dummy = doc.paragraphs[-1]
        p_dummy.paragraph_format.space_before = Pt(0)
        p_dummy.paragraph_format.space_after = Pt(0)
        p_dummy.paragraph_format.line_spacing = Pt(1)

    apply_a5_section_format(toc_sec, is_first_page=True)

    # 目录大标题
    h = doc.add_paragraph()
    h.paragraph_format.keep_with_next = True
    h.paragraph_format.space_before = Pt(0)
    h.paragraph_format.space_after = Pt(8)
    set_run(h.add_run("目录"), font_cn="黑体", font_en="Cambria", size=18, bold=True, color=BLACK_COLOR)

    # 构建 SDT
    sdt = OxmlElement("w:sdt")
    sdtPr = OxmlElement("w:sdtPr")
    docPartObj = OxmlElement("w:docPartObj")
    docPartGallery = OxmlElement("w:docPartGallery")
    docPartGallery.set(qn("w:val"), "Table of Contents")
    docPartObj.append(docPartGallery)
    docPartUnique = OxmlElement("w:docPartUnique")
    docPartObj.append(docPartUnique)
    sdtPr.append(docPartObj)
    sdt.append(sdtPr)

    sdtContent = OxmlElement("w:sdtContent")

    # 目录指令域
    fld_p = OxmlElement("w:p")
    pPr = OxmlElement("w:pPr")
    pStyle = OxmlElement("w:pStyle")
    pStyle.set(qn("w:val"), "TOC1")
    pPr.append(pStyle)
    sp = OxmlElement("w:spacing")
    sp.set(qn("w:before"), "0")
    sp.set(qn("w:after"), "0")
    sp.set(qn("w:line"), "240")  # 1.0 倍紧凑行距
    sp.set(qn("w:lineRule"), "auto")
    pPr.append(sp)
    fld_p.append(pPr)

    r_begin = OxmlElement("w:r")
    fldChar_begin = OxmlElement("w:fldChar")
    fldChar_begin.set(qn("w:fldCharType"), "begin")
    r_begin.append(fldChar_begin)
    fld_p.append(r_begin)

    r_instr = OxmlElement("w:r")
    instrText = OxmlElement("w:instrText")
    instrText.set(qn("xml:space"), "preserve")
    if depth not in (1, 2):
        raise ValueError("目录深度应为 1 或 2")
    instrText.text = f'TOC \\o "1-{depth}" \\h \\z \\u'
    r_instr.append(instrText)
    fld_p.append(r_instr)

    r_sep = OxmlElement("w:r")
    fldChar_sep = OxmlElement("w:fldChar")
    fldChar_sep.set(qn("w:fldCharType"), "separate")
    r_sep.append(fldChar_sep)
    fld_p.append(r_sep)

    sdtContent.append(fld_p)

    # 预渲染条目
    for level, title, page_str in toc_entries:
        if level > depth:
            continue
        item_p = OxmlElement("w:p")
        item_pPr = OxmlElement("w:pPr")
        item_pStyle = OxmlElement("w:pStyle")
        item_pStyle.set(qn("w:val"), f"TOC{level}")
        item_pPr.append(item_pStyle)

        # 紧凑行距与缩进
        item_sp = OxmlElement("w:spacing")
        item_sp.set(qn("w:before"), "0")
        item_sp.set(qn("w:after"), "0")
        item_sp.set(qn("w:line"), "240")
        item_sp.set(qn("w:lineRule"), "auto")
        item_pPr.append(item_sp)

        tabs = OxmlElement("w:tabs")
        tab = OxmlElement("w:tab")
        tab.set(qn("w:val"), "right")
        tab.set(qn("w:leader"), "dot")
        tab.set(qn("w:pos"), "6120")  # A5 版心右边界对应位置
        tabs.append(tab)
        item_pPr.append(tabs)

        item_p.append(item_pPr)

        # 标题文本
        r_title = OxmlElement("w:r")
        rPr_t = OxmlElement("w:rPr")
        rf_t = OxmlElement("w:rFonts")
        rf_t.set(qn("w:ascii"), "Cambria")
        rf_t.set(qn("w:hAnsi"), "Cambria")
        rf_t.set(qn("w:eastAsia"), "宋体" if level > 1 else "黑体")
        rPr_t.append(rf_t)
        sz_t = OxmlElement("w:sz")
        sz_t.set(qn("w:val"), "21" if level == 1 else "20")
        rPr_t.append(sz_t)
        r_title.append(rPr_t)
        t_text = OxmlElement("w:t")
        t_text.set(qn("xml:space"), "preserve")
        t_text.text = ("　" * (level - 1)) + title
        r_title.append(t_text)
        item_p.append(r_title)

        # 制表符
        r_tab = OxmlElement("w:r")
        r_tab.append(OxmlElement("w:tab"))
        item_p.append(r_tab)

        # 页码
        r_pg = OxmlElement("w:r")
        rPr_pg = OxmlElement("w:rPr")
        rf_pg = OxmlElement("w:rFonts")
        rf_pg.set(qn("w:ascii"), "Cambria")
        rf_pg.set(qn("w:hAnsi"), "Cambria")
        rPr_pg.append(rf_pg)
        sz_pg = OxmlElement("w:sz")
        sz_pg.set(qn("w:val"), "20")
        rPr_pg.append(sz_pg)
        r_pg.append(rPr_pg)
        t_pg = OxmlElement("w:t")
        t_pg.text = str(page_str)
        r_pg.append(t_pg)
        item_p.append(r_pg)

        sdtContent.append(item_p)

    # 结束域
    end_p = OxmlElement("w:p")
    end_pPr = OxmlElement("w:pPr")
    end_sp = OxmlElement("w:spacing")
    end_sp.set(qn("w:before"), "0")
    end_sp.set(qn("w:after"), "0")
    end_pPr.append(end_sp)
    end_p.append(end_pPr)

    r_end = OxmlElement("w:r")
    fldChar_end = OxmlElement("w:fldChar")
    fldChar_end.set(qn("w:fldCharType"), "end")
    r_end.append(fldChar_end)
    end_p.append(r_end)
    sdtContent.append(end_p)

    sdt.append(sdtContent)
    h._p.addnext(sdt)


def render_end_credits(doc, translation_model=None, polish_model=None):
    """在全书最后一页右下角输出浅灰色规范模型署名。"""
    if not translation_model and not polish_model:
        return
    mp1 = doc.add_paragraph()
    mp1.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    mp1.paragraph_format.space_before = Pt(36)
    mp1.paragraph_format.space_after = Pt(2)
    mp1.paragraph_format.line_spacing = 1.15
    set_run(mp1.add_run(f"翻译模型：{translation_model}" if translation_model else ""), font_cn="宋体", font_en="Cambria", size=9, color=GRAY_COLOR)

    if polish_model:
        mp2 = doc.add_paragraph()
        mp2.alignment = WD_ALIGN_PARAGRAPH.RIGHT
        mp2.paragraph_format.space_before = Pt(0)
        mp2.paragraph_format.space_after = Pt(0)
        mp2.paragraph_format.line_spacing = 1.15
        set_run(mp2.add_run(f"润色模型：{polish_model}"), font_cn="宋体", font_en="Cambria", size=9, color=GRAY_COLOR)


def finalize_document(doc, out_path, pool=None):
    """注入 w:updateFields 并保存，最后通过 footnote_kit 挂载原生真脚注。"""
    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)

    # 注册全局 updateFields 属性，通知 Word/WPS 在首次打开时自动提示/支持刷新
    uf = OxmlElement("w:updateFields")
    uf.set(qn("w:val"), "true")
    doc.settings.element.append(uf)

    doc.save(out)
    if pool is not None:
        info = footnote_kit.postprocess(out, pool.content)
        print(f"[排版套件] 原生真脚注注入完成: {info['footnotes']} 条脚注，已保存至 {out}")
    else:
        print(f"[排版套件] 文档构建完成: 已保存至 {out}")
