"""Exercise the actual bookshelf + reader in Chromium, with a distinct CORS book origin.
Run: python app/tests/public-source-browser.py [http://127.0.0.1:RUST_PORT]
Without an argument only the HTTP bootstrap/registry are fixture-served; all app JS/HTML is real.
"""
import hashlib,json,sys,threading,shutil,os
from pathlib import Path
from http.server import SimpleHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlsplit,unquote
from playwright.sync_api import sync_playwright,expect

ROOT=Path(__file__).resolve().parents[1]
def raw(x): return json.dumps(x,ensure_ascii=False).encode()
def digest(b): return hashlib.sha256(b).hexdigest()
def fixture(title):
    paragraphs=[{'id':f'C001-B{i}','kind':'paragraph','text':f'Original passage {i}. '+('The paragraph continues. '*80)} for i in (2,3)]
    data={'数据/原文/C001.json':raw([{'id':'C001-B1','kind':'heading','level':1,'text':'An independent book'},*paragraphs]),
          '数据/译文/zh/V1/C001.json':raw({'C001-B1':title+'译文',**{f'C001-B{i}':f'译文第{i}段。'+('以下是续文。'*100) for i in (2,3)}}),
          '数据/译文/ja/JA/C001.json':raw({'C001-B1':'別の翻訳',**{f'C001-B{i}':f'日本語の段落{i}。'+('本文は続きます。'*220) for i in (2,3)}}),
          '数据/项目.json':raw({'title':title,'source_language':'en','target_language':'zh','edition_languages':{'V1':'zh','JA':'ja'},**({'description':'作品介绍 <script>恶意文本</script>', 'source_edition':{'title':'原作版','isbn':'978-0-306-40615-7'}, 'edition_metadata':{'V1':{'description':'中文译本说明'},'JA':{'description':'日译版独立说明'}},'reference_editions':[{'title':'参考书','isbn':'0306406152'}]} if title=='甲书' else {})})}
    size=sum(map(len,data.values()))
    manifest=raw(dict(schema=1,id='same-id',edition='V1',bytes=size,chapters=['C001'],files=[dict(path=k,bytes=len(v),sha256=digest(v)) for k,v in data.items()]))
    book=dict(id='same-id',title=title,path='样本',edition='V1',bytes=size,source_language='en',translation_languages=['zh','ja'],locator=dict(kind='repo-relative',manifest='样本/manifest.json',sha256=digest(manifest)))
    second={**book,'id':'unused','path':'未选','title':'不应下载','locator':{**book['locator'],'manifest':'未选/manifest.json'}}
    return {'catalog.json':raw(dict(schema=1,books=[book,second])),'样本/manifest.json':manifest,**{'样本/'+k:v for k,v in data.items()}}
URLS=['https://registered-a.example/catalog.json','https://registered-b.example/catalog.json']
REGISTRY=[dict(id=digest(url.encode()),url=url,kind='community',name=n) for url,n in zip(URLS,['书库甲','书库乙'])]
def main():
    class Handler(SimpleHTTPRequestHandler):
        def log_message(self,*a):pass
        def do_GET(self):
            self.path=urlsplit(self.path).path
            if self.path=='/api/public-sources':
                self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(raw(REGISTRY));return
            if self.path=='/api/books':
                self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(raw({'books':[],'admin':False}));return
            if self.path in ['/','/public-read']:self.path='/web/index.html'
            super().do_GET()
        def translate_path(self,path):return str(ROOT/unquote(urlsplit(path).path).lstrip('/'))
    server=ThreadingHTTPServer(('127.0.0.1',0),Handler);threading.Thread(target=server.serve_forever,daemon=True).start()
    base=sys.argv[1].rstrip('/') if len(sys.argv)>1 else f'http://127.0.0.1:{server.server_port}'
    data=[fixture('甲书'),fixture('乙书')];requests=[];site_api=[];broken=False
    try:
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=os.environ.get('OPENBOOK_TEST_CHROMIUM') or shutil.which('chromium'),args=['--no-sandbox'])
            page=browser.new_page(viewport={'width':390,'height':844},ignore_https_errors=base.startswith('https://'))
            def respond(route):
                u=urlsplit(route.request.url);i=int(u.hostname.startswith('registered-b'));path=unquote(u.path).lstrip('/')
                requests.append((i,path));body=data[i].get(path)
                if broken and path.endswith('/V1/C001.json'):body=b'{}'
                route.fulfill(status=200 if body else 404,headers={'Content-Type':'application/json','Access-Control-Allow-Origin':'*'},body=body or b'')
            page.route('https://registered-*.example/**',respond)
            if len(sys.argv)>1:
                page.route('**/api/public-sources',lambda route:route.fulfill(json=REGISTRY))
            page.on('request',lambda r:site_api.append(r.url) if '/api/' in r.url else None)
            page.goto(base+'/public-read?source='+REGISTRY[0]['id']);expect(page.get_by_role('heading',name='甲书')).to_be_visible()
            assert requests==[(0,'catalog.json')],requests
            assert not any('/api/libraries' in r for r in site_api)
            page.locator('#grid .card a').first.click()
            expect(page.locator('#content')).to_contain_text('甲书译文')
            for width in (320,390,1440):
                page.set_viewport_size({'width':width,'height':844})
                if not page.locator('#book-bibliography').is_visible():page.locator('#btn-toc').click()
                expect(page.locator('#book-bibliography')).to_be_visible()
                detail=page.locator('#book-bibliography')
                if not detail.locator('#book-bibliography-content').is_visible():detail.locator('summary').click()
                expect(detail).to_contain_text('作品介绍 <script>恶意文本</script>')
                expect(detail.locator('script')).to_have_count(0)
                expect(detail).to_contain_text('9780306406157')
                expect(detail).to_contain_text('中文译本说明')
                expect(detail).not_to_contain_text('日译版独立说明')
                assert detail.evaluate('e=>e.scrollWidth<=e.clientWidth+1')
                if width<1440:page.locator('#closeToc').click()
            page.locator('#branch-chip').click()
            page.locator('#set-language').select_option('ja')
            page.locator('#settings-submit').click()
            expect(page.locator('#content')).to_contain_text('別の翻訳')
            if not page.locator('#book-bibliography').is_visible():page.locator('#btn-toc').click()
            page.locator('#book-bibliography summary').click()
            expect(page.locator('#book-bibliography')).to_contain_text('日译版独立说明')
            expect(page.locator('#book-bibliography')).not_to_contain_text('中文译本说明')
            assert all(i==0 and '未选' not in path for i,path in requests)
            assert not any('/api/book/' in r for r in site_api)
            page.locator('#size').click()
            page.locator('#preferences [data-view=desk]').click()
            if page.locator('#preferences').is_visible():page.locator('#preferences [aria-label=关闭]').click()
            # Pure reading keeps its own edition. The desk must reopen its
            # original Chinese draft before we explicitly choose Japanese.
            expect(page.locator('body')).to_have_attribute('data-view','desk')
            expect(page.locator('#content [data-id=C001-B1]')).to_have_text('甲书译文')
            page.locator('#branch-chip').click()
            page.locator('#set-language').select_option('ja')
            page.locator('#settings-submit').click()
            expect(page.locator('#content [data-id=C001-B1]')).to_have_text('別の翻訳')
            page.locator('#refLanguage').select_option('V1')
            expect(page.locator('#ws-list [data-id=C001-B1] .ws-cur')).to_contain_text('甲书译文')
            def select_words(target):
                page.locator(target).evaluate("""el=>{
                    const node=document.createTreeWalker(el,NodeFilter.SHOW_TEXT).nextNode();
                    const range=document.createRange();
                    range.setStart(node,0);range.setEnd(node,Math.min(2,node.length));
                    const selection=getSelection();selection.removeAllRanges();selection.addRange(range);
                }""")
            def highlighted(target, mode):
                page.wait_for_function("""({target,mode})=>Array.from(CSS.highlights.get(mode)||[]).some(
                    range=>range.startContainer.parentElement.closest(target))""",arg=dict(target=target,mode=mode))
            select_words('#content [data-id=C001-B1]')
            highlighted('#ws-list','sent-approx')
            assert not page.evaluate("CSS.highlights.has('sent-exact')")
            page.locator('#extraRefAdd').click()
            expect(page.locator('#extraRefText')).to_have_text('An independent book')
            select_words('#extraRefText')
            highlighted('#content','sent-approx')
            select_words('#ws-list [data-id=C001-B1] .ws-cur')
            highlighted('#content','sent-approx')
            assert not page.evaluate("CSS.highlights.has('sent-exact')")
            # A different paragraph in the primary reference drives the extra pane.
            other_ref='#ws-list [data-id=C001-B3] .ws-cur'
            page.locator('#content [data-id=C001-B2]').click()
            expect(page.locator('#extraRefId')).to_have_text('C001-B2')
            page.locator('#extraReference .extra-ref-body').evaluate('el=>el.scrollTop=el.scrollHeight')
            select_words(other_ref)
            expect(page.locator('#extraRefId')).to_have_text('C001-B3')
            expect(page.locator('#extraRefText')).to_contain_text('Original passage 3')
            highlighted('#extraRefText','sent-exact')
            select_words('#extraRefText')
            highlighted('#content','sent-exact')
            highlighted('#ws-list','sent-exact')
            page.evaluate('getSelection().removeAllRanges()')
            page.locator('#content [data-id=C001-B3]').click()
            expect(page.locator('#extraRefId')).to_have_text('C001-B3')
            extra=page.locator('#extraReference')
            height=extra.bounding_box()['height']
            split=page.locator('#extraRefSplit');edge=split.bounding_box()
            x,y=edge['x']+edge['width']/2,edge['y']+edge['height']/2
            page.mouse.move(x,y);page.mouse.down();page.mouse.move(x,y+60,steps=3);page.mouse.up()
            assert extra.bounding_box()['height']>height,extra.bounding_box()
            page.locator('#extraRefHead').drag_to(page.locator('#reader-wrap'),source_position={'x':4,'y':8},target_position={'x':30,'y':40})
            expect(extra).to_have_attribute('data-dock','left')
            expect(page.locator('#extraRefId')).to_have_text('C001-B3')
            width=extra.bounding_box()['width'];split.press('ArrowRight')
            assert extra.bounding_box()['width']>width,extra.bounding_box()
            page.locator('#content [data-id=C001-B2]').evaluate("el=>el.scrollIntoView({block:'center',behavior:'instant'})")
            expect(page.locator('#extraRefId')).to_have_text('C001-B2')
            def scroll_fraction(fraction):
                page.locator('#content [data-id=C001-B2]').evaluate("""(block,fraction)=>{
                    const pane=document.querySelector('#reader-wrap'),rect=block.getBoundingClientRect();
                    const inset=rect.top-pane.getBoundingClientRect().top;
                    pane.scrollTop+=inset+fraction*Math.max(0,rect.height-pane.clientHeight);
                }""",fraction)
            extra_scroll=page.locator('#extraReference .extra-ref-body')
            scroll_fraction(.15)
            page.evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))')
            initial=extra_scroll.evaluate('el=>el.scrollTop')
            primary_initial=page.locator('#ws-list').evaluate('el=>el.scrollTop')
            scroll_fraction(.80)
            page.wait_for_function("initial=>document.querySelector('#extraReference .extra-ref-body').scrollTop>initial+20",arg=initial)
            assert page.locator('#ws-list').evaluate('el=>el.scrollTop')>primary_initial+20
            expect(page.locator('#extraRefId')).to_have_text('C001-B2')
            page.locator('#reader-wrap').evaluate('el=>el.scrollTop=0')
            expect(page.locator('#extraRefId')).to_have_text('C001-B1')
            expect(page.locator('#ws-list .ws-row.focus')).to_have_attribute('data-id','C001-B1')
            assert page.locator('#ws-list').evaluate('el=>el.scrollTop')<=2
            assert extra_scroll.evaluate('el=>el.scrollTop')<=2
            page.locator('#refClose').click()
            expect(page.locator('#referencePane')).to_be_hidden()
            expect(page.locator('#extraReference')).to_be_hidden()
            expect(page.locator('#refReopen')).to_be_visible()
            page.locator('#refReopen').click()
            expect(page.locator('#referencePane')).to_be_visible()
            expect(page.locator('#extraReference')).to_be_visible()
            expect(page.locator('#refReopen')).to_be_hidden()
            page.goto(base+'/public-read?source='+REGISTRY[1]['id']);page.locator('#grid .card a').first.click()
            expect(page.locator('#content')).to_contain_text('乙书译文');expect(page.locator('#book-bibliography')).to_have_attribute('hidden','')
            broken=True;page.goto(base+'/public-read?source='+REGISTRY[1]['id']);page.locator('#grid .card a').first.click()
            expect(page.locator('#notice')).to_contain_text('校验');expect(page.locator('#reader')).to_have_attribute('hidden','')
            browser.close()
            # Exercise the production resolver in real Chromium on a secure
            # localhost origin. A failed fresh official catalog must not revive
            # a stale public list, and only a registered official source may back it up.
            REGISTRY[0]['kind']='official'
            broken=False
            browser=p.chromium.launch(executable_path=os.environ.get('OPENBOOK_TEST_CHROMIUM') or shutil.which('chromium'),args=['--no-sandbox'])
            page=browser.new_page(viewport={'width':390,'height':844},ignore_https_errors=base.startswith('https://'))
            OFFICIAL='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json'
            page.route('https://raw.githubusercontent.com/**',lambda route:route.abort())
            page.route('https://gitee.com/api/**',lambda route:route.abort())
            page.route('https://registered-*.example/**',respond)
            if len(sys.argv)>1:
                page.route('**/api/public-sources',lambda route:route.fulfill(json=REGISTRY))
            page.goto(base+'/public-read')
            page.wait_for_load_state('networkidle')
            async_result="""async () => {
              const {openPublicShelf}=await import('/web/public-source-reader.js?live-test');
              const reader=await openPublicShelf(null,{liveOnly:true});
              return {source:reader.source?.url,error:reader.error?.message||null, titles:(await reader.request('books')).books.map(b=>b.title)};
            }"""
            requests.clear()
            available=page.evaluate(async_result)
            assert available=={'source':URLS[0],'error':None,'titles':['甲书','不应下载']},available
            assert requests==[(0,'catalog.json')],requests
            page.unroute('https://registered-*.example/**')
            page.route('https://registered-*.example/**',lambda route:route.abort())
            unavailable=page.evaluate(async_result)
            assert unavailable['error'] and unavailable['titles']==[],unavailable
            browser.close()
        print('PASS: real shelf→reader; catalog first; selected book only; same-id source isolation; corrupt content rejected; no site proxy; fresh official backup and empty on failure')
    finally:server.shutdown()
if __name__=='__main__':main()
