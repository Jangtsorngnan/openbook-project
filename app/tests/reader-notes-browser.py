"""Real Chromium reader regression: folded reading notes and workbench deduplication."""
import argparse
import os
from pathlib import Path
import tempfile
from playwright.sync_api import expect, sync_playwright
from browser_parity import choose_view, create_book, open_advanced
from contract import server, write_json


def exercise(binary, automation, root):
    data = root/'note-book'
    create_book(data, 'notes', '读者注释测试', long=True)
    book = data/'books/notes/数据'
    c1 = [
        {'id':'C001-P1','kind':'paragraph','text':'Source first [^C001-N1] and [^C001-N2] plus [^C002-N1].'},
        {'id':'C001-P2','kind':'paragraph','text':'Source repeat [^C001-N1].'},
        {'id':'C001-P3','kind':'paragraph','text':'Untranslated paragraph [^C001-N4].'},
        {'id':'C001-P4','kind':'paragraph','text':'No marker in source.'},
        {'id':'C001-N1','kind':'note','text':'Source note one'},
        {'id':'C001-N2','kind':'note','text':'Source note two'},
        {'id':'C001-N3','kind':'note','text':'Source standalone note'},
        {'id':'C001-N4','kind':'note','text':'Source fallback note'},
        {'id':'C001-N5','kind':'note','text':'Source translation-only marker note'},
    ]
    c2 = [
        {'id':'C002-P1','kind':'paragraph','text':'Source next chapter'},
        {'id':'C002-N1','kind':'note','text':'Source cross chapter note'},
    ]
    c3 = [{'id':'C003-N1','kind':'note','text':'Source translation-only remote note'}]
    write_json(book/'原文/C001.json', c1)
    write_json(book/'原文/C003.json', c3)
    write_json(book/'原文/C002.json', c2)
    write_json(book/'译文/zh/V1/C001.json', {
        'C001-P1':'译文首段 [^C001-N1] 和 [^C001-N2] 加上 [^C002-N1]。',
        'C001-P2':'第二次引用 [^C001-N1]。',
        'C001-P4':'只有译文有注码 [^C001-N5] 和 [^C003-N1]。',
        'C001-N1':'译注一',
        'C001-N2':'译注二',
        'C001-N3':'独立注释',
        'C001-N5':'仅有译文注码的注释',
    })
    write_json(book/'译文/zh/V1/C002.json', {'C002-P1':'下一章正文','C002-N1':'跨章译注'})
    write_json(book/'译文/zh/V1/C003.json', {'C003-N1':'仅译文注码的跨章注释'})
    with server(root,data,binary) as port, automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox']) as browser:
        p=browser.new_page(viewport={'width':1440,'height':900},service_workers='block')
        p.route('https://**/catalog.json',lambda r:r.fulfill(json={'schema':1,'books':[]},headers={'Access-Control-Allow-Origin':'*'}))
        errors=[]; p.on('pageerror', lambda e:errors.append(str(e)))
        origin=f'http://127.0.0.1:{port}'
        p.goto(origin+'/?mode=pure#/read/notes/C001')
        content=p.locator('#content')
        first=content.locator('[data-id=C001-P1]')
        second=content.locator('[data-id=C001-P2]')
        opened=first.locator('.reading-note')
        def folded():
            expect(content.locator('.passage[data-id=C001-N1],.passage[data-id=C001-N2]')).to_have_count(0)
            expect(content.locator('.passage[data-id=C001-N3]')).to_be_visible()
            expect(content.locator('.reading-note')).to_have_count(0)
        def ref(row,n,side=None):
            return row.locator((f'.side-{side} ' if side else '')+f'.fnref[data-note="{n}"]')
        folded()
        fallback=content.locator('[data-id=C001-P3]')
        translation_only=content.locator('[data-id=C001-P4]')
        expect(content.locator('.passage[data-id=C001-N4],.passage[data-id=C001-N5]')).to_have_count(0)
        ref(fallback,'C001-N4','source').click()
        expect(fallback.locator('.reading-note')).to_have_text('Source fallback note')
        ref(fallback,'C001-N4','source').click()
        ref(translation_only,'C001-N5','translation').click()
        expect(translation_only.locator('.reading-note')).to_have_text('仅有译文注码的注释')
        ref(translation_only,'C003-N1','translation').click()
        expect(translation_only.locator('.reading-note')).to_have_text('仅译文注码的跨章注释')
        ref(translation_only,'C003-N1','translation').click()
        ref(first,'C001-N1').click()
        expect(opened).to_have_text('译注一')
        ref(first,'C001-N2').click()
        expect(opened).to_have_text('译注二')
        ref(first,'C001-N2').click()
        expect(opened).to_have_count(0)
        ref(first,'C002-N1').click()
        expect(opened).to_have_text('跨章译注')
        ref(first,'C002-N1').click()
        ref(second,'C001-N1').click()
        expect(second.locator('.reading-note')).to_have_text('译注一')
        expect(opened).to_have_count(0)
        ref(second,'C001-N1').click()
        p.locator('#mode-en').click()
        folded()
        # A note must not disappear when this language lacks its marker.
        expect(content.locator('.passage[data-id=C001-N5]')).to_have_text('Source translation-only marker note')
        ref(first,'C001-N1').click()
        expect(opened).to_have_text('Source note one')
        ref(first,'C001-N1').click()
        ref(first,'C002-N1').click()
        expect(opened).to_have_text('Source cross chapter note')
        ref(first,'C002-N1').click()
        choose_view(p,'parallel')
        folded()
        expect(ref(first,'C001-N1')).to_have_count(2)
        ref(first,'C001-N1','source').click()
        expect(opened).to_have_text('Source note one')
        ref(first,'C001-N1','translation').click()
        expect(opened).to_have_text('译注一')
        ref(first,'C001-N1','translation').click()
        expect(opened).to_have_count(0)
        # Search resolves source/translation notes to their anchors and never toggles them shut.
        def search(query):
            p.locator('#find-book').click()
            p.locator('#find-text').fill(query)
            p.locator('#find-results button').filter(has_text=query).first.click()
        search('译注一')
        expect(opened).to_have_text('译注一')
        search('译注一')
        expect(opened).to_have_text('译注一')
        search('Source note one')
        expect(opened).to_have_text('Source note one')
        ref(first,'C001-N1','source').click()
        expect(opened).to_have_count(0)
        # Source search for a note that only has a translated marker must still open the exact source hit.
        search('Source translation-only marker note')
        expect(translation_only.locator('.reading-note')).to_have_text('Source translation-only marker note')
        choose_view(p,'pure')
        folded()
        # Reference pane reuses the same click logic: switches markers and collapses same marker.
        p.locator('#size').click();open_advanced(p)
        p.locator('#refEnabled').check()
        p.locator('#preferences button[aria-label=关闭]').click()
        first.click()
        pane=p.locator('#ws-list .ws-row[data-id=C001-P1]')
        expect(pane).to_be_visible()
        ref(pane,'C001-N1').click()
        expect(pane.locator('.reading-note')).to_contain_text('注一')
        ref(pane,'C001-N2').click()
        expect(pane.locator('.reading-note')).to_contain_text('注二')
        ref(pane,'C001-N2').click()
        expect(pane.locator('.reading-note')).to_have_count(0)
        # Direct hash and cross-chapter search should reveal folded body, preserving exact language.
        p.goto(origin+'/?mode=pure#/read/notes/C001/C001-N1')
        expect(opened).to_have_text('Source note one')
        ref(first,'C001-N1').click()
        expect(opened).to_have_count(0)
        p.goto(origin+'/?mode=pure#/read/notes/C002')
        expect(content).to_contain_text('Source next chapter')
        search('译注二')
        expect(opened).to_have_text('译注二')
        expect(p).to_have_url(origin+'/?mode=pure#/read/notes/C001/~public/C001-N2')
        ref(first,'C001-N2').click()
        expect(opened).to_have_count(0)
        search('独立注释')
        expect(content.locator('.passage[data-id=C001-N3]')).to_have_text('独立注释')
        expect(content.locator('.reading-note')).to_have_count(0)
        choose_view(p,'desk')
        # Notes with a marker render inline; ordinary note rows remain visible.
        expect(content.locator('.blk.note[data-id=C001-N1]')).to_be_hidden()
        expect(content.locator('.blk.note[data-id=C001-N3]')).to_be_visible()
        expect(content.locator('.blk.note[data-id=C001-N4]')).to_be_visible()
        expect(content.locator('.blk-note[data-note=C001-N1]')).to_have_count(2)
        inline=content.locator('.blk-note[data-parent=C001-P1][data-note=C001-N1]')
        repeated=content.locator('.blk-note[data-parent=C001-P2][data-note=C001-N1]')
        expect(inline).to_have_text('译注一')
        expect(repeated).to_be_visible()
        ref(second,'C001-N1').click()
        expect(repeated).to_be_hidden()
        expect(inline).to_be_visible()
        ref(first,'C001-N1').click()
        expect(inline).to_be_hidden()
        search('译注一')
        expect(inline).to_be_visible()
        inline.fill('校订后的译注')
        expect(repeated).to_have_text('校订后的译注')
        expect(content.locator('.blk.note[data-id=C001-N1]')).to_be_hidden()
        p.locator('#mode-en').click()
        expect(inline).to_have_text('Source note one')
        expect(content.locator('.blk.note[data-id=C001-N1]')).to_be_hidden()
        assert not errors,errors
    print('PASS reading and workbench notes: no duplicate rows, marker-specific toggles, search and editing, source/translation, cross-chapter and standalone notes')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust-bin',type=Path,required=True); args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='openbook-notes-browser-') as tmp,sync_playwright() as automation:
        exercise(args.rust_bin.resolve(),automation,Path(tmp))
