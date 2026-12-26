"""Chromium smoke test of real local Web bookshelf with synthetic Rust API replies."""
import json, os, shutil, threading
from pathlib import Path
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright, expect

ROOT = Path(__file__).resolve().parents[1]
A, B = 'a'*64, 'b'*64
ids = {A:'r'+'1'*64, B:'r'+'2'*64}
def item(id,title,local=True,**fields):
    return dict(id=id,title=title,author='作者',local=local,public=not local,color=1,edition='V1',
                editions=['V1'],source_language='en',translation_languages=['zh'],start='C001',**fields)

def exercise(browser, url, width):
    state = {'copies':[], 'cached':set(), 'offline':False, 'damaged':True}
    requests = []
    page = browser.new_page(viewport={'width':width, 'height':844},service_workers='block')
    def api(route):
        req=route.request
        path=urlsplit(req.url).path.removeprefix('/api/')
        method=req.method
        requests.append((method,path))
        if path=='books':
            data=dict(admin=True,personal_local=True,library_downloads=True,books=[item('private','独有私人书'),
                 item('site','站内发布',False)]+[item(ids[s],'同名书',library_source='源'+s[0]) for s in state['copies']])
        elif path=='libraries' and state.get('empty'):
            data=dict(sources=[],copies=[])
        elif path=='libraries':
            data=dict(sources=[dict(id=s,name='源'+s[0],kind='official' if s==A else 'community',
                  url='https://example.test/'+s+'/catalog.json',cached=s in state['cached'],removable=s!=A) for s in (A,B)],
                  copies=[dict(id=ids[s],title='同名书',source_name='源'+s[0],bytes=100,available=True) for s in state['copies']]+([dict(id='r'+'0'*64,title='损坏副本',source_name='源a',bytes=100,available=False)] if state['damaged'] else []))
        elif path=='libraries/copies/r'+'0'*64:
            assert method=='DELETE';state['damaged']=False;data=dict(ok=True)
        elif path.startswith('libraries/') and path.endswith('/catalog'):
            s=path.split('/')[1]
            if method=='POST':
                if state['offline']: return route.fulfill(status=503,json={'detail':'网络不可用'})
                state['cached'].add(s)
                data=dict(ok=True)
            else:
                data=dict(cached=s in state['cached'],total=2,page_size=40,books=[
                    dict(id=ids[s],book_id='same',title='同名书',author='公版作者',available=True,downloaded=s in state['copies'],
                         cover=True,update=state.get('update',False),bytes=100,revision='c'*64,translation_languages=['zh']),
                    dict(id='r'+'4'*64,book_id='unused',title='未选书',author='作者',available=True,downloaded=False,bytes=40,revision='d'*64)])
        elif path.startswith('libraries/') and path.endswith('/books/same'):
            assert method=='POST'
            if state['offline']:return route.fulfill(status=503,json={'detail':'更新失败'})
            state['copies'].append(path.split('/')[1]);data=dict(ok=True)
        else: data={}
        route.fulfill(json=data)
    page.route('**/api/**',api)
    page.goto(url)
    catalog=page.locator('#publicCatalog')
    expect(catalog).to_be_visible()
    expect(page.locator('#shelfName')).to_have_text('公共书架')
    expect(catalog).to_contain_text('同名书')
    expect(catalog).not_to_contain_text('独有私人书')
    assert ('POST','libraries/'+A+'/catalog') in requests
    assert not any('/books/' in path and not path.endswith('/cover') for method,path in requests)
    expect(page.locator('#sourcePicker')).to_have_value(A)
    expect(page.locator('#sourcePicker')).to_be_hidden()
    expect(page.locator('#shelf')).to_have_attribute('data-view','cover')
    expect(catalog.locator('.cover')).to_have_count(2)
    # A non-image preview must fall back to the built-in cloth artwork.
    expect(catalog.locator('.cover img')).to_have_count(0)
    expect(catalog.locator('.cover svg')).to_have_count(2)
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.locator('#advancedSearch > summary').click()
    page.locator('#shelfView').select_option('list')
    page.locator('#shelves [data-shelf="local"]').click()
    expect(page.locator('#grid .card')).to_have_count(1)
    expect(page.locator('#shelf')).to_have_attribute('data-view','list')
    page.locator('#sourcesButton').click()
    page.locator('#sourceOptions summary').click()
    expect(page.locator('#removeSource')).to_be_disabled()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    expect(page.locator('#sourceCopies')).to_be_visible()
    expect(page.locator('#downloadedBooks')).to_contain_text('损坏副本')
    page.get_by_role('button',name='损坏副本 · 移除副本',exact=True).click()
    expect(page.locator('#downloadedBooks')).not_to_contain_text('损坏副本')
    page.locator('#closeSources').click()
    page.locator('#advancedSearch > summary').click()
    page.locator('#shelves [data-shelf="catalog"]').click()
    page.get_by_role('button',name='同名书 · 获取',exact=True).click()
    expect(page.get_by_role('button',name='同名书 · 阅读',exact=True)).to_be_visible()
    expect(catalog).to_contain_text('未选书')
    expect(catalog).not_to_contain_text('独有私人书')
    page.locator('#shelves [data-shelf="local"]').click()
    grid=page.locator('#grid')
    expect(grid).to_contain_text('独有私人书')
    expect(grid).to_contain_text('同名书')
    expect(grid).to_contain_text('源a')
    expect(grid).not_to_contain_text('站内发布')
    page.locator('#shelves [data-shelf="catalog"]').click()
    expect(catalog).to_contain_text('同名书')
    # A failed refresh of an already-rendered *official* catalog must keep the
    # Rust cache and its existing downloads visible rather than switching mode.
    state['offline']=True
    page.locator('#advancedSearch > summary').click()
    page.locator('#refreshCatalog').click()
    expect(page.locator('#sourcesStatus')).to_have_text('网络不可用')
    expect(catalog).to_be_visible()
    expect(catalog).to_contain_text('同名书')
    expect(page.get_by_role('button',name='同名书 · 阅读',exact=True)).to_be_visible()
    expect(page.locator('#sourcePicker')).to_have_value(A)
    state['offline']=False
    page.locator('#sourcePicker').select_option(B)
    expect(page.get_by_role('button',name='同名书 · 获取',exact=True)).to_be_visible()
    page.locator('#advancedSearch > summary').click()
    page.get_by_role('button',name='同名书 · 获取',exact=True).click()
    expect(page.get_by_role('button',name='同名书 · 阅读',exact=True)).to_be_visible()
    state['offline']=True
    page.locator('#advancedSearch > summary').click()
    page.locator('#refreshCatalog').click()
    expect(page.locator('#sourcesStatus')).to_have_text('网络不可用')
    expect(catalog).to_contain_text('同名书')
    expect(catalog).not_to_contain_text('独有私人书')
    page.locator('#shelves [data-shelf="local"]').click()
    expect(grid.locator('.card')).to_have_count(3)
    expect(grid).to_contain_text('源a')
    expect(grid).to_contain_text('源b')
    page.locator('#sourcesButton').click()
    source_options=page.locator('#sourceOptions')
    if not source_options.evaluate('(node) => node.open'):
        source_options.locator('summary').click()
    page.locator('#privateSourcePicker').select_option(A)
    page.locator('#closeSources').click()
    expect(page.locator('#sourcePicker')).to_have_value(B)
    assert [path for method,path in requests if method=='POST' and '/books/' in path]==[
        'libraries/'+A+'/books/same','libraries/'+B+'/books/same']
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.locator('#advancedSearch > summary').click()
    state['update']=True
    page.reload()
    expect(page.locator('#shelf')).to_have_attribute('data-view','list')
    expect(page.locator('#shelfName')).to_have_text('私人书架')
    expect(grid.locator('.card')).to_have_count(3)
    page.locator('#shelves [data-shelf="catalog"]').click()
    expect(catalog.locator('.card')).to_have_count(2)
    expect(page.locator('#sourcePicker')).to_have_value(B)
    expect(page.locator('#shelfView')).to_be_hidden()
    page.get_by_role('button',name='同名书 · 更新',exact=True).click()
    expect(page.locator('#sourcesStatus')).to_have_text('更新失败')
    expect(page.get_by_role('button',name='同名书 · 阅读',exact=True)).to_be_visible()
    state['empty']=True
    page.reload()
    expect(page.locator('#sourcesStatus')).to_contain_text('暂无书库')
    expect(catalog.locator('.card')).to_have_count(0)
    page.locator('#shelves [data-shelf="local"]').click()
    expect(grid.locator('.card')).to_have_count(3)
    page.close()

def capture_preview(browser, url, width, output):
    """Real Web UI and public catalog metadata; simulated local API, no private data."""
    public = [
        dict(id='the-call-of-cthulhu',title='克苏鲁的呼唤',author='H. P. 洛夫克拉夫特',
             source_language='en',translation_languages=['zh','ja'],bytes=251364),
        dict(id='the-colour-out-of-space',title='星之彩',author='H. P. 洛夫克拉夫特',
             source_language='en',translation_languages=['zh'],bytes=147193),
        dict(id='the-german-ideology-feuerbach-1926',title='德意志意识形态（费尔巴哈篇·1926刊本）',
             author='卡尔·马克思、弗里德里希·恩格斯',
             source_language='de',translation_languages=['zh','en'],bytes=494026),
    ]
    downloaded = set()
    local_ids = {b['id']:'r'+str(index+1)*64 for index,b in enumerate(public)}
    page = browser.new_page(viewport={'width':width,'height':900 if width==1440 else 844},service_workers='block')
    def api(route):
        req=route.request
        path=urlsplit(req.url).path.removeprefix('/api/')
        if path=='books':
            data=dict(admin=False,personal_local=True,library_downloads=True,books=[
                dict(**{k:v for k,v in b.items() if k!='id'},id=local_ids[b['id']],
                     local=True,public=False,color=i+1,edition='V1',editions=['V1'],start='C001',
                     library_source='公版书库') for i,b in enumerate(public) if b['id'] in downloaded])
        elif path=='libraries':
            data=dict(sources=[dict(id=A,name='公版书库',kind='official',
                      url='https://github.com/Jangtsorngnan/openbook-public-library',cached=True,removable=False)],
                      copies=[dict(id=local_ids[b['id']],title=b['title'],source_name='公版书库',
                                   bytes=b['bytes'],available=True) for b in public if b['id'] in downloaded])
        elif path==f'libraries/{A}/catalog':
            data=dict(cached=True,total=len(public),page_size=40,books=[
                dict(**{k:v for k,v in b.items() if k!='id'},id=local_ids[b['id']],book_id=b['id'],
                     available=True,downloaded=b['id'] in downloaded,revision='c'*64,
                     edition='JA' if 'edition_languages' in b else 'V1') for b in public])
        elif path.startswith(f'libraries/{A}/books/') and req.method=='POST':
            downloaded.add(path.rsplit('/',1)[1]);data=dict(ok=True)
        else:data={}
        route.fulfill(json=data)
    page.route('**/api/**',api)
    page.goto(url)
    expect(page.locator('#shelfName')).to_have_text('公共书架')
    for book in public:
        expect(page.locator('#publicCatalog')).to_contain_text(book['title'])
    expect(page.locator('#catalogBooks li')).to_have_count(3)
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.evaluate('document.fonts.ready')
    heading=page.locator('#catalogBooks h3').filter(has_text=public[2]['title'])
    expect(heading).to_have_text(public[2]['title'])
    expect(heading).to_have_attribute('title',public[2]['title'])
    assert heading.evaluate("""el=>getComputedStyle(el).textOverflow==='ellipsis' &&
        getComputedStyle(el).whiteSpace==='nowrap' && el.scrollWidth>el.clientWidth""")
    page.screenshot(path=str(output/f'fixture-{width}-public.png'))
    page.locator('#advancedSearch > summary').click()
    page.locator('#shelfView').select_option('list')
    expect(page.locator('#shelf')).to_have_attribute('data-view','list')
    expect(heading).to_have_text(public[2]['title'])
    expect(heading).to_have_attribute('title',public[2]['title'])
    assert heading.evaluate("""el=>getComputedStyle(el).textOverflow==='ellipsis' &&
        getComputedStyle(el).whiteSpace==='nowrap'""")
    if width==390:
        assert heading.evaluate('el=>el.scrollWidth>el.clientWidth')
    page.locator('#advancedSearch > summary').click()
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.screenshot(path=str(output/f'fixture-{width}-list.png'))
    page.locator('#advancedSearch > summary').click()
    page.locator('#shelfView').select_option('cover')
    page.locator('#advancedSearch > summary').click()
    for book in public[:2]:
        page.get_by_role('button',name=book['title']+' · 获取',exact=True).click()
        expect(page.get_by_role('button',name=book['title']+' · 阅读',exact=True)).to_be_visible()
    page.locator('#shelves [data-shelf="local"]').click()
    expect(page.locator('#shelfName')).to_have_text('私人书架')
    expect(page.locator('#grid .card')).to_have_count(2)
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.evaluate('document.fonts.ready')
    page.screenshot(path=str(output/f'fixture-{width}-private.png'))
    # Preview only: keep true public catalog screenshots intact. Simulate additional
    # translation language options for the real Lovecraft title,
    # without publishing or modifying any book data.
    public[0].update(translation_languages=['ru','fr','de','es','ja','zh'],
                     edition_languages={'JA':'ja','V1':'zh'})
    page.reload()
    page.locator('#shelves [data-shelf="catalog"]').click()
    multi=page.locator('#catalogBooks li').filter(has_text=public[0]['title'])
    label=multi.locator('.language-label')
    more=multi.locator('.language-more')
    expect(label).to_have_text('原 英 · 译 中 日')
    expect(more).to_have_text('+4')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    assert multi.locator('.meta').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    page.screenshot(path=str(output/f'language-demo-{width}-folded.png'))
    more.click()
    expect(label).to_have_text('原 英 · 译 中 日 德 西 法 俄')
    expect(more).to_have_attribute('aria-expanded','true')
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    assert multi.locator('.meta').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    page.screenshot(path=str(output/f'language-demo-{width}-expanded.png'))
    more.click()
    expect(label).to_have_text('原 英 · 译 中 日')
    page.close()

class Handler(SimpleHTTPRequestHandler):
    def log_message(self,*args):pass
    def translate_path(self,path):
        return str(ROOT/('web/index.html' if urlsplit(path).path=='/' else urlsplit(path).path.lstrip('/')))
if __name__=='__main__':
    server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=os.environ.get('OPENBOOK_TEST_CHROMIUM') or shutil.which('chromium'),args=['--no-sandbox'])
            for width in (320,390,1440):exercise(browser,'http://127.0.0.1:'+str(server.server_port),width)
            if os.environ.get('OPENBOOK_SHELF_SCREENSHOT_DIR'):
                output=Path(os.environ['OPENBOOK_SHELF_SCREENSHOT_DIR']);output.mkdir(parents=True,exist_ok=True)
                for width in (390,1440):capture_preview(browser,'http://127.0.0.1:'+str(server.server_port),width,output)
            browser.close()
        print('PASS public catalog / private, download, source isolation, offline refresh, 320/390/1440')
    finally:server.shutdown()
