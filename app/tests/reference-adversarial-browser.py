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
from browser_parity import choose_view, original_test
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
            const ref=await data.getDirectoryHandle('V1');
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
        finally:
            browser.close()


if __name__=='__main__':
    main()
