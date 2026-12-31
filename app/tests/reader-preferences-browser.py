"""Real Chromium controls, synthetic books and the Rust server; run via browser_parity.py."""
import json
import os
import re
from zipfile import ZipFile
from browser_parity import choose_view, open_advanced
from playwright.sync_api import expect
from contract import direct_fixture, server, write_json

def choose_draft(page, name):
    page.locator('#size').click()
    open_advanced(page)
    page.locator('#set-target').fill(name)
    page.locator('#set-target').press('Tab')
    expect(page.locator('#branch-chip')).to_have_attribute('title',re.compile(name))
    page.locator('#preferences button[aria-label=关闭]').click()


def verify_preferences_layout(page):
    # Wait for the responsive mode switch and dialog rendering before measuring.
    expect(page.locator('#preferences')).to_be_visible()
    expect(page.locator('#desk-display-settings')).to_be_visible()
    open_advanced(page)
    # Native radio/checkboxes must not inherit full-width text input styles.
    for label in page.locator('#desk-display-settings :is(.radio-card,.check-line)').all():
        expect(label).to_be_visible()
        control=label.locator('input').bounding_box()
        text=label.locator('span').bounding_box()
        assert 12<=control['width']<=20 and 12<=control['height']<=20, control
        assert text['x']>=control['x']+control['width']+4, (control,text)
        assert text['height']<=24, text
        assert abs(text['y']+text['height']/2-control['y']-control['height']/2)<3, (control,text)
    assert page.locator('#preferences').evaluate('el=>el.scrollWidth<=el.clientWidth+1')


def verify_issue_link(page, origin):
    page.goto(origin)
    issue=page.get_by_role('link',name='GitHub Issues')
    expect(issue).to_have_attribute('href','https://github.com/Jangtsorngnan/openbook-project/issues')
    expect(issue).to_have_attribute('target','_blank')
    assert 'noopener' in issue.get_attribute('rel')
    for width in (1440,420,320):
        page.set_viewport_size({'width':width,'height':740})
        for item in page.locator('#shelfBar .bar-actions > *:visible').all():
            b=item.bounding_box()
            assert b and b['x']>=0 and b['x']+b['width']<=width+1, (width,b)
        assert page.locator('#shelfBar').evaluate('el=>el.scrollWidth<=el.clientWidth+1')
    page.set_viewport_size({'width':1280,'height':800})
    # Check that an actual click opens a separate tab without sending an issue.
    page.context.route('https://github.com/Jangtsorngnan/openbook-project/issues',
                       lambda route: route.fulfill(body='GitHub Issues'))
    with page.expect_popup() as popup:
        issue.click()
    popup.value.wait_for_load_state()
    assert popup.value.url=='https://github.com/Jangtsorngnan/openbook-project/issues'
    popup.value.close()
    page.context.unroute('https://github.com/Jangtsorngnan/openbook-project/issues')


def desk_fonts(page, width):
    paragraph=page.locator('#content .blk[data-id="C001-P001"]')
    page.set_viewport_size({"width":width,"height":800})
    choose_view(page,"desk")
    expect(page.locator('body')).to_have_attribute('data-view','desk')
    sizes={}
    for size in ("16","21"):
        page.locator("#size").click()
        verify_preferences_layout(page)
        page.locator("#set-font").select_option(size)
        page.locator("#preferences button[aria-label=关闭]").click()
        for lang in ("zh","en","zh"):
            page.locator("#mode-"+lang).click()
            value=paragraph.evaluate("el=>parseFloat(getComputedStyle(el).fontSize)")
            assert abs(value-int(size)*(0.92 if width<=720 else 1))<0.02,(width,lang,size,value)
            assert ("Georgia" in paragraph.evaluate("el=>getComputedStyle(el).fontFamily"))==(lang=="en")
            assert paragraph.evaluate("el=>parseFloat(getComputedStyle(el).lineHeight)")>value
            for kind in ("heading","quote","note"):
                block=page.locator("#content .blk."+kind).first
                val=block.evaluate("el=>parseFloat(getComputedStyle(el).fontSize)")
                if size=="16": sizes[(lang,kind)]=val
                else: assert abs(val/sizes[(lang,kind)]-21/16)<0.005,(width,lang,kind,val)



def exercise(binary, automation, root):
    from browser_parity import create_book
    data=root/'preferences'
    for key,title in [('one','第一本'),('two','第二本')]:
        create_book(data,key,title)
    book_dir=data/'books/one/数据'
    rows=json.loads((book_dir/'原文/C001.json').read_text())
    rows.extend({'id':kind, 'kind':kind, 'text':'Source '+kind, 'level':2} for kind in ('heading','quote','note'))
    write_json(book_dir/'原文/C001.json',rows)
    trans=json.loads((book_dir/'译文/zh/V1/C001.json').read_text())
    trans.update({kind:'译文'+kind for kind in ('heading','quote','note')})
    write_json(book_dir/'译文/zh/V1/C001.json',trans)
    with server(root,data,binary) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            page=browser.new_page(viewport={'width':1280,'height':800},service_workers='block')
            page.set_default_timeout(3500)
            writes=[]
            page.on('request',lambda req:writes.append(req.method) if '/api/' in req.url and req.method!='GET' else None)
            verify_issue_link(page,origin)
            page.goto(origin+'/#/read/one/C001')
            choose_view(page, 'pure')
            page.locator('#mode-en').click()
            page.locator('#size').click()
            page.locator('#larger').click()
            page.locator('[data-space=loose]').click()
            page.locator('#numbers').uncheck()
            page.locator('#preferences button[aria-label=关闭]').click()
            def read_state():
                expect(page.locator('body')).to_have_attribute('data-view','pure')
                expect(page.locator('#mode-en')).to_have_attribute('aria-pressed','true')
                expect(page.locator('#content p').first).to_contain_text('Read this paragraph')
                expect(page.locator('#content .passage').first).to_have_css('font-size','21px')
                expect(page.locator('#content .passage').first).to_have_css('line-height','47.25px')
                assert not page.locator('body').evaluate("el=>el.classList.contains('numbered')")
            read_state()
            page.evaluate("document.documentElement.classList.add('dark-theme')")
            # Pure reading does not use the .pair wrapper from parallel mode.
            source=page.locator('#content p.side-source').first
            expect(source).to_be_visible()
            assert source.evaluate(r"""el=>{
                const luminance=color=>color.match(/\d+/g).slice(0,3).reduce((sum,n,i)=>{
                    const c=n/255;
                    return sum+[.2126,.7152,.0722][i]*(c<=.04045?c/12.92:((c+.055)/1.055)**2.4);
                },0);
                return (luminance(getComputedStyle(el).color)+.05)/(luminance(getComputedStyle(document.body).backgroundColor)+.05)>=4.5;
            }""")
            page.evaluate("document.documentElement.classList.remove('dark-theme')")
            page.reload()
            read_state()
            # Jumping to a translated search hit temporarily reveals it; it must not change the user's preference.
            page.locator('#find-book').click()
            page.locator('#find-text').fill('原始译文')
            page.locator('#find-results button').first.click()
            expect(page.locator('#mode-zh')).to_have_attribute('aria-pressed','true')
            page.reload()
            read_state()
            page.locator('#btn-library').click()
            page.locator('#grid a').filter(has_text='第二本').click()
            read_state()
            choose_view(page, 'desk')
            page.locator('#size').click()
            open_advanced(page)
            controls={'set-font':'16','set-ws-font':'18','set-offset':'8'}
            switches=['set-notes-open','set-sentence-locate','set-autosave']
            for key,val in controls.items(): page.locator('#'+key).select_option(val)
            for key in switches: page.locator('#'+key).uncheck()
            page.locator('#set-en').check()
            page.locator('#preferences button[aria-label=关闭]').click()
            choose_draft(page,'我的乙稿')
            def desk_state():
                page.locator('#size').click()
                open_advanced(page)
                for key,val in controls.items(): expect(page.locator('#'+key)).to_have_value(val)
                for key in switches: expect(page.locator('#'+key)).not_to_be_checked()
                expect(page.locator('#set-en')).to_be_checked()
                page.locator('#preferences button[aria-label=关闭]').click()
            page.reload()
            desk_state()
            expect(page.locator('#branch-chip')).to_have_attribute('title',re.compile('我的乙稿'))
            page.goto(origin+'/#/read/one/C001')
            expect(page).to_have_title('第一本 · OpenBook Project')
            expect(page.locator('#branch-chip')).not_to_have_attribute('title',re.compile('我的乙稿'))
            desk_state()
            # Rotation/resizing can change the preferred mode while the same modal remains open.
            page.locator('#size').click()
            page.set_viewport_size({'width':390,'height':750})
            expect(page.locator('body')).to_have_attribute('data-view','pure')
            expect(page.locator('#read-display-settings')).to_be_visible()
            expect(page.locator('#desk-display-settings')).to_be_hidden()
            page.locator('#preferences button[aria-label=关闭]').click()
            read_state()
            choose_view(page, 'parallel')
            expect(page.locator('#content .pair').first).to_have_css('font-size','21px')
            page.reload()
            expect(page.locator('body')).to_have_attribute('data-view','parallel')
            page.set_viewport_size({'width':1280,'height':800})
            expect(page.locator('body')).to_have_attribute('data-view','desk')
            desk_state()
            page.go_back()
            expect(page).to_have_title('第二本 · OpenBook Project')
            expect(page.locator('#branch-chip')).to_have_attribute('title',re.compile('我的乙稿'))
            page.goto(origin+'/#/read/one/C001')
            for width in (1280,390):
                desk_fonts(page,width)
            assert not writes, writes
        finally:
            browser.close()
    print('PASS reading and workbench preferences across books, reload, history and screen widths')

    local_editions(binary,automation,root)


def local_editions(binary,automation,root):
    data=root/'version-test'
    direct,key,_=direct_fixture(root)
    # This fixture exercises saved preferences on pre-language metadata.
    book=next(d/'数据' for d in direct.iterdir() if (d/'数据/原文/C002.json').is_file())
    meta=book/'项目.json'
    info=json.loads(meta.read_text())
    for field in ('source_language','target_language','edition_languages'):
        info.pop(field,None)
    write_json(meta,info)
    original=book/'原文/C002.json'
    chapter=json.loads(original.read_text())
    chapter['blocks']=[b for b in chapter['blocks'] if b['kind']!='figure']
    write_json(original,chapter)
    for version,name in [('V1','一版'),('V2','二版')]:
        write_json(book/version/'C002.json',{'a':'I','b':name+'分部','c':name+'章名','d':name+'正文'})
    write_json(book/'译文/zh/V1/C001.json',{'intro':'一版前言'})
    write_json(book/'译文/zh/V2/C001.json',{'intro':'二版前言'})
    with server(root,data,binary,workspace=direct) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            page=browser.new_page(viewport={'width':1280,'height':800},service_workers='block')
            # Exercise migration without replacing the saved state on every navigation.
            verify_issue_link(page,origin)
            page.evaluate("""key=>localStorage.setItem('reader.settings.'+key+'@V2',
                JSON.stringify({fontSize:21,wsFont:18,primary:'zh',target:'V1',base:'V2'}))""",key)
            page.goto(origin+'/?mode=desk#/read/'+key+'/C002')
            label=page.locator('#content .reading-group-label').first
            expect(label).to_contain_text('一版分部')
            expect(page.locator('#content')).to_contain_text('一版正文')
            expect(page.locator('#toc-list .active')).to_contain_text('一版章名')
            page.locator('#size').click()
            expect(page.locator('#set-font')).to_have_value('21')
            expect(page.locator('#set-ws-font')).to_have_value('18')
            page.locator('#preferences button[aria-label=关闭]').click()
            assert page.evaluate("JSON.parse(localStorage.getItem('reader.settings.global')).target===undefined")
            for mode in ('pure','parallel'):
                choose_view(page, mode)
                expect(page.locator('#content')).to_contain_text('二版正文')
                expect(label).to_contain_text('二版分部')
                expect(page.locator('#toc-list .active')).to_contain_text('二版章名')
            choose_view(page, 'desk')
            expect(label).to_contain_text('一版分部')
            page.locator('#branch-chip').click()
            page.locator('#set-base').select_option('V1')
            page.locator('#settings-submit').click()
            expect(page.locator('#branch-chip')).to_have_attribute('title',re.compile('底本 V1'))
            choose_draft(page,'独立一版稿')
            # Search/export must request unloaded chapters from the newly selected base, prior to reload.
            page.locator('#find-book').click()
            page.locator('#find-text').fill('一版前言')
            expect(page.locator('#find-count')).to_have_text('1 条结果')
            page.locator('#find-text').fill('二版前言')
            expect(page.locator('#find-count')).to_have_text('0 条结果')
            page.locator('#book-search [data-close]').click()
            page.locator('#more').click()
            page.locator('#exportWord').click()
            page.once('dialog',lambda d:d.accept())
            with page.expect_download(timeout=6000) as download:
                page.locator('#word-translation').click()
            with ZipFile(download.value.path()) as docx:
                text=docx.read('word/document.xml').decode()
                assert '一版前言' in text and '二版前言' not in text
            page.reload()
            expect(page.locator('#branch-chip')).to_have_attribute('title',re.compile('独立一版稿，底本 V1'))
            page.locator('#btn-library').click()
            expect(page.locator('#grid select')).to_have_count(0)
            page.locator('#grid .card').filter(has=page.get_by_role('heading',name='双语书',exact=True)).locator('a').click()
            choose_view(page,'pure')
            page.locator('#branch-chip').click()
            expect(page.locator('#set-language-field')).to_be_hidden()
            page.locator('#set-base').select_option('V2')
            page.locator('#settings-submit').click()
            expect(page.locator('#content')).to_contain_text('二版正文')
            choose_view(page,'desk')
            expect(page.locator('#branch-chip')).to_have_attribute('title',re.compile('现本 V1，底本 V2'))
            expect(label).to_contain_text('一版分部')
        finally:
            browser.close()
    print('PASS old preferences migrated, local edition-specific workbench and reading text/titles isolated')
