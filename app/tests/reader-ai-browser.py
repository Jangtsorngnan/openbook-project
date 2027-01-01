"""Real Web reader: optional tools, independent panels, split order, settings memory."""
import argparse
import os
from pathlib import Path
import tempfile
from playwright.sync_api import expect, sync_playwright
from contract import server
from browser_parity import choose_view, open_advanced


def exercise(binary, automation, root):
    from browser_parity import create_book
    data=root/'ai-ui'
    create_book(data,'test','伴读测试书',long=True)
    with server(root,data,binary,ai=True) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            for width in (1440,390,320):
                context=browser.new_context(viewport={'width':width,'height':800},color_scheme='dark',service_workers='block')
                page=context.new_page()
                page.route('**/api/public-sources',lambda r:r.fulfill(json=[],headers={'X-OpenBook-Registry':'configured'}))
                page.route('**/catalog.json',lambda r:r.fulfill(json={'schema':1,'books':[]},headers={'Access-Control-Allow-Origin':'*'}))
                external=[]
                errors=[]
                page.on('request',lambda req:external.append(req.url) if '/api/ai/' in req.url else None)
                page.on('pageerror',lambda error:errors.append(str(error)))
                page.goto(origin)
                expect(page.locator('#grid .card')).to_have_count(1)
                expect(page.locator('#aiToggleShelf')).to_be_hidden()
                if width==1440:assert page.request.get(origin+'/api/books').json()['ai_available'] is True
                expect(page.locator('#searchField')).to_be_hidden()
                page.locator('#advancedSearch > summary').click()
                expect(page.locator('#searchField')).to_be_visible()
                page.locator('#searchField').select_option('author')
                page.locator('#search').fill('伴读')
                expect(page.locator('#grid .card')).to_have_count(0)
                page.locator('#advancedSearch > summary').click()
                expect(page.locator('#grid .card')).to_have_count(0)
                page.locator('#clearFilters').click()
                expect(page.locator('#grid .card')).to_have_count(1)
                page.goto(origin+'/#/read/test/C001')
                expect(page.locator('#content p').first).to_be_visible()
                assert page.locator('body').get_attribute('data-view')=='pure'
                assert not page.locator('html').evaluate('e=>e.classList.contains("dark-theme")')
                expect(page.locator('#panel')).to_be_hidden()
                expect(page.locator('#aiDrawer')).to_be_hidden()
                expect(page.locator('#aiToggleReader')).to_be_hidden()
                page.locator('#size').click()
                expect(page.locator('#advancedPreferences summary')).to_be_visible()
                expect(page.locator('#aiEnabled')).to_be_hidden()
                open_advanced(page)
                expect(page.locator('#aiEnabled')).not_to_be_checked()
                expect(page.locator('#darkThemeEnabled')).not_to_be_checked()
                page.locator('#preferences [aria-label=关闭]').click()
                page.reload()
                expect(page.locator('#content p').first).to_be_visible()
                page.locator('#size').click()
                expect(page.locator('#aiEnabled')).to_be_visible()
                page.locator('#advancedPreferences summary').click()
                page.locator('#preferences [aria-label=关闭]').click()
                page.reload()
                expect(page.locator('#content p').first).to_be_visible()
                page.locator('#size').click()
                expect(page.locator('#aiEnabled')).to_be_hidden()
                open_advanced(page)
                if width>900:page.locator('#refEnabled').check()
                else:expect(page.locator('#refEnabled')).to_be_hidden()
                page.locator('#aiEnabled').check()
                expect(page.locator('#preferences')).to_be_hidden()
                wrap=page.locator('#reader-wrap')
                drawer=page.locator('#aiDrawer')
                reference=page.locator('#referencePane')
                toggle=page.locator('#aiToggleReader')
                expect(drawer).to_be_visible()
                expect(toggle).to_have_attribute('aria-expanded','true')
                expect(page.locator('#aiPrompt')).to_be_visible()
                assert not external,external
                toggle.click()
                expect(drawer).to_be_hidden()
                page.locator('#size').click()
                open_advanced(page)
                shortcut=page.locator('#aiOpenShortcut')
                shortcut.scroll_into_view_if_needed()
                header=page.locator('#preferences .dlgTitle')
                expect(header).to_be_in_viewport()
                assert header.bounding_box()['y']>=page.locator('#preferences').bounding_box()['y']
                shortcut.click()
                expect(page.locator('#preferences')).to_be_hidden()
                expect(drawer).to_be_visible()
                toggle.click()
                expect(drawer).to_be_hidden()
                def scroll():return wrap.evaluate('e=>e.scrollTop')
                def assert_mobile_split():
                    expect(drawer).to_be_visible()
                    expect(page.locator('#content')).to_be_visible()
                    assert page.locator('#reader-wrap').count()==1
                    page.wait_for_function("""()=>{
                      const reader=document.querySelector('#reader-wrap').getBoundingClientRect();
                      const ai=document.querySelector('#aiDrawer').getBoundingClientRect();
                      return reader.height>=65 && reader.bottom<=ai.top+1 && ai.bottom<=innerHeight+1;
                    }""")
                if width<901:
                    expect(reference).to_be_hidden()
                    expect(page.locator('#panel')).to_be_hidden()
                    wrap.evaluate('e=>e.scrollTop=580')
                    before_scroll=scroll()
                    toggle.click()
                    assert_mobile_split()
                    expect(reference).to_be_hidden()
                    assert abs(scroll()-before_scroll)<=1,(scroll(),before_scroll)
                    expect(page.locator('#mode-en')).to_be_visible()
                    expect(page.locator('#mode-zh')).to_be_visible()
                    assert page.locator('body').get_attribute('data-view')=='pure'
                else:
                    choose_view(page,'desk')
                    expect(reference).to_be_visible()
                    wrap.evaluate('e=>e.scrollTop=1500')
                    page.wait_for_timeout(200)
                    before=page.locator('#panel').bounding_box()
                    reader_before=wrap.bounding_box()
                    page.locator('#aiToggleReader').click()
                    expect(drawer).to_be_visible()
                    expect(reference).to_be_visible()
                    expect(page.locator('#ws-list .ws-row.focus')).to_be_visible()
                    ref=reference.bounding_box()
                    ai=drawer.bounding_box()
                    assert ai['y']+ai['height']<=ref['y']+1,(ai,ref)
                    assert abs(ai['x']-before['x'])<=1 and abs(wrap.bounding_box()['width']-reader_before['width'])<=1
                def check_desktop_focus():
                    if width<901:return
                    expect(page.locator('#ws-list .ws-row.focus')).to_be_visible()
                    page.wait_for_function('''()=>{const p=document.querySelector("#ws-list").getBoundingClientRect();const r=document.querySelector("#ws-list .focus").getBoundingClientRect();return r.top<p.bottom && r.bottom>p.top}''')
                check_desktop_focus()
                expect(page.locator('#auxSplit')).to_be_visible()
                ai=drawer.bounding_box()
                split=page.locator('#auxSplit').bounding_box()
                page.mouse.move(split['x']+split['width']/2,split['y']+split['height']/2)
                page.mouse.down();page.mouse.move(split['x']+split['width']/2,split['y']+split['height']/2+60,steps=5);page.mouse.up()
                assert abs(drawer.bounding_box()['height']-ai['height'])>10
                check_desktop_focus()
                page.locator('#auxSplit').dblclick()
                check_desktop_focus()
                if width>900:
                    focus_id=page.locator('#ws-list .ws-row.focus').get_attribute('data-id')
                    position=wrap.evaluate('e=>e.scrollTop')
                    messages=page.locator('#aiMessages')
                    messages.evaluate('e=>{for(let i=0;i<40;i++){const item=document.createElement("p");item.className="test-scroll-item";item.textContent="Synthetic chat line "+i;e.append(item)}e.scrollTop=e.scrollHeight}')
                    page.wait_for_timeout(150)
                    assert page.locator('#ws-list .ws-row.focus').get_attribute('data-id')==focus_id
                    assert abs(wrap.evaluate('e=>e.scrollTop')-position)<=1
                    messages.evaluate('e=>e.querySelectorAll(".test-scroll-item").forEach(x=>x.remove())')
                if width<901:
                    assert_mobile_split()
                    # Durable short-viewport/keyboard regression. Dynamic viewport
                    # units resize the shell before the visualViewport event updates
                    # its compact controls. Wait for that event, not the assertion.
                    def wait_viewport(height):
                        page.wait_for_function("""height=>{
                          const viewport=window.visualViewport;
                          const shell=document.querySelector('#shell');
                          const panel=document.querySelector('#panel');
                          return viewport && Math.abs(viewport.height-height)<=1 &&
                            Math.abs(parseFloat(shell.style.getPropertyValue('--tools-viewport-height'))-height)<=1 &&
                            panel.classList.contains('short-tools')===(height<500);
                        }""",arg=height,timeout=3000)
                    page.set_viewport_size({'width':width,'height':450})
                    wait_viewport(450)
                    assert_mobile_split()
                    for selector in ('#aiPrompt','#aiSendBtn'):
                        b=page.locator(selector).bounding_box()
                        assert b and b['y']+b['height']<=451,(selector,b)
                    page.set_viewport_size({'width':width,'height':800})
                    wait_viewport(800)
                    assert_mobile_split()
                    # Follow actual visible paragraphs, not the AI pane or an offscreen focus.
                    wrap.evaluate('e=>e.scrollTop=100')
                    old=page.evaluate('Reader.getAiContext().block_id')
                    wrap.evaluate('e=>e.scrollTop=1700')
                    page.wait_for_function('old=>Reader.getAiContext().block_id && Reader.getAiContext().block_id!==old',arg=old)
                    visible_id=page.evaluate('Reader.getAiContext().block_id')
                    expect(page.locator('#aiContextStrip')).to_contain_text(visible_id)
                    expect(reference).to_be_hidden()
                    page.locator('#mode-en').click()
                    expect(page.locator('#content p').first).to_contain_text('Read this paragraph')
                    assert_mobile_split()
                    page.locator('#mode-zh').click()
                    choose_view(page,'parallel')
                    expect(page.locator('#content .pair').first).to_contain_text('Read this paragraph')
                    expect(page.locator('#content .pair').first).to_contain_text('原始译文')
                    assert_mobile_split()
                    choose_view(page,'desk')
                    expect(page.locator('#content .blk[contenteditable=true]').first).to_be_visible()
                    expect(page.locator('#referencePane')).to_be_hidden()
                    assert_mobile_split()
                    choose_view(page,'pure')
                    assert_mobile_split()
                    # Explicit selection can be pinned without sending any request.
                    wrap.evaluate('e=>e.scrollTop=0')
                    page.locator('#content p').first.evaluate('e=>{const r=document.createRange();r.selectNodeContents(e);getSelection().removeAllRanges();getSelection().addRange(r)}')
                    expect(page.locator('#selection-ask-ai')).to_be_hidden()
                    expect(page.locator('#aiContextStrip')).to_contain_text('移除引用')
                    page.locator('#aiContextStrip button').click()
                    page.evaluate('getSelection().removeAllRanges()')
                    close_at=scroll()
                    page.locator('#aiClose').click()
                    expect(page.locator('#panel')).to_be_hidden()
                    assert abs(scroll()-close_at)<=1,(scroll(),close_at)
                    page.locator('#content p').first.evaluate('e=>{const r=document.createRange();r.selectNodeContents(e);getSelection().removeAllRanges();getSelection().addRange(r)}')
                    expect(page.locator('#selection-ask-ai')).to_be_visible()
                    page.locator('#selection-ask-ai').click()
                    assert_mobile_split()
                    expect(page.locator('#aiContextStrip')).to_contain_text('移除引用')
                    # Actual chapter navigation still works with the split open.
                    page.locator('#chapter-nav .next').click()
                    expect(page.locator('#content p').first).to_contain_text('C002')
                    assert_mobile_split()
                    expect(page.locator('#aiContextStrip')).to_contain_text('C002')
                    expect(page.locator('#aiContextStrip')).not_to_contain_text('移除引用')
                    page.locator('#chapter-nav .prev').click()
                    expect(page.locator('#content p').first).to_contain_text('C001')
                    assert_mobile_split()
                expect(page.locator('#aiTools nav')).to_be_hidden()
                if width>900:
                    copy_trigger=page.locator('#blk-copy .copy-open')
                    copy_trigger.evaluate('e=>e.focus({preventScroll:true})')
                    page.keyboard.press('Enter')
                    expect(page.locator('#copy-menu')).to_be_visible()
                    page.keyboard.press('Escape')
                    expect(page.locator('#copy-menu')).to_be_hidden()
                    expect(drawer).to_be_visible()
                    page.locator('#aiTools summary').click()
                    page.keyboard.press('Escape')
                    expect(page.locator('#aiTools nav')).to_be_hidden()
                    expect(drawer).to_be_visible()
                if os.getenv('OPENBOOK_SCREENSHOTS') and width in (1440,390):
                    dest=Path(os.environ['OPENBOOK_SCREENSHOTS']);dest.mkdir(parents=True,exist_ok=True)
                    page.screenshot(path=dest/f'web-tools-{width}.png')
                page.locator('#aiTools summary').click()
                page.locator('[data-ai-tab=settings]').click()
                expect(page.locator('#aiQuoteMode')).to_have_value('both')
                page.locator('#aiQuoteMode').select_option('custom')
                page.locator('#aiApiKey').fill('synthetic-not-a-real-secret')
                page.locator('#aiSaveBtn').click()
                assert 'synthetic-not-a-real-secret' not in page.evaluate('JSON.stringify(localStorage)')
                for key in ('Selection','Paragraph','Reference'):
                    expect(page.locator('#aiContext'+key)).to_be_checked()
                if os.getenv('OPENBOOK_SCREENSHOTS') and width != 320:
                    dest=Path(os.environ['OPENBOOK_SCREENSHOTS']);dest.mkdir(parents=True,exist_ok=True)
                    page.locator('#aiSettingsForm').evaluate('e=>e.scrollTop=0')
                    page.screenshot(path=dest/f'web-ai-settings-{width}.png')
                if width != 320:
                    # Browser fetch mocked locally; Rust integration test separately
                    # asserts the actual provider wire payload. No real model request.
                    received=[]
                    def answer(route):
                        received.append(route.request.post_data_json)
                        route.fulfill(status=200,json={'answer':'本地模拟回答','citations':[]})
                    page.route('**/api/ai/chat',answer)
                    page.on('dialog',lambda dialog: dialog.accept())
                    def tab(name):
                        page.locator('#aiTools summary').click()
                        page.locator('[data-ai-tab='+name+']').click()
                    def select_partial(selector,index=0):
                        row=page.locator(selector).nth(index)
                        row.scroll_into_view_if_needed()
                        selected=row.evaluate('''e=>{
                          const node=document.createTreeWalker(e,NodeFilter.SHOW_TEXT).nextNode();
                          const r=document.createRange();r.setStart(node,0);r.setEnd(node,Math.min(7,node.length));
                          const sel=getSelection();sel.removeAllRanges();sel.addRange(r);return sel.toString();
                        }''')
                        expect(page.locator('#aiContextStrip')).to_contain_text('移除引用')
                        return selected
                    def send():
                        prior=len(received)
                        page.locator('#aiPrompt').fill('验证读取范围')
                        page.evaluate('getSelection().removeAllRanges()')
                        page.locator('#aiSendBtn').click()
                        expect(page.locator('#aiMessages')).to_contain_text('本地模拟回答')
                        page.wait_for_function('()=>!document.querySelector("#aiSendBtn").disabled')
                        assert len(received)==prior+1
                        return received[-1]['context']
                    tab('chat')
                    choose_view(page,'parallel')
                    page.locator('#reader-wrap').evaluate('e=>e.scrollTop=0')
                    partial=select_partial('#content .side-translation')
                    assert len(received)==0
                    if os.getenv('OPENBOOK_SCREENSHOTS'):
                        page.screenshot(path=dest/f'web-ai-selection-{width}.png')
                    result=send()
                    assert result['selection']==partial and result['selection_language']=='translation',result
                    assert result['blocks'][0]['block_id']=='C001-P001' and result['blocks'][0]['edition']=='V1',result
                    assert result['blocks'][0]['paragraph'].startswith('C001 原始译文') and 'Read this paragraph 1.' in result['blocks'][0]['reference'],result
                    # New selection replaces old capture; exact source and translated reference reverse.
                    partial2=select_partial('#content .side-source',1)
                    result=send()
                    assert result['selection']==partial2 and result['selection_language']=='original',result
                    assert result['blocks'][0]['block_id']=='C001-P002',result
                    assert 'Read this paragraph 2.' in result['blocks'][0]['paragraph'] and result['blocks'][0]['reference'].startswith('C001 原始译文'),result
                    # Clicking another paragraph explicitly clears the old exact selection.
                    page.locator('#content .side-translation').nth(2).click()
                    expect(page.locator('#aiContextStrip')).not_to_contain_text('移除引用')
                    result=send()
                    assert 'selection' not in result and result['blocks'][0]['block_id']=='C001-P003',result
                    # Select the next exact quote for independent checkbox checks.
                    select_partial('#content .side-source',1)
                    # All eight preference combinations: all-on already tested.
                    from itertools import product
                    for choices in product((True,False),repeat=3):
                        if all(choices):continue
                        tab('settings')
                        for key,on in zip(('Selection','Paragraph','Reference'),choices):
                            page.locator('#aiContext'+key).set_checked(on)
                        tab('chat')
                        result=send()
                        for field,on in zip(('selection','paragraph','reference'),choices):
                            present=field in (result if field=='selection' else result['blocks'][0])
                            assert present==on,(choices,field,result)
                    assert 'synthetic-not-a-real-secret' not in page.evaluate('JSON.stringify(localStorage)')
                    saved=page.evaluate('JSON.parse(localStorage.getItem("obl.ai.config.v1"))')
                    assert all(saved['context_'+k] is False for k in ('selection','paragraph','reference'))
                    tab('settings')
                    for key in ('Selection','Paragraph','Reference'):
                        page.locator('#aiContext'+key).check()
                    tab('chat')
                    if width>900:choose_view(page,'desk')
                    else:choose_view(page,'pure')
                    assert len(received)==10
                    if width>900:check_cancelled_requests(page,tab)
                page.locator('#aiClose').click()
                expect(drawer).to_be_hidden()
                if width>900:
                    expect(reference).to_be_visible()
                    check_desktop_focus()
                    page.locator('#aiToggleReader').click()
                    page.locator('#refClose').click()
                    expect(reference).to_be_hidden()
                    expect(drawer).to_be_visible()
                    page.locator('#size').click();open_advanced(page);page.locator('#aiEnabled').uncheck()
                    page.locator('#preferences [aria-label=关闭]').click()
                    expect(page.locator('#panel')).to_be_hidden()
                    page.locator('#size').click();open_advanced(page);page.locator('#refEnabled').check()
                    page.locator('#preferences [aria-label=关闭]').click()
                    expect(reference).to_be_visible()
                else:
                    expect(page.locator('#panel')).to_be_hidden()
                    page.locator('#size').click();open_advanced(page);page.locator('#aiEnabled').uncheck()
                    page.locator('#preferences [aria-label=关闭]').click()
                    expect(page.locator('#panel')).to_be_hidden()
                expect(drawer).to_be_hidden()
                expect(page.locator('#aiToggleReader')).to_be_hidden()
                assert len(external)==(10 if width!=320 else 0),external
                assert not errors,errors
                assert page.locator('body').evaluate('e=>e.scrollWidth<=e.clientWidth')
                context.close()
        finally: browser.close()
    print('PASS desktop/mobile split (real chapter above AI), reference focus, modes, keyboard, settings memory, credential privacy and no unsolicited requests')


def check_cancelled_requests(page,tab):
    # Simulate late responses even if the transport ignores cancellation.
    page.evaluate("""()=>{
      const real=window.fetch;
      window.fetch=(url,opts)=>!['/api/ai/test','/api/ai/chat'].includes(url)?real(url,opts):
        new Promise(resolve=>window.lateAI={resolve,signal:opts.signal});
    }""")
    page.locator('#aiPrompt').fill('清空前的问题')
    page.locator('#aiSendBtn').click()
    expect(page.locator('#aiSendBtn')).to_be_disabled()
    page.locator('#aiTools summary').click()
    page.locator('#aiClearChat').click()
    assert page.evaluate('lateAI.signal.aborted')
    page.evaluate("lateAI.resolve(new Response(JSON.stringify({answer:'不应出现的旧回答'})))")
    expect(page.locator('#aiSendBtn')).to_be_enabled()
    expect(page.locator('#aiMessages')).not_to_contain_text('不应出现的旧回答')

    tab('settings')
    page.locator('#aiModel').fill('stale-test-model')
    page.locator('#aiTestBtn').click()
    expect(page.locator('#aiTestBtn')).to_be_disabled()
    page.locator('#aiModel').fill('newly-saved-model')
    page.locator('#aiSaveBtn').click()
    assert page.evaluate('lateAI.signal.aborted')
    page.evaluate("lateAI.resolve(new Response(JSON.stringify({model:'stale-test-model'})))")
    expect(page.locator('#aiTestBtn')).to_be_enabled()
    assert page.evaluate('JSON.parse(localStorage.getItem("obl.ai.config.v1")).model')=='newly-saved-model'
    # Desktop sessions retain their existing close/reopen behavior.
    page.evaluate("OpenBookAI.close();OpenBookAI.open('settings')")
    expect(page.locator('#aiApiKey')).to_have_value('synthetic-not-a-real-secret')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust-bin',type=Path,required=True)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='openbook-reader-ai-') as tmp,sync_playwright() as automation:
        exercise(args.rust_bin.resolve(),automation,Path(tmp))
