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
            data=dict(admin=True,library_downloads=True,books=[item('private','独有私人书'),
                 item('site','站内发布',False)]+[item(ids[s],'同名书',library_source='源'+s[0]) for s in state['copies']])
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
                         bytes=100,revision='c'*64,translation_languages=['zh']),
                    dict(id='r'+'4'*64,book_id='unused',title='未选书',author='作者',available=True,downloaded=False,bytes=40,revision='d'*64)])
        elif path.startswith('libraries/') and path.endswith('/books/same'):
            assert method=='POST'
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
    assert not any('/books/' in path for method,path in requests)
    expect(page.locator('#sourcePicker')).to_have_value(A)
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
    page.locator('#sourceOptions summary').click()
    expect(page.locator('#removeSource')).to_be_disabled()
    page.locator('#sourceOptions summary').click()
    page.locator('#shelves [data-shelf="local"]').click()
    expect(page.locator('#grid .card')).to_have_count(1)
    page.locator('#sourcesButton').click()
    expect(page.locator('#sourceCopies')).to_be_visible()
    expect(page.locator('#downloadedBooks')).to_contain_text('损坏副本')
    page.get_by_role('button',name='损坏副本 · 移除副本',exact=True).click()
    expect(page.locator('#downloadedBooks')).not_to_contain_text('损坏副本')
    page.locator('#closeSources').click()
    page.locator('#shelves [data-shelf="catalog"]').click()
    page.get_by_role('button',name='同名书 · 下载',exact=True).click()
    expect(page.get_by_role('button',name='同名书 · 阅读',exact=True)).to_be_visible()
    expect(catalog).to_contain_text('未选书')
    expect(catalog).not_to_contain_text('独有私人书')
    page.locator('#shelves [data-shelf="local"]').click()
    grid=page.locator('#grid')
    expect(grid).to_contain_text('独有私人书')
    expect(grid).to_contain_text('同名书')
    expect(grid).to_contain_text('源a')
    expect(grid).not_to_contain_text('站内发布')
    page.locator('#shelves [data-shelf="site"]').click()
    expect(grid).to_contain_text('站内发布')
    expect(grid).not_to_contain_text('独有私人书')
    page.locator('#shelves [data-shelf="catalog"]').click()
    expect(catalog).to_contain_text('同名书')
    page.locator('#sourcePicker').select_option(B)
    expect(page.get_by_role('button',name='同名书 · 下载',exact=True)).to_be_visible()
    page.get_by_role('button',name='同名书 · 下载',exact=True).click()
    expect(page.get_by_role('button',name='同名书 · 阅读',exact=True)).to_be_visible()
    state['offline']=True
    page.locator('#refreshCatalog').click()
    expect(page.locator('#sourcesStatus')).to_have_text('网络不可用')
    expect(catalog).to_contain_text('同名书')
    expect(catalog).not_to_contain_text('独有私人书')
    page.locator('#shelves [data-shelf="local"]').click()
    expect(grid.locator('.card')).to_have_count(3)
    expect(grid).to_contain_text('源a')
    expect(grid).to_contain_text('源b')
    assert [path for method,path in requests if method=='POST' and '/books/' in path]==[
        'libraries/'+A+'/books/same','libraries/'+B+'/books/same']
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth')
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
            browser.close()
        print('PASS public catalog / private / site, download, source isolation, offline refresh, 320/390/1440')
    finally:server.shutdown()
