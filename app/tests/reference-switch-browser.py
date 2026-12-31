"""Real browser regression: independent current translation and chosen concrete reference."""
import argparse
import os
from pathlib import Path
import tempfile
import time
from urllib.parse import urlparse,parse_qs
from collections import Counter
from playwright.sync_api import expect, sync_playwright
from browser_parity import choose_view
from contract import server,write_json


def fixture(root):
    book=root/'reference-library'/'book'/'数据'
    bookid='b123456789abc'
    write_json(book/'项目.json',{'reader_id':bookid,'title':'参照测试','source_language':'de','edition':'V2','target_language':'zh','edition_languages':{'V1':'zh','V2':'zh','V3':'en','V4':'ja'}})
    write_json(book/'原文/C001.json',[
        {'id':'C001-P001','kind':'paragraph','text':'ORIGINAL German source [^C001-N001] [^C001-N002]'},
        {'id':'C001-P002','kind':'paragraph','text':'ORIGINAL SECOND DIFFERENT'},
        {'id':'C001-N001','kind':'note','text':'ORIGINAL NOTE'},
        {'id':'C001-N002','kind':'note','text':'ORIGINAL LINKED NOTE'},
    ])
    write_json(book/'原文/C002.json',[{'id':'C002-N001','kind':'note','text':'ORIGINAL REMOTE NOTE'}])
    write_json(book/'译文/zh/V1/C001.json',{'C001-P001':'旧版中文','C001-P002':'旧版第二段','C001-N001':'旧版注释'})
    write_json(book/'译文/zh/V2/C001.json',{'C001-P001':'现译中文 [^C001-N001]','C001-P002':'现译第二段','C001-N001':'现译注释'})
    write_json(book/'译文/zh/V2/C002.json',{'C002-N001':'不是英文参照注释'})
    write_json(book/'译文/en/V3/C001.json',{'C001-P001':'English reference [^C001-N001] [^C001-N002] [^C002-N001]',
                                  'C001-N002':'English linked note'})
    write_json(book/'译文/en/V3/C002.json',{'C002-N001':'English remote note'})
    write_json(book/'译文/ja/V4/C001.json',{})
    # Explicit long paragraph with the same unique numeric sentence anchors,
    # but different wrapping and language. A paragraph-top jump will fail.
    src=' '.join(f'Number {n} describes an observation about how readers locate a specific sentence in a long bilingual paragraph.' for n in range(101,141))
    zh=''.join(f'第{n}号描述的是读者如何在一个较长的双语段落中寻找具体的一句话，并且保持阅读的位置。' for n in range(101,141))
    write_json(book/'原文/C003.json',[
        {'id':'C003-P001','kind':'paragraph','text':src},
        {'id':'C003-P002','kind':'paragraph','text':'Continuation. '+src[:800]},
    ])
    write_json(book/'译文/zh/V2/C003.json',{'C003-P001':zh,'C003-P002':'继续阅读。'+zh[:600]})
    write_json(book/'译文/en/V3/C003.json',{'C003-P001':src,'C003-P002':'English continuation'})
    return root/'reference-library',bookid


def exercise(binary,automation,root):
    lib,bookid=fixture(root)
    browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
    with server(root,root/'reference-site',binary,direct=lib) as port:
        origin=f'http://127.0.0.1:{port}'
        chapter_url=origin+'/?mode=pure#/read/'+bookid+'/C001'
        note_url=chapter_url+'/C001-N002'
        def new_page():
            page=browser.new_page(viewport={'width':1440,'height':900},service_workers='block')
            page.route('**/api/public-sources',lambda r:r.fulfill(json=[],headers={'X-OpenBook-Registry':'configured'}))
            page.route('https://**/catalog.json',lambda r:r.fulfill(json={'schema':1,'books':[]},headers={'Access-Control-Allow-Origin':'*'}))
            page.context.grant_permissions(['clipboard-read','clipboard-write'],origin=origin)
            return page
        page=new_page()
        errors=[]
        page.on('pageerror',lambda e:errors.append(getattr(e,'stack',None) or str(e)))
        page.goto(chapter_url)
        first=page.locator('#content [data-id=C001-P001]')
        second=page.locator('#content [data-id=C001-P002]')
        expect(first).to_contain_text('现译中文')
        def choose(ref):
            page.locator('#branch-chip').click()
            expect(page.locator('#set-reference option[value=V1]')).to_have_count(1)
            page.locator('#set-reference').select_option(ref)
            page.locator('#settings-submit').click()
            expect(page.locator('#settings-dialog')).to_be_hidden()
        choose('V3')
        expect(first).to_contain_text('现译中文')
        assert page.evaluate('Reader.getAiContext().reader_edition')=='V2'
        page.locator('#mode-en').click()
        expect(first).to_contain_text('English reference')
        first.locator('.read-cell').click()
        page.locator('#blk-copy .copy-default').click(timeout=5000)
        page.wait_for_function(r"async()=> (await navigator.clipboard.readText()).replaceAll('\r\n','\n').startsWith('参照：\nEnglish reference')")
        first.locator('.read-cell').evaluate("""el=>{
            const text=el.firstChild, range=document.createRange();
            range.setStart(text,0);range.setEnd(text,2);
            getSelection().removeAllRanges();getSelection().addRange(range);
        }""")
        page.locator('#blk-copy .copy-open').click(timeout=5000)
        page.locator('#copy-menu [data-copy=selection-reference]').click()
        page.locator('#blk-copy .copy-default').click()
        page.wait_for_function(r"""async()=>{
            const text=(await navigator.clipboard.readText()).replaceAll('\r\n','\n');
            return text.startsWith('参照：\nEnglish reference')&&text.endsWith('选段：\nEn');
        }""")
        page.evaluate('getSelection().removeAllRanges()')
        expect(second.locator('.read-cell')).to_have_text('—')
        assert 'ORIGINAL' not in second.inner_text()
        expect(page.locator('#counter')).to_contain_text('V3')
        first.locator('.fnref[data-note=C001-N001]').click()
        expect(first.locator('.reading-note')).to_have_text('—')
        first.locator('.fnref[data-note=C002-N001]').click()
        expect(first.locator('.reading-note')).to_have_text('English remote note')
        page.goto(note_url)
        expect(first.locator('.reading-note')).to_have_text('English linked note')
        page.locator('#mode-zh').click()
        expect(first).to_contain_text('现译中文')
        page.locator('#mode-en').click()
        expect(first).to_contain_text('English reference')
        # Search original is temporary and never overwrites the chosen V3.
        page.locator('#find-book').click()
        page.locator('#find-text').fill('ORIGINAL SECOND DIFFERENT')
        page.locator('#find-results button').first.click()
        expect(second).to_contain_text('ORIGINAL SECOND DIFFERENT')
        page.locator('#mode-zh').click()
        page.locator('#mode-en').click()
        expect(first).to_contain_text('English reference')
        # Parallel compares the two concrete versions, not hidden original data.
        choose_view(page,'parallel')
        expect(first.locator('.side-source')).to_contain_text('English reference')
        expect(first.locator('.side-translation')).to_contain_text('现译中文')
        first.locator('.side-translation').evaluate("""el=>{let r=document.createRange();r.selectNodeContents(el);getSelection().removeAllRanges();getSelection().addRange(r)}""")
        ai=page.evaluate('Reader.getAiContext()')
        assert ai['blocks'][0]['reference_edition']=='V3',ai
        assert 'English reference' in ai['blocks'][0]['reference'] and '现译中文' in ai['blocks'][0]['paragraph'],ai
        first.locator('.side-source').evaluate("""el=>{let r=document.createRange();r.selectNodeContents(el);getSelection().removeAllRanges();getSelection().addRange(r)}""")
        ai=page.evaluate('Reader.getAiContext()')
        assert ai['blocks'][0]['edition']=='V3' and ai['blocks'][0]['reference_edition']=='V2',ai
        assert 'English reference' in ai['blocks'][0]['paragraph'] and '现译中文' in ai['blocks'][0]['reference'],ai
        page.evaluate('getSelection().removeAllRanges()')
        choose('V1')
        expect(first.locator('.side-source')).to_have_text('旧版中文')
        choose('V4')
        expect(first.locator('.side-source')).to_have_text('—')
        expect(first.locator('.side-translation')).to_contain_text('现译中文')
        choose('V3')
        choose_view(page,'desk')
        page.locator('#mode-zh').click()
        blk=page.locator('#content .blk[data-id=C001-P001]')
        expect(blk).to_have_attribute('contenteditable','true')
        blk.fill('我的个人改稿 [^C001-N001]')
        page.locator('#mode-en').click()
        expect(blk).to_contain_text('English reference')
        expect(blk).to_have_attribute('contenteditable','false')
        page.locator('#mode-zh').click()
        expect(blk).to_contain_text('我的个人改稿')
        expect(blk).to_have_attribute('contenteditable','true')
        choose('V1')
        expect(blk).to_contain_text('我的个人改稿')
        page.locator('#mode-en').click()
        expect(blk).to_have_text('旧版中文')
        page.locator('#mode-zh').click()
        expect(blk).to_contain_text('我的个人改稿')
        assert not errors,errors
        page.close()
        # Emulate opaque browser/private package chapters (no embedded version
        # maps). Keep the alternate chapter requests observable and controllable.
        page=new_page()
        page.add_init_script(f"localStorage.setItem('obl.quickReference.{bookid}','V1'); localStorage.setItem('obl.copyMode','parallel')")
        pending=[];calls=Counter()
        def send_rows(route):
            response=route.fetch()
            rows=response.json()
            for row in rows:row.pop('versions',None)
            route.fulfill(response=response,json=rows)
        def mock_opaque(route):
            edition=parse_qs(urlparse(route.request.url).query).get('edition',['V2'])[0]
            calls[edition]+=1
            if edition=='V3':
                pending.append(route)
            elif edition=='V4' and calls[edition]==1:
                route.fulfill(status=503,json={'error':'temporary test failure'})
            else:send_rows(route)
        def deliver_reference():
            deadline=time.monotonic()+5
            while not pending and time.monotonic()<deadline:
                page.wait_for_timeout(20)
            assert len(pending)==1,pending
            send_rows(pending.pop())
        page.route('**/api/book/**/chapter/C001*',mock_opaque)
        page.goto(chapter_url)
        first=page.locator('#content [data-id=C001-P001]')
        expect(first).to_contain_text('现译中文')
        # A saved copy mode must load the chosen reference without requiring a view switch.
        assert calls['V1']==0,calls
        first.locator('.read-cell').click()
        copy=page.locator('#blk-copy .copy-default')
        page.evaluate("navigator.clipboard.writeText('previous clipboard')")
        with page.expect_response(lambda response: 'edition=V1' in response.url):
            copy.click()
            expect(page.locator('#toast')).to_contain_text('正在读取参照')
        assert page.evaluate('navigator.clipboard.readText()')=='previous clipboard'
        page.locator('#blk-copy .copy-open').click()
        expect(page.locator('#copy-menu [data-copy=para]')).to_be_visible()
        page.keyboard.press('Escape')
        copy.click()
        page.wait_for_function(r"async()=> (await navigator.clipboard.readText()).replaceAll('\r\n','\n')==='参照：\n旧版中文\n\n译文：\n现译中文'")
        choose('V3')
        page.locator('#mode-en').click()
        expect(first).to_contain_text('正在读取参照')
        choose('V1')
        expect(first).to_have_text('旧版中文')
        deliver_reference()
        # Once that delayed response reaches the page it must fill only V3's cache.
        page.wait_for_timeout(100)
        expect(first).to_have_text('旧版中文')
        choose('V3')
        expect(first).to_contain_text('English reference')
        assert calls['V3']==1,calls
        choose('V4')
        expect(first).to_contain_text('暂时无法读取参照')
        page.wait_for_timeout(100)
        assert calls['V4']==1,calls
        page.locator('#branch-chip').click()
        expect(page.locator('#set-reference')).to_have_value('V4')
        page.locator('#settings-submit').click()
        expect(first).to_have_text('—')
        assert calls['V4']==2,calls
        # A successfully loaded empty chapter does not retry on future use.
        page.locator('#mode-zh').click();page.locator('#mode-en').click()
        expect(first).to_have_text('—')
        assert calls['V4']==2,calls
        # A cold deep link must expand the note when its reference arrives.
        choose('V3')
        page.goto(note_url)
        expect(first).to_contain_text('正在读取参照')
        deliver_reference()
        expect(first.locator('.reading-note')).to_have_text('English linked note')
        page.close()
        exercise_mobile_pure(browser,origin,bookid)
        exercise_focus_and_save(browser,origin,bookid)
    browser.close()
    print('PASS concrete reference: original, same-language and English editions; cold copy, linked and cross-chapter notes, retries, paired AI and private draft isolation')


def exercise_focus_and_save(browser,origin,bookid):
    for width in (390,1440):
        page=browser.new_page(viewport={'width':width,'height':844},has_touch=width==390,service_workers='block')
        page.set_default_timeout(4000)
        page.route('**/api/public-sources',lambda r:r.fulfill(json=[],headers={'X-OpenBook-Registry':'configured'}))
        page.goto(origin+'/?mode=desk#/read/'+bookid+'/C003')
        block=page.locator('.blk[data-id=C003-P001]')
        expect(block).to_be_visible()
        if width>900:
            # A native range survives scrolling. Only an actual new selection may reclaim focus.
            block.evaluate("e=>getSelection().setBaseAndExtent(e.firstChild,2,e.firstChild,8)")
            page.wait_for_function("()=>CSS.highlights.get('sent-exact')?.size||CSS.highlights.get('sent-approx')?.size")
            selected=page.evaluate("getSelection().toString()")
            wrap=page.locator('#reader-wrap')
            wrap.evaluate('e=>e.scrollTop=e.scrollHeight')
            expect(page.locator('.ws-row.focus')).to_have_attribute('data-id','C003-P002')
            page.evaluate("document.dispatchEvent(new Event('selectionchange'))")
            page.wait_for_timeout(100)
            assert page.evaluate("getSelection().toString()")==selected
            expect(page.locator('.blk.focus')).to_have_attribute('data-id','C003-P002')
            wrap.evaluate('e=>e.scrollTop=0')
            expect(page.locator('.ws-row.focus')).to_have_attribute('data-id','C003-P001')
            block.evaluate("e=>getSelection().setBaseAndExtent(e.firstChild,9,e.firstChild,3)")
            page.wait_for_function("()=>CSS.highlights.get('sent-exact')?.size||CSS.highlights.get('sent-approx')?.size")
            page.evaluate('getSelection().removeAllRanges()')
        for fraction in (.45,.98):
            page.locator('#reader-wrap').evaluate('(e,f)=>e.scrollTop=(e.scrollHeight-e.clientHeight)*f',fraction)
            page.wait_for_timeout(180)
            page.locator('.blk.focus').click()
            page.keyboard.type('draft')
            page.keyboard.press('Shift+ArrowLeft')
            page.wait_for_timeout(120)
            snapshot="()=>[document.querySelector('#reader-wrap').scrollTop,document.querySelector('.blk.focus').dataset.id,getSelection().toString()]"
            before=page.evaluate(snapshot)
            assert before[0]>0 and before[2]=='t',before
            page.locator('#btn-save' if width>900 else '#lock').click()
            page.wait_for_timeout(140)
            assert page.evaluate(snapshot)==before,(before,page.evaluate(snapshot))
            if width<900:page.locator('#lock').click()
        if width<900:
            page.locator('#lock').click()
            page.evaluate('getSelection().removeAllRanges()')
            for selector in ('.ws-row.focus .ws-src','.blk.focus'):
                text=page.locator(selector)
                text.evaluate("e=>e.scrollIntoView({block:'start'})")
                page.wait_for_timeout(200)
                pos={'x':64,'y':20}
                if selector.endswith('.ws-src'):
                    # Tap just after a word. The caret resolves to the space
                    # regardless of how the platform font measures the word.
                    pos=text.evaluate("""e=>{
                        const n=e.firstChild,i=n.textContent.indexOf(' '),r=document.createRange();
                        r.setStart(n,i);r.setEnd(n,i+1);
                        const box=r.getBoundingClientRect(),p=e.getBoundingClientRect();
                        return {x:box.left-p.left+box.width*.2,y:box.top-p.top+box.height/2};
                    }""")
                text.tap(position=pos)
                assert page.evaluate("!CSS.highlights.has('sent-selected')")
                text.tap(position=pos)
                page.wait_for_function("()=>CSS.highlights.has('sent-selected')&&(CSS.highlights.has('sent-exact')||CSS.highlights.has('sent-approx'))")
                assert page.evaluate("document.querySelector('.blk.focus').dataset.id===document.querySelector('.ws-row.focus').dataset.id")
            choose_view(page,'parallel')
            page.locator('#size').click()
            page.locator('#pair-layout [data-pair=columns]').click()
            page.locator('#preferences button[aria-label=关闭]').click()
            page.reload()
            row=page.locator('.pair').first
            expect(row).to_be_visible()
            assert row.evaluate("e=>e.children[1].getBoundingClientRect().left>e.children[0].getBoundingClientRect().right && e.scrollWidth<=e.clientWidth+1")
            source=row.locator('.side-source')
            source.evaluate("e=>e.scrollIntoView({block:'start'})")
            # A drag followed by a tap must never count as two taps.
            touch=page.context.new_cdp_session(page)
            def finger(kind,y=None):
                points=[] if y is None else [{'x':72,'y':y}]
                touch.send('Input.dispatchTouchEvent',{'type':kind,'touchPoints':points})
            finger('touchStart',400)
            for y in (370,335,300,280):
                finger('touchMove',y)
            finger('touchEnd')
            page.wait_for_timeout(160)
            assert page.locator('#reader-wrap').evaluate('el=>el.scrollTop>0')
            page.touchscreen.tap(72,280)
            assert page.evaluate("!CSS.highlights.has('sent-selected')")
            page.wait_for_timeout(410)
            source.evaluate("e=>e.scrollIntoView({block:'start'})")
            page.wait_for_timeout(120)
            source.tap(position={'x':25,'y':16})
            assert page.evaluate("!CSS.highlights.has('sent-selected')")
            source.tap(position={'x':25,'y':16})
            page.wait_for_function("()=>CSS.highlights.has('sent-selected')")
            source.dblclick(position={'x':25,'y':16})
            page.wait_for_function("()=>getSelection().toString().trim()&&getSelection().anchorNode.parentElement.closest('.side-source')&&(CSS.highlights.has('sent-exact')||CSS.highlights.has('sent-approx'))")
        page.close()
    print('PASS save and lock retain scroll/selection, two-way double taps, persistent columns and source selection')


def exercise_mobile_pure(browser,origin,bookid):
    """Phone viewport: selected in-paragraph anchor, reversal, stale response."""
    url=origin+'/?mode=pure#/read/'+bookid+'/C003'
    errors=[]
    def new_page(ref):
        page=browser.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True,service_workers='block')
        page.on('pageerror',lambda e:errors.append(getattr(e,'stack',None) or str(e)))
        page.add_init_script(f"localStorage.setItem('obl.readerLanguage','zh');localStorage.setItem('obl.quickReference.{bookid}','{ref}')")
        page.route('**/api/public-sources',lambda r:r.fulfill(json=[],headers={'X-OpenBook-Registry':'configured'}))
        page.route('https://**/catalog.json',lambda r:r.fulfill(json={'schema':1,'books':[]},headers={'Access-Control-Allow-Origin':'*'}))
        return page
    def locate(page,needle,select=True):
        return page.locator('#content [data-id=C003-P001] .read-cell').evaluate(r"""(el,{needle,select})=>{
            const text=el.firstChild,at=text.nodeValue.indexOf(needle),range=document.createRange(),wrap=document.querySelector('#reader-wrap');
            if(at<0)throw Error('missing test phrase');
            range.setStart(text,at);range.setEnd(text,at+needle.length);
            const wr=wrap.getBoundingClientRect();
            wrap.scrollTo({top:wrap.scrollTop+range.getBoundingClientRect().top-wr.top-wr.height*.35,behavior:'instant'});
            if(select){getSelection().removeAllRanges();getSelection().addRange(range);}
            return [...range.getClientRects()].at(-1).top-wr.top;
        }""",{'needle':needle,'select':select})
    def phrase_y(page,needle):
        return page.locator('#content [data-id=C003-P001] .read-cell').evaluate(r"""(el,needle)=>{
            const text=el.firstChild,at=text.nodeValue.indexOf(needle),range=document.createRange();
            range.setStart(text,at);range.setEnd(text,at+needle.length);
            return [...range.getClientRects()].at(-1).top-document.querySelector('#reader-wrap').getBoundingClientRect().top;
        }""",needle)
    def capture_then_switch(page,mode):
        # Model the native iOS toolbar clearing its selection after the
        # initial touch. The actual app listener must have captured it first.
        page.locator(mode).evaluate(r"""b=>{
            b.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,pointerType:'touch',button:0}));
            getSelection().removeAllRanges();b.click();
        }""")

    page=new_page('source')
    # A mobile viewport can resize after reader.js but before app.js
    # provides preferences. Exercise this gap independently of network timing.
    def early_resize(route):
        response=route.fetch()
        route.fulfill(response=response,body=response.body()+b"\n;window.dispatchEvent(new Event('resize'));")
    page.route('**/web/reader.js*',early_resize)
    page.goto(url)
    assert not errors,errors
    cell=page.locator('#content [data-id=C003-P001] .read-cell')
    expect(cell).to_contain_text('第117号')
    original=locate(page,'第117号')
    capture_then_switch(page,'#mode-en')
    expect(cell).to_contain_text('Number 117')
    page.wait_for_function(r"""()=>{const h=CSS.highlights.get('pure-exact');return !!h&&[...h].some(r=>r.toString().includes('Number 117'))}""")
    # The viewport follows the phrase hint. The broader sentence underline
    # can end several lines later depending on the platform's font metrics.
    mapped=page.evaluate(r"""()=>{
        const h=CSS.highlights.get('pure-hint'),r=[...h].find(r=>r.toString().includes('Number 117'));
        return [...r.getClientRects()].at(-1).top-document.querySelector('#reader-wrap').getBoundingClientRect().top;
    }""")
    assert abs(mapped-original)<55,(mapped,original)
    if os.getenv('OPENBOOK_MOBILE_PREVIEW'):
        directory=Path(os.environ['OPENBOOK_MOBILE_PREVIEW']);directory.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=directory/'mobile-pure-reference.png')
    page.locator('#mode-zh').tap()
    expect(cell).to_contain_text('第117号')
    assert abs(phrase_y(page,'第117号')-original)<55
    if os.getenv('OPENBOOK_MOBILE_PREVIEW'):
        page.screenshot(path=directory/'mobile-pure-translation.png')
    # Reverse again but actively move to a different reading location. A
    # viewport-based return must not silently restore the previous selection.
    page.locator('#mode-en').tap()
    expect(cell).to_contain_text('Number 117')
    page.locator('#reader-wrap').dispatch_event('wheel',{'deltaY':200})
    locate(page,'Number 130',False)
    page.locator('#mode-zh').tap()
    expect(cell).to_contain_text('第130号')
    y=phrase_y(page,'第130号')
    assert -100<y<850,(y,'new position did not return to the same sentence area')
    assert abs(phrase_y(page,'第117号')-original)>200
    page.close()

    # Respect the existing sentence-focus preference but preserve the reading
    # anchor when moving between editions.
    page=new_page('source')
    page.add_init_script("localStorage.setItem('reader.settings.global',JSON.stringify({sentenceLocate:false}))")
    page.goto(url)
    expect(page.locator('#content [data-id=C003-P001] .read-cell')).to_contain_text('第117号')
    original=locate(page,'第117号')
    capture_then_switch(page,'#mode-en')
    expect(page.locator('#content [data-id=C003-P001] .read-cell')).to_contain_text('Number 117')
    assert -100<phrase_y(page,'Number 117')<850
    assert page.evaluate("()=>!CSS.highlights.has('pure-approx')&&!CSS.highlights.has('pure-exact')&&!document.querySelector('[data-pure-locate]')")
    page.locator('#mode-zh').tap()
    expect(page.locator('#content [data-id=C003-P001] .read-cell')).to_contain_text('第117号')
    assert abs(phrase_y(page,'第117号')-original)<55
    page.close()

    # Opaque alternate-edition request: reverse before the response and
    # make sure that it can update only its own cache, not the new viewport.
    page=new_page('V3')
    pending=[]
    def opaque(route):
        edition=parse_qs(urlparse(route.request.url).query).get('edition',['V2'])[0]
        if edition=='V3':pending.append(route);return
        response=route.fetch();rows=response.json()
        for row in rows:row.pop('versions',None)
        route.fulfill(response=response,json=rows)
    page.route('**/api/book/**/chapter/C003*',opaque)
    page.goto(url)
    cell=page.locator('#content [data-id=C003-P001] .read-cell')
    expect(cell).to_contain_text('第117号')
    original=locate(page,'第117号')
    capture_then_switch(page,'#mode-en')
    expect(cell).to_contain_text('正在读取参照')
    page.locator('#mode-zh').tap()
    expect(cell).to_contain_text('第117号')
    deadline=time.monotonic()+5
    while not pending and time.monotonic()<deadline:page.wait_for_timeout(20)
    assert len(pending)==1,pending
    response=pending[0].fetch();rows=response.json()
    for row in rows:row.pop('versions',None)
    pending.pop().fulfill(response=response,json=rows)
    page.wait_for_timeout(100)
    expect(cell).to_contain_text('第117号')
    assert abs(phrase_y(page,'第117号')-original)<55
    page.close()
    assert not errors,errors
    print('PASS mobile pure anchor: long selected sentence, native selection loss, reverse, active scrolling and delayed reference')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust-bin',type=Path,required=True)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='openbook-reference-test-') as tmp,sync_playwright() as pw:
        exercise(args.rust_bin.resolve(),pw,Path(tmp))
