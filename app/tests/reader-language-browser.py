"""Actual Rust Web: language metadata, compact shelf, language-first edition selection, copying and Ask AI."""
import json
import os
from pathlib import Path
from zipfile import ZipFile
from playwright.sync_api import expect
from contract import server, write_json
from browser_parity import choose_view, open_advanced


def fixture(root):
    lib=root/'library'
    def book(name, metadata, versions, rows=None):
        data=lib/name/'数据'
        write_json(data/'项目.json',{'title':name,'author':'一位名字非常长的译者与作者测试ABCDEFG',**metadata})
        write_json(data/'原文/C001.json',rows or [
            {'id':'C001-P001','kind':'paragraph','text':'ORIGINAL_FIRST: the original text is preserved.'},
            {'id':'C001-P002','kind':'paragraph','text':'ORIGINAL_SECOND: the second paragraph is source-only.'},
            {'id':'C001-P003','kind':'paragraph','text':'ORIGINAL_THIRD: the last paragraph is a reading anchor.'}
        ])
        for edition,translation in versions.items():write_json(data/'译文'/metadata.get('edition_languages',{}).get(edition,'und')/edition/'C001.json',translation)
    book('多语书',{'source_language':'en','edition':'V2','target_language':'zh',
          'edition_languages':{'V1':'zh','V2':'zh','V3':'ja','V4':'fr','V5':'de','V6':'es'}},
         {'V1':{'C001-P001':'中文第一版','C001-P002':'中文第一版第二段'},
          'V2':{'C001-P001':'中文第二版','C001-P002':'中文第二版第二段'},
          'V3':{'C001-P001':'日本語の本文です。'},
          'V4':{},'V5':{'C001-P001':'Deutsche Übersetzung.'},'V6':{'C001-P001':'Traducción española.'}})
    book('同语书',{'source_language':'zh','edition_languages':{'V1':'zh'}},{'V1':{'C001-P001':'中文改写'}},
         rows=[{'id':'C001-P001','kind':'paragraph','text':'中文原文'}])
    book('待译书',{'source_language':'en','edition_languages':{'V1':'zh'}},{'V1':{}})
    book('旧书',{}, {'V1':{'C001-P001':'旧译'} ,'V2':{'C001-P001':'旧译二版'}})
    return lib


def screenshot(page,name):
    if os.getenv('OPENBOOK_SCREENSHOTS'):
        dest=Path(os.environ['OPENBOOK_SCREENSHOTS']);dest.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=dest/name,animations='disabled')


def exercise(binary,automation,root):
    lib=fixture(root)
    browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
    try:
        with server(root,root/'lang-public-data',binary,direct=lib) as port:
            origin=f'http://127.0.0.1:{port}'
            for width in (320,390,1440):
                ctx=browser.new_context(viewport={'width':width,'height':800},service_workers='block')
                ctx.grant_permissions(['clipboard-read','clipboard-write'],origin=origin)
                page=ctx.new_page()
                # Keep the four local fixtures independent of the live public catalog.
                page.route('**/api/public-sources',lambda r:r.fulfill(json=[],headers={'X-OpenBook-Registry':'configured'}))
                page.route('**/catalog.json',lambda r:r.fulfill(json={'schema':1,'books':[]},headers={'Access-Control-Allow-Origin':'*'}))
                errors=[];requests=[]
                page.on('pageerror',lambda e:errors.append(str(e)))
                page.on('request',lambda r:requests.append(r.url) if '/api/ai/' in r.url else None)
                page.goto(origin)
                expect(page.locator('#grid .card')).to_have_count(4)
                expect(page.locator('#grid select')).to_have_count(0)
                card=lambda title:page.locator('#grid .card').filter(has=page.get_by_role('heading',name=title,exact=True))
                multi=card('多语书')
                expect(multi.locator('.language-label')).to_have_text('原 英 · 译 中 德')
                expect(multi.locator('.language-more')).to_have_text('+2')
                expect(card('同语书').locator('.language-label')).to_have_text('原/译 中')
                expect(card('待译书').locator('.language-label')).to_have_text('原 英')
                expect(card('旧书').locator('.book-languages')).to_have_count(0)
                for meta in page.locator('#grid .meta').all():
                    assert meta.evaluate('e=>e.scrollWidth<=e.clientWidth+1'),(width,meta.inner_text())
                b=multi.locator('.book-author').bounding_box()
                lang=multi.locator('.book-languages').bounding_box()
                assert abs(b['y']+b['height']/2-lang['y']-lang['height']/2)<2,(width,b,lang)
                assert b['width']>8 and b['x']+b['width']<=lang['x']+1,(width,b,lang)
                assert multi.locator('.book-author').evaluate('e=>e.scrollWidth>e.clientWidth')
                assert page.locator('body').evaluate('e=>e.scrollWidth<=e.clientWidth')
                screenshot(page,f'language-shelf-{width}.png')
                language_filter=page.locator('#searchLanguage')
                expect(language_filter).to_be_hidden()
                page.locator('#advancedSearch > summary').click()
                expect(language_filter).to_have_value('')
                assert set(language_filter.locator('option').evaluate_all('es=>es.map(e=>e.value)'))=={'','en','zh','ja','de','es'}
                language_filter.select_option('zh')
                expect(page.locator('#grid .card')).to_have_count(2)
                assert set(page.locator('#grid .card h3').all_text_contents())=={'同语书','多语书'}
                language_filter.select_option('en')
                assert set(page.locator('#grid .card h3').all_text_contents())=={'多语书','待译书'}
                language_filter.select_option('ja')
                expect(page.locator('#grid .card h3')).to_have_text('多语书')
                expect(multi.locator('.language-label')).to_have_text('原 英 · 译 日 中')
                page.locator('#search').fill('旧书')
                expect(page.locator('#grid .card')).to_have_count(0)
                page.locator('#advancedSearch > summary').click()
                expect(page.locator('#grid .card')).to_have_count(0)
                page.locator('#clearFilters').click()
                expect(page.locator('#grid .card h3')).to_have_text('旧书')
                page.locator('#search').fill('')
                expect(page.locator('#grid .card')).to_have_count(4)
                page.locator('#advancedSearch > summary').click()
                expect(language_filter).to_have_value('')
                expect(page.locator('#grid .card')).to_have_count(4)
                assert page.locator('body').evaluate('e=>e.scrollWidth<=e.clientWidth')
                screenshot(page,f'language-filter-{width}.png')
                page.locator('#advancedSearch > summary').click()
                hash_before=page.evaluate('location.hash')
                multi.locator('.language-more').click()
                expect(multi.locator('.language-more')).to_have_attribute('aria-expanded','true')
                expanded=multi.locator('.language-label').inner_text()
                assert expanded=='原 英 · 译 中 德 西 日',expanded
                assert page.evaluate('location.hash')==hash_before
                multi.locator('.language-more').click()
                expect(multi.locator('.language-more')).to_have_attribute('aria-expanded','false')
                multi.locator('a').click()
                expect(page.locator('#content')).to_contain_text('中文第二版')
                if width==320:
                    page.set_viewport_size({'width':320,'height':530})
                    page.locator('#btn-library').click()
                    last=page.locator('#grid .card').last
                    expect(last).to_be_visible()
                    last.scroll_into_view_if_needed()
                    assert page.evaluate('scrollY')>0
                    before=last.bounding_box()['y']
                    last.locator('.cover').click()
                    expect(page.locator('#btn-library')).to_be_visible()
                    page.locator('#btn-library').click()
                    expect(last.locator('a')).to_be_focused()
                    assert abs(last.bounding_box()['y']-before)<2
                    page.set_viewport_size({'width':320,'height':800})
                    multi.locator('a').click()
                    expect(page.locator('#content')).to_contain_text('中文第二版')
                expect(page.locator('body')).to_have_attribute('data-view','pure')
                page.locator('#branch-chip').click()
                expect(page.locator('#set-language')).to_have_value('zh')
                assert set(page.locator('#set-base option').evaluate_all('es=>es.map(e=>e.value)'))=={'V1','V2'}
                page.locator('#set-language').select_option('ja')
                expect(page.locator('#set-base')).to_have_value('V3')
                assert page.locator('#set-base option').count()==1
                screenshot(page,f'language-select-{width}.png')
                page.locator('#settings-submit').click()
                expect(page.locator('#content')).to_contain_text('日本語の本文です。')
                expect(page.locator('#content')).not_to_contain_text('中文第二版第二段')
                expect(page.locator('#content .passage[data-id=C001-P002]')).to_contain_text('ORIGINAL_SECOND')
                expect(page.locator('#content .passage[data-id=C001-P002] .side-source')).to_have_attribute('title','此段暂无译文，显示原文')
                page.reload()
                expect(page.locator('#content')).to_contain_text('日本語の本文です。')
                page.locator('#branch-chip').click()
                page.locator('#set-language').select_option('fr')
                expect(page.locator('#set-base')).to_have_value('V4')
                page.locator('#settings-submit').click()
                expect(page.locator('#content')).to_contain_text('ORIGINAL_FIRST')
                expect(page.locator('#content')).not_to_contain_text('中文第二版')
                expect(page.locator('#content')).not_to_contain_text('日本語の本文です。')
                page.locator('#branch-chip').click()
                page.locator('#set-language').select_option('zh')
                page.locator('#set-base').select_option('V1')
                page.locator('#settings-submit').click()
                expect(page.locator('#content')).to_contain_text('中文第一版')
                expect(page.locator('#content')).not_to_contain_text('日本語の本文です。')
                # Open AI by focused paragraph (not a request). Copy choices are in one menu.
                page.locator('#size').click();open_advanced(page);page.locator('#aiEnabled').check()
                page.locator('#aiClose').click()
                para=page.locator('#content .passage[data-id=C001-P001] p')
                para.click()
                source_text='ORIGINAL_FIRST: the original text is preserved.'
                copied=lambda text: page.wait_for_function(r"async value=>(await navigator.clipboard.readText()).replaceAll('\r\n','\n')===value",arg=text)
                if width>900:
                    expect(page.locator('#blk-ask-ai')).to_be_visible()
                    default=page.locator('#blk-copy .copy-default')
                    expect(default).to_have_attribute('aria-label','复制此段')
                    default.click()
                    copied('译文：\n中文第一版')
                    page.locator('#blk-copy .copy-open').click()
                    expect(page.locator('#copy-menu button:visible')).to_have_text(['复制此段','带上参照'])
                    page.locator('#copy-menu [data-copy=para]').click()
                    contents=page.evaluate('navigator.clipboard.readText()')
                    assert contents.replace('\r\n','\n')=='译文：\n中文第一版',repr(contents)
                    default.click()
                    copied(f'参照：\n{source_text}\n\n译文：\n中文第一版')
                else:expect(page.locator('#selection-ask-ai')).to_be_visible()
                selected=para.evaluate('''e=>{const n=document.createTreeWalker(e,NodeFilter.SHOW_TEXT).nextNode();const r=document.createRange();r.setStart(n,0);r.setEnd(n,2);const s=getSelection();s.removeAllRanges();s.addRange(r);return s.toString()}''')
                tools=page.locator('#blk-copy' if width>900 else '#selection-tools')
                trigger=tools.locator('.copy-open')
                default=tools.locator('.copy-default')
                expect(trigger).to_have_attribute('data-has-selection','')
                if width>900:
                    expect(default).to_have_attribute('aria-label','复制选区＋对照整段')
                    default.click()
                    copied(f'参照：\n{source_text}\n\n译文：\n中文第一版\n\n选段：\n{selected}')
                for action,label,payload in (
                    ('selection','复制选区',f'选段：\n{selected}'),
                    ('selection-paragraph','译文整段',f'译文：\n中文第一版\n\n选段：\n{selected}'),
                    ('selection-reference','参照整段',f'参照：\n{source_text}\n\n选段：\n{selected}'),
                    ('context','对照整段',f'参照：\n{source_text}\n\n译文：\n中文第一版\n\n选段：\n{selected}'),
                ):
                    trigger.click()
                    expect(page.locator('#copy-menu button:visible')).to_have_text(['复制选区','译文整段','参照整段','对照整段'])
                    item=page.locator(f'#copy-menu [data-copy={action}]')
                    expect(item).to_have_text(label)
                    page.evaluate("navigator.clipboard.writeText('clipboard before mode choice')")
                    item.click()
                    assert page.evaluate('navigator.clipboard.readText()')=='clipboard before mode choice'
                    trigger.click()
                    expect(item).to_have_attribute('aria-checked','true')
                    trigger.click()
                    default.click()
                    copied(payload)
                trigger.click()
                colored=page.locator('#copy-menu .copy-mode-name:visible')
                expect(colored).to_have_text(['译文','参照','对照'])
                colors=colored.evaluate_all('''items=>items.map(el=>[getComputedStyle(el).color,
                    getComputedStyle(el.parentElement).color,getComputedStyle(el.parentElement,'::before').content])''')
                assert len(set(row[0] for row in colors))==3
                assert len(set(row[1] for row in colors))==1
                assert all(row[0]!=row[1] and row[2]=='none' for row in colors),colors
                trigger.click()
                assert page.evaluate("localStorage.getItem('obl.copyMode')")=='parallel'
                # Keep exact selection, open by context shortcut, then track another selection without requests.
                (page.locator('#blk-ask-ai') if width>900 else page.locator('#selection-ask-ai')).click()
                expect(page.locator('#aiDrawer')).to_be_visible()
                expect(page.locator('#aiContextStrip')).to_contain_text('C001-P001')
                expect(page.locator('#blk-ask-ai')).to_be_hidden()
                expect(page.locator('#selection-ask-ai')).to_be_hidden()
                para2=page.locator('#content .passage[data-id=C001-P002] p')
                para2.scroll_into_view_if_needed()
                para2.evaluate('''e=>{const n=document.createTreeWalker(e,NodeFilter.SHOW_TEXT).nextNode();const r=document.createRange();r.setStart(n,0);r.setEnd(n,2);getSelection().removeAllRanges();getSelection().addRange(r)}''')
                expect(page.locator('#aiContextStrip')).to_contain_text('C001-P002')
                if width==1440:
                    page.locator('#aiClose').click();choose_view(page,'desk')
                    page.locator('#branch-chip').click()
                    page.locator('#set-language').select_option('ja')
                    page.locator('#settings-submit').click()
                    expect(page.locator('#content')).to_contain_text('日本語の本文です。')
                    expect(page.locator('#content')).not_to_contain_text('中文第一版')
                    page.locator('#size').click()
                    open_advanced(page)
                    page.locator('#set-target').fill('公开版个人稿')
                    page.locator('#set-target').press('Tab')
                    expect(page.locator('#branch-chip')).to_have_attribute('title','本书版本（现本 公开版个人稿，底本 V3）')
                    page.locator('#preferences button[aria-label=关闭]').click()
                    page.on('dialog',lambda dlg: dlg.accept())
                    page.get_by_role('button',name='更多',exact=True).click()
                    page.get_by_role('button',name='导出 Word',exact=True).click()
                    with page.expect_download() as result:
                        page.get_by_role('button',name='当前译本',exact=True).click()
                    download=result.value
                    assert '当前译本' in download.suggested_filename and '中文译本' not in download.suggested_filename
                    with ZipFile(download.path()) as document:
                        assert '日本語の本文です。' in document.read('word/document.xml').decode()

                assert not requests,requests
                assert not errors,errors
                ctx.close()
        # Real local workbench, explicit cross-language existing target must not mix data.
        with server(root,root/'lang-private-data',binary,workspace=lib) as port:
            page=browser.new_page(viewport={'width':1440,'height':800},service_workers='block')
            page.goto(f'http://127.0.0.1:{port}')
            page.locator('#shelves [data-shelf="local"]').click()
            page.locator('#grid .card').filter(has_text='多语书').locator('a').click()
            expect(page.locator('#content')).to_contain_text('中文第二版')
            choose_view(page,'desk')
            page.locator('#branch-chip').click()
            expect(page.locator('#set-language')).to_have_value('zh')
            page.locator('#set-language').select_option('ja')
            expect(page.locator('#set-base')).to_have_value('V3')
            page.locator('#settings-submit').click()
            expect(page.locator('#content')).to_contain_text('日本語の本文です。')
            page.locator('#size').click()
            open_advanced(page)
            page.locator('#set-target').fill('V1')
            page.locator('#set-target').press('Tab')
            expect(page.locator('#settings-msg')).to_contain_text('不同语言')
            page.locator('#set-target').fill('我的日语稿')
            page.locator('#set-target').press('Tab')
            expect(page.locator('#branch-chip')).to_have_attribute('title','本书版本（现本 我的日语稿，底本 V3）')
            page.locator('#preferences button[aria-label=关闭]').click()
            expect(page.locator('#content')).to_contain_text('日本語の本文です。')
            expect(page.locator('#content')).not_to_contain_text('中文第二版第二段')
            page.locator('#content .blk[data-id=C001-P001]').fill('个人日语校订')
            page.locator('#btn-save').click()
            choose_view(page,'pure')
            expect(page.locator('#content')).to_contain_text('日本語の本文です。')
            page.locator('#branch-chip').click()
            page.locator('#set-language').select_option('zh')
            page.locator('#set-base').select_option('V2')
            page.locator('#settings-submit').click()
            expect(page.locator('#content')).to_contain_text('中文第二版')
            choose_view(page,'desk')
            # Pure reading changes neither the workbench base nor its saved draft.
            expect(page.locator('#content')).to_contain_text('个人日语校订')
            expect(page.locator('#branch-chip')).to_have_attribute('title','本书版本（现本 我的日语稿，底本 V3）')
            choose_view(page,'pure')
            expect(page.locator('#content')).to_contain_text('中文第二版')
            page.locator('#branch-chip').click()
            page.locator('#set-language').select_option('ja')
            page.locator('#settings-submit').click()
            expect(page.locator('#content')).to_contain_text('日本語の本文です。')
            choose_view(page,'desk')
            expect(page.locator('#content')).to_contain_text('个人日语校订')
            page.close()
    finally:browser.close()
    print('PASS real Rust compact 320/390/1440 shelves, public direct language→edition, missing translation, local draft isolation, copy and no unsolicited AI')
