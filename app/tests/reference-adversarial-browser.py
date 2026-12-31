"""Independent reference stress tests through real Rust HTTP + Chromium.

All books are synthetic, directory authorization uses a disposable OPFS handle,
and registered remote paths are fulfilled by Playwright without external traffic.
"""
import hashlib
import os
from pathlib import Path
import re
import tempfile
import time
from urllib.parse import unquote, urlsplit
from playwright.sync_api import expect, sync_playwright
from browser_parity import choose_view, original_test, create_offline_fixture
from contract import server


def set_reference(page, edition):
    page.locator('#branch-chip').click()
    page.locator('#set-reference').select_option(edition)
    page.locator('#settings-submit').click()
    expect(page.locator('#settings-dialog')).not_to_be_visible()


def browser_local(browser, origin, root):
    """The JS local reader returns just the requested edition, unlike Rust's
    full versions map. Ref reads must stay lazy and must not mutate a draft."""
    ctx=browser.new_context(viewport={'width':1440,'height':800},service_workers='block')
    page=ctx.new_page()
    errors=[]
    page.on('pageerror',lambda error:errors.append(str(error)))
    try:
        page.route('https://**/*',lambda route:route.abort())
        page.add_init_script("""(() => {
            const proto=FileSystemHandle.prototype;
            Object.defineProperty(proto,'queryPermission',{configurable:true,value:async()=> 'granted'});
            Object.defineProperty(proto,'requestPermission',{configurable:true,value:async()=> 'granted'});
            window.showDirectoryPicker=async()=> (await navigator.storage.getDirectory())
                .getDirectoryHandle('ref-private',{create:true});
            localStorage.setItem('obl.shelf','local');
        })()""")
        page.goto(origin+'/public-read')
        expect(page.locator('#shelfName')).to_have_text('私人书架')
        fixture=original_test('reader-language-browser').fixture(root)/'多语书'
        files={f.relative_to(fixture).as_posix():f.read_text(encoding='utf8')
               for f in fixture.rglob('*.json')}
        page.evaluate("""async files=>{
            const root=await (await navigator.storage.getDirectory()).getDirectoryHandle('ref-private',{create:true});
            const book=await root.getDirectoryHandle('multi',{create:true});
            for(const [path,text] of Object.entries(files)){
                const parts=path.split('/'),name=parts.pop();let dir=book;
                for(const p of parts)dir=await dir.getDirectoryHandle(p,{create:true});
                const output=await(await dir.getFileHandle(name,{create:true})).createWritable();
                await output.write(text);await output.close();
            }
        }""",files)
        page.locator('#advancedSearch > summary').click()
        page.locator('#sourcesButton').click()
        page.locator('#directoryChoose').click()
        card=page.locator('#grid .card').filter(has=page.get_by_role('heading',name='多语书',exact=True))
        expect(card).to_be_visible(timeout=10000)
        card.locator('a').click()
        expect(page.locator('#content')).to_contain_text('中文第二版')
        choose_view(page,'desk')
        paragraph=page.locator('#content .blk[data-id="C001-P001"]')
        page.locator('#mode-zh').click()
        expect(paragraph).to_have_attribute('contenteditable','true')
        paragraph.fill('个人中文工作稿')
        page.locator('#btn-save').click()
        set_reference(page,'V1')   # same-language alternate, not the raw original
        page.locator('#mode-en').click()
        expect(paragraph).to_have_text('中文第一版')
        expect(paragraph).to_have_attribute('contenteditable','false')
        # The current draft is untouched and the reference file remains byte-for-byte unchanged.
        page.locator('#mode-zh').click()
        expect(paragraph).to_have_text('个人中文工作稿')
        expect(paragraph).to_have_attribute('contenteditable','true')
        page.reload()
        expect(paragraph).to_have_text('个人中文工作稿')
        page.locator('#mode-en').click()
        expect(paragraph).to_have_text('中文第一版')
        expect(paragraph).to_have_attribute('contenteditable','false')
        assert page.evaluate("""async()=>{
            const root=await (await navigator.storage.getDirectory()).getDirectoryHandle('ref-private');
            const book=await root.getDirectoryHandle('multi');
            const data=await book.getDirectoryHandle('数据');
            const zh=await (await data.getDirectoryHandle('译文')).getDirectoryHandle('zh');
            const ref=await zh.getDirectoryHandle('V1');
            return JSON.parse(await(await(await ref.getFileHandle('C001.json')).getFile()).text())['C001-P001']==='中文第一版';
        }""")
        # Raw original search must temporarily switch to real original, not
        # silently find the same-language reference; the user's preference survives.
        choose_view(page,'pure')
        page.locator('#mode-en').click()
        expect(page.locator('#content')).to_contain_text('中文第一版')
        page.locator('#find-book').click()
        page.locator('#find-text').fill('ORIGINAL_FIRST')
        hit=page.locator('#find-results button').first
        expect(hit).to_contain_text('原文')
        hit.click()
        expect(page.locator('#content')).to_contain_text('ORIGINAL_FIRST')
        page.locator('#mode-zh').click()
        page.locator('#mode-en').click()
        expect(page.locator('#content')).to_contain_text('中文第一版')
        assert not errors,errors
    finally:
        ctx.close()
    print('PASS browser-local same-language reference, read-only alternate, personal draft persistence, raw original search')


def remote_retry(browser,origin):
    """A late reference request may fill its own cache, never repaint a new
    selection. Failed reference fetches are retried only on explicit action."""
    remote=original_test('public-source-browser')
    data=remote.fixture('甲书')
    source='https://registered-a.example/catalog.json'
    source_id=hashlib.sha256(source.encode()).hexdigest()
    ctx=browser.new_context(viewport={'width':1440,'height':800},service_workers='block')
    page=ctx.new_page()
    pending=[];requests=[];errors=[];ai_requests=[]
    page.on('pageerror',lambda error:errors.append(str(error)))
    page.on('request',lambda request:ai_requests.append(request.url) if '/api/ai/' in request.url else None)
    try:
        headers={'Content-Type':'application/json','Access-Control-Allow-Origin':'*'}
        def respond(route):
            path=unquote(urlsplit(route.request.url).path).lstrip('/')
            requests.append(path)
            if path.endswith('/JA/C001.json'):
                pending.append((route,path));return
            body=data.get(path)
            route.fulfill(status=200 if body else 404,headers=headers,body=body or b'')
        def take_pending():
            # Loading text is painted before fetch reaches Playwright's route callback.
            # Pump protocol events until the delayed response is actually intercepted.
            deadline=time.monotonic()+10
            while not pending and time.monotonic()<deadline:
                page.wait_for_timeout(20)
            assert len(pending)==1,(pending,requests)
            return pending.pop()
        page.route('https://registered-a.example/**',respond)
        page.route('**/api/public-sources',lambda route:route.fulfill(json=[dict(id=source_id,url=source,kind='community',name='参照测试来源')]))
        page.goto(origin+'/public-read?source='+source_id)
        page.locator('#grid .card').filter(has=page.get_by_role('heading',name='甲书',exact=True)).locator('a').click()
        expect(page.locator('#content')).to_contain_text('甲书译文')
        choose_view(page,'pure')
        page.locator('#size').click()
        advanced=page.locator('#advancedPreferences')
        if not advanced.evaluate('el=>el.open'):advanced.locator('summary').click()
        page.locator('#darkThemeEnabled').check()
        expect(page.locator('html')).to_have_class(re.compile('dark-theme'))
        page.locator('#aiEnabled').check()
        expect(page.locator('#preferences')).to_be_hidden()
        expect(page.locator('#aiDrawer')).to_be_visible()
        expect(page.locator('#aiConfigNotice')).to_contain_text('公开阅读页面')
        expect(page.locator('#aiSendBtn')).to_be_disabled()
        expect(page.locator('#aiTestBtn')).to_be_disabled()
        assert not ai_requests,ai_requests
        page.locator('#aiClose').click()
        set_reference(page,'JA')
        page.locator('#mode-en').click()
        expect(page.locator('#content')).to_contain_text('正在读取')
        first,path=take_pending()
        first.fulfill(status=503,headers=headers,body='{}')
        expect(page.locator('#content')).to_contain_text('暂时无法读取')
        # Repeated render/scroll does not retry by itself.
        page.locator('#reader-wrap').evaluate('el=>el.scrollTop=400')
        # A negative assertion needs to wait past the reference scroll debounce.
        page.wait_for_timeout(200)
        expect(page.locator('#content')).to_contain_text('暂时无法读取')
        assert len(pending)==0
        page.locator('#mode-en').click()
        expect(page.locator('#content')).to_contain_text('正在读取')
        retry,path=take_pending()
        set_reference(page,'source')
        expect(page.locator('#content')).to_contain_text('Original passage')
        with page.expect_request_finished(lambda request: request.url==retry.request.url):
            retry.fulfill(status=200,headers=headers,body=data[path])
        # Give the asynchronous hash validation and repaint callback a chance
        # to settle while the raw original remains selected.
        page.wait_for_timeout(250)
        expect(page.locator('#content')).to_contain_text('Original passage')
        expect(page.locator('#content')).not_to_contain_text('別の翻訳')
        set_reference(page,'JA')
        expect(page.locator('#content')).to_contain_text('別の翻訳')
        assert len([p for p in requests if p.endswith('/JA/C001.json')])==2,requests
        assert not pending and not errors,(pending,errors)
    finally:
        ctx.close()
    print('PASS explicit reference retry and stale alternate fetch cannot overwrite raw original or duplicate requests')


def stale_personal_draft(browser, origin):
    """A server edit must not erase or silently rebase a browser draft."""
    guest=browser.new_context(viewport={'width':1440,'height':850},service_workers='block')
    admin=browser.new_context(service_workers='block')
    p=guest.new_page()
    errors=[]
    p.on('pageerror',lambda e:errors.append(str(e)))
    try:
        p.route('https://**/*',lambda r:r.abort())
        p.route('**/api/public-sources',lambda r:r.fulfill(json=[]))
        p.route('**/api/public-library/**',lambda r:r.abort())
        chapter=origin+'/api/book/test/chapter/C001'
        ids=['C001-P001','C001-P002','C001-P003']
        response=guest.request.get(chapter)
        assert response.ok,response.text()
        before={row['id']:row['translated'] for row in response.json() if row['id'] in ids}
        personal=['个人乙：旧稿保留','底本不变的个人稿','个人稿与新底本一致']
        def block(id): return p.locator('#content .blk[data-id="'+id+'"]')
        key='obl.edits.1.["test","V1"]'
        def saved(): return {d['id']:d for d in p.evaluate('key=>JSON.parse(localStorage.getItem(key)||"[]")',key)}
        p.goto(origin+'/?mode=desk#/read/test/C001')
        for id,text in zip(ids,personal):
            expect(block(id)).to_have_attribute('contenteditable','true')
            block(id).fill(text)
        p.locator('#btn-save').click()
        initial=saved()
        assert all(initial[id]['previous']==before[id] and initial[id]['text']==text for id,text in zip(ids,personal))
        expect(p.locator('#content [data-draft-conflict]')).to_have_count(0)

        login=admin.request.post(origin+'/api/login',headers={'X-OBL':'1'},data={'password':'offline-regression-fixture'})
        assert login.ok,login.text()
        for id,text in [(ids[0],'服务器丙：底本更新'),(ids[2],personal[2])]:
            result=admin.request.patch(chapter,headers={'X-OBL':'1'},data={'id':id,'previous':before[id],'text':text})
            assert result.ok,result.text()
        actual={row['id']:row['translated'] for row in guest.request.get(chapter).json() if row['id'] in ids}
        assert actual=={ids[0]:'服务器丙：底本更新',ids[1]:before[ids[1]],ids[2]:personal[2]},actual
        p.reload(wait_until='domcontentloaded')
        for id,text in zip(ids,personal): expect(block(id)).to_have_text(text)
        expect(p.locator('#content [data-draft-conflict]')).to_have_count(1)
        expect(block(ids[0])).to_have_attribute('title',re.compile('底本已更新.*保留个人稿'))
        expect(p.locator('#btn-save')).to_have_attribute('title',re.compile('1 段个人稿仍需核对'))
        block(ids[0]).click()
        badge=p.locator('#ws-list .ws-row[data-id="'+ids[0]+'"] .ws-badge')
        expect(badge).to_have_text('底本已更新')
        expect(badge).to_be_visible()
        assert saved()==initial,'reload silently rebased or removed user draft'

        p.locator('#btn-save').click()
        expect(p.locator('#toast')).to_contain_text('已在此浏览器保存；底本已更新')
        assert saved()==initial
        p.locator('#more').click()
        p.locator('#exportWord').click()
        p.locator('#word-translation').click()
        expect(p.locator('#toast')).to_contain_text('底本有变化，请核对 '+ids[0])
        expect(p.locator('#word-dialog')).not_to_be_visible()
        assert saved()==initial

        block(ids[0]).click()
        p.locator('#more').click()
        p.once('dialog',lambda dialog:dialog.accept())
        p.locator('#restoreParagraph').click()
        expect(block(ids[0])).to_have_text('服务器丙：底本更新')
        expect(p.locator('#content [data-draft-conflict]')).to_have_count(0)
        assert ids[0] not in saved() and saved()[ids[1]]==initial[ids[1]]
        assert not errors,errors
    finally:
        guest.close();admin.close()
    print('PASS stale draft visible conflict, unchanged/converged base, export guard and explicit restore')



def mobile_workspace(browser,binary,root):
    """Synthetic long and short bilingual chapters through the real reader."""
    from contract import write_json
    lib=root/'mobile-desk-library'
    book=lib/'test'/'数据'
    bid='b987654321abc'
    write_json(book/'项目.json',{'reader_id':bid,'title':'手机对照测试','edition':'V1','source_language':'en','target_language':'zh'})
    rows=[{'id':f'C001-P{i:03}','kind':'paragraph','text':(f'Paragraph {i}: this is a reference sentence. '*(38 if i==4 else 5))} for i in range(1,13)]
    write_json(book/'原文/C001.json',rows)
    write_json(book/'译文/zh/V1/C001.json',{r['id']:('这是对应的译文。阅读时按段内位置跟随。'*(48 if i==4 else 7)) for i,r in enumerate(rows,1)})
    short=[{'id':'C002-P001','kind':'paragraph','text':'Short paragraph.'}]
    write_json(book/'原文/C002.json',short)
    write_json(book/'译文/zh/V1/C002.json',{'C002-P001':'第一段短文。'})
    with server(root,root/'mobile-desk-site',binary,direct=lib) as port:
        origin=f'http://127.0.0.1:{port}'
        for width in (320,390):
            ctx=browser.new_context(viewport={'width':width,'height':800},has_touch=True,is_mobile=True,service_workers='block')
            page=ctx.new_page();errors=[]
            page.on('pageerror',lambda exc:errors.append(str(exc)))
            page.route('**/api/public-sources',lambda r:r.fulfill(json=[],headers={'X-OpenBook-Registry':'configured'}))
            page.route('https://**/catalog.json',lambda r:r.fulfill(json={'schema':1,'books':[]},headers={'Access-Control-Allow-Origin':'*'}))
            page.goto(origin+'/?mode=desk#/read/'+bid+'/C001')
            expect(page.locator('#referencePane')).to_be_visible(timeout=10000)
            expect(page.locator('#reader-wrap .blk[data-id=C001-P004]')).to_contain_text('对应的译文')
            upper='#reader-wrap';lower='#ws-list';pid='C001-P004'
            box=page.locator(upper).bounding_box();bottom=page.locator(lower).bounding_box()
            assert box['y']+box['height']<=bottom['y']+1,(box,bottom)
            # All reference rows have fully wrapped text, even before focus.
            assert page.locator('#ws-list .ws-row[data-id=C001-P004] .ws-src').evaluate("el=>getComputedStyle(el).whiteSpace")=='pre-wrap'
            def ratio(pane):
                return page.evaluate("""([pane,id])=>{
                  const p=document.querySelector(pane),r=p.querySelector('[data-id="'+id+'"]');
                  const box=r.getBoundingClientRect(),v=p.getBoundingClientRect();
                  return (v.top-box.top)/Math.max(1,box.height-v.height);
                }""",[pane,pid])
            def position(pane,frac):
                # Wheel marks the genuine input owner without relying on
                # OS-specific inertial wheel distances. The actual DOM then scrolls.
                page.evaluate("""([pane,id,frac])=>{
                  const p=document.querySelector(pane),r=p.querySelector('[data-id="'+id+'"]');
                  p.dispatchEvent(new WheelEvent('wheel',{deltaY:1,bubbles:true}));
                  const box=r.getBoundingClientRect(),v=p.getBoundingClientRect();
                  if(box.height<=v.height)throw Error('long paragraph does not overflow');
                  p.scrollTop+=box.top-v.top+frac*(box.height-v.height);
                }""",[pane,pid,frac])
            def matched(pane,frac):
                page.wait_for_function("""([pane,id,frac])=>{
                  const p=document.querySelector(pane),r=p.querySelector('[data-id="'+id+'"]');
                  const b=r.getBoundingClientRect(),v=p.getBoundingClientRect();
                  return Math.abs((v.top-b.top)/Math.max(1,b.height-v.height)-frac)<.12;
                }""",arg=[pane,pid,frac])
            position(upper,.56);matched(lower,.56)
            before=ratio(upper)
            page.wait_for_timeout(130) # detect program scroll feedback, not a loading wait
            assert abs(ratio(upper)-before)<.02
            position(lower,.25);matched(upper,.25)
            before=ratio(lower)
            page.wait_for_timeout(130)
            assert abs(ratio(lower)-before)<.02
            if os.getenv('OPENBOOK_SCREENSHOTS'):
                dst=Path(os.environ['OPENBOOK_SCREENSHOTS']);dst.mkdir(parents=True,exist_ok=True)
                page.screenshot(path=dst/f'mobile-desk-{width}.png',animations='disabled')
            # Selection in the source pane must leave that pane still while
            # an approximate or exact match is painted in the other one.
            source=page.locator('#ws-list .ws-row[data-id=C001-P004] .ws-src')
            choose_lower_sentence=lambda:source.evaluate("""el=>{
              const walker=document.createTreeWalker(el,NodeFilter.SHOW_TEXT);
              const n=walker.nextNode();const r=document.createRange();
              const at=Math.floor(n.length*.25);r.setStart(n,at);r.setEnd(n,Math.min(n.length,at+18));
              getSelection().removeAllRanges();getSelection().addRange(r);
            }""")
            choose_lower_sentence()
            page.wait_for_function("()=>CSS.highlights.has('sent-exact')||CSS.highlights.has('sent-approx')")
            if os.getenv('OPENBOOK_SCREENSHOTS'):
                page.screenshot(path=dst/f'mobile-desk-focus-{width}.png',animations='disabled')
            page.evaluate('()=>getSelection().removeAllRanges()')
            page.wait_for_function("()=>!CSS.highlights.has('sent-exact')&&!CSS.highlights.has('sent-approx')")
            # A real mouse/keyboard-accessible splitter updates both viewport heights.
            splitter=page.locator('#auxSplit');expect(splitter).to_be_visible()
            old=page.locator('#panel').bounding_box()['height']
            splitter.focus();page.keyboard.press('ArrowUp')
            page.wait_for_function("height=>Math.abs(document.querySelector('#panel').clientHeight-height)>10",arg=old)
            assert page.locator(upper).bounding_box()['height']>=90
            # Existing AI control uses the same lower pane and restores reference.
            page.locator('#size').click()
            advanced=page.locator('#advancedPreferences')
            if not advanced.evaluate('el=>el.open'):advanced.locator('summary').click()
            page.locator('#aiEnabled').check()
            expect(page.locator('#aiDrawer')).to_be_visible()
            expect(page.locator('#referencePane')).to_be_hidden()
            page.locator('#aiClose').click()
            expect(page.locator('#referencePane')).to_be_visible()
            # Preserve the selection for AI capture at the moment of opening;
            # a formerly selected lower pane must not freeze coupled scrolling.
            position(lower,.25);matched(upper,.25)
            choose_lower_sentence()
            page.wait_for_function("()=>CSS.highlights.has('sent-exact')||CSS.highlights.has('sent-approx')")
            page.locator('#aiToggleReader').evaluate('el=>el.click()')
            expect(page.locator('#aiDrawer')).to_be_visible()
            expect(page.locator('#referencePane')).to_be_hidden()
            page.wait_for_function("()=>!CSS.highlights.has('sent-exact')&&!CSS.highlights.has('sent-approx')")
            page.locator('#aiClose').evaluate('el=>el.click()')
            expect(page.locator('#referencePane')).to_be_visible()
            position(upper,.44);matched(lower,.44)
            position(lower,.25);matched(upper,.25)
            page.locator('#btn-toc').click()
            page.locator('#toc-list .active').click()
            page.wait_for_function("""()=>{
                const u=document.querySelector('#reader-wrap'),l=document.querySelector('#ws-list');
                return u.scrollTop<=1&&l.scrollTop<=1&&
                  u.querySelector('.blk.focus')?.dataset.id==='C001-P001'&&
                  l.querySelector('.ws-row.focus')?.dataset.id==='C001-P001';
            }""")
            # The page has 40vh min-height plus padding/navigation, so a tall
            # portrait viewport + existing 25% lower split lets both panes fit.
            page.set_viewport_size({'width':width,'height':1000})
            splitter.focus();page.keyboard.press('Home')
            for _ in range(5):page.keyboard.press('ArrowDown')
            page.wait_for_function("()=>document.querySelector('#reader-wrap').clientHeight>=650")
            page.locator('#btn-toc').click()
            page.locator('#toc-list .toc-item').nth(1).click()
            expect(page.locator('#reader-wrap [data-id=C002-P001]')).to_contain_text('短文')
            page.wait_for_function("""()=>{
                const u=document.querySelector('#reader-wrap'),l=document.querySelector('#ws-list');
                return u.scrollHeight-u.clientHeight<=1&&l.scrollHeight-l.clientHeight<=1&&
                  u.querySelector('.blk.focus')?.dataset.id==='C002-P001'&&
                  l.querySelector('.ws-row.focus')?.dataset.id==='C002-P001';
            }""")
            choose_view(page,'pure')
            expect(page.locator('#referencePane')).to_be_hidden()
            assert not errors,errors
            ctx.close()
    print('PASS mobile desk: independent full panes, proportional bidirectional alignment, selection and AI replacement')


def main():
    binary=Path(os.environ['OPENBOOK_RUST_BIN']).resolve(strict=True)
    with tempfile.TemporaryDirectory() as folder,sync_playwright() as automation:
        root=Path(folder)
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            with server(root,root/'reference-data',binary) as port:
                origin=f'http://127.0.0.1:{port}'
                browser_local(browser,origin,root)
                remote_retry(browser,origin)
            data=root/'draft-conflict-data'
            create_offline_fixture(data)
            with server(root,data,binary) as port:
                stale_personal_draft(browser, f'http://127.0.0.1:{port}')
            mobile_workspace(browser,binary,root)
        finally:
            browser.close()


if __name__=='__main__':
    main()
