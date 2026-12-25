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
    data={'数据/原文/C001.json':raw([{'id':'C001-B1','kind':'heading','level':1,'text':'An independent book'}]),
          '数据/V1/C001.json':raw({'C001-B1':title+'译文'}),
          '数据/JA/C001.json':raw({'C001-B1':'別の翻訳'}),
          '数据/项目.json':raw({'source_language':'en','target_language':'zh','edition_languages':{'V1':'zh','JA':'ja'},**({'description':'作品介绍 <script>恶意文本</script>', 'source_edition':{'title':'原作版','isbn':'978-0-306-40615-7'}, 'edition_metadata':{'V1':{'description':'中文译本说明'},'JA':{'description':'日译版独立说明'}},'reference_editions':[{'title':'参考书','isbn':'0306406152'}]} if title=='甲书' else {})})}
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
            page=browser.new_page(viewport={'width':390,'height':844})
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
            page=browser.new_page(viewport={'width':390,'height':844})
            OFFICIAL='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json'
            page.route('https://raw.githubusercontent.com/**',lambda route:route.abort())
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
