"""Independent dev.11 Web public transport/private isolation checks.

Run with Chromium and Playwright: python app/tests/shelf-transport-browser.py
The HTTP fixture supplies only synthetic, checksum-valid books. Browser routing
stands in for raw.githubusercontent.com; never uses a genuine remote book, login,
or a user's library. This tests the frontend contract; actual Rust public ACLs
and proxy validation need the Rust suite in addition.
"""
import json
import os
import re
import shutil
from pathlib import Path
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
from urllib.parse import urlsplit, unquote
from source_fixture import build_sources, encode, digest, SHARED, OTHER

APP = Path(__file__).resolve().parents[1]
OFFICIAL = 'https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json'
PREFIX = '/jangtsorngnan/openbook-public-library/main/'
OFFICIAL_ID = digest(OFFICIAL.encode())
PRIVATE_SENTINEL = '服务器私书_不得对访客呈现'
PRIVATE_ID = 'server-private-sentinel'


class Fixture:
    def __init__(self):
        self.routes = build_sources()
        self.server_ok = True
        self.direct_ok = True
        self.server_log = []
        self.direct_log = []
        self.private_writes = []
        self.registry_ok = True
        self.registry_invalid = False
        self.server_invalid = False

    def book_data(self, rel):
        return self.routes.get('A/' + rel)

    def serve(self):
        owner = self
        class Handler(SimpleHTTPRequestHandler):
            def __init__(self, *a, **kw):
                super().__init__(*a, directory=APP, **kw)
            def log_message(self, *args):
                pass
            def reply(self, status, body):
                self.send_response(status)
                self.send_header('Content-Type', 'application/json; charset=utf-8')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            def get_api(self, path):
                owner.server_log.append(path)
                if path == '/api/public-sources':
                    if not owner.registry_ok:
                        return self.reply(503, b'{}')
                    if owner.registry_invalid:
                        return self.reply(200, encode([dict(id='not-a-digest',url='https://wrong.example/catalog.json',kind='official',name='坏目录')]))
                    return self.reply(200, encode([dict(id=OFFICIAL_ID, url=OFFICIAL,
                        kind='official', name='官方书库', transport_url='/api/public-library/catalog.json')]))
                if path == '/api/books':
                    # A genuine remote-mode API exposes public metadata only; sentinels
                    # in inappropriate response fields must never enter browser-local storage.
                    return self.reply(200, encode(dict(admin=False, direct_view=True,
                        library_downloads=False, personal_local=False, books=[], private_workspace=[dict(
                        id=PRIVATE_ID,title=PRIVATE_SENTINEL,local=True,public=False)])))
                if path.startswith('/api/public-library/'):
                    if owner.server_invalid and path.endswith('/catalog.json'):
                        return self.reply(200,b'{bad JSON')
                    data = owner.book_data(path.removeprefix('/api/public-library/'))
                    return self.reply(200 if owner.server_ok and data is not None else 503,
                                      data if owner.server_ok and data is not None else b'{}')
                if path.startswith('/api/book/'+PRIVATE_ID):
                    return self.reply(403,b'{}')
                if path.startswith('/api/'):
                    return self.reply(404,b'{}')
            def do_GET(self):
                path = unquote(urlsplit(self.path).path)
                if path.startswith('/api/'):
                    return self.get_api(path)
                if path in ('/', '/public-read'):
                    self.path = '/web/index.html'
                return super().do_GET()
            def do_POST(self):
                owner.private_writes.append(self.path)
                return self.reply(403,b'{}')
        server = ThreadingHTTPServer(('127.0.0.1',0),Handler)
        Thread(target=server.serve_forever,daemon=True).start()
        return server

    def install_direct(self, page):
        def dispatch(route):
            path=unquote(urlsplit(route.request.url).path)
            assert path.startswith(PREFIX), path
            rel=path[len(PREFIX):]
            self.direct_log.append(rel)
            data=encode(dict(schema=1,revision='fixture-r1',sources=[])) if rel=='sources.json' else self.book_data(rel)
            route.fulfill(status=200 if self.direct_ok and data is not None else 503,
                          headers={'Content-Type':'application/json','Access-Control-Allow-Origin':'*'},
                          body=data if self.direct_ok and data is not None else b'{}')
        page.route('https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/**',dispatch)


def assert_fixture():
    f=Fixture()
    books=json.loads(f.book_data('catalog.json'))['books']
    assert len(books)==2
    for book in books:
        raw=f.book_data(book['locator']['manifest'])
        assert digest(raw)==book['locator']['sha256']
        m=json.loads(raw)
        for entry in m['files']:
            raw=f.book_data(book['path']+'/'+entry['path'])
            assert digest(raw)==entry['sha256'] and len(raw)==entry['bytes']


def check(browser):
    from playwright.sync_api import expect
    f=Fixture();server=f.serve()
    base=f'http://127.0.0.1:{server.server_port}'
    context=browser.new_context(viewport={'width':390,'height':844},service_workers='block')
    page=context.new_page()
    f.install_direct(page)
    public=page.locator('#shelves [data-shelf="catalog"]')
    private=page.locator('#shelves [data-shelf="local"]')
    def card():
        return page.locator('.card:visible').filter(has_text=SHARED)
    def assert_navigation():
        expect(public).to_be_visible()
        expect(private).to_be_visible()
        expect(page.locator('#shelves [data-shelf="site"]')).to_have_count(0)
        expect(page.locator('.card:visible').filter(has_text=PRIVATE_SENTINEL)).to_have_count(0)
    def check_layout():
        assert page.evaluate('document.documentElement.scrollWidth <= innerWidth+1'),'horizontal overflow'
    def reset_requests():
        f.server_log.clear();f.direct_log.clear()
    def open_catalog():
        page.goto(base+'/public-read')
        expect(card()).to_have_count(1)
        assert_navigation()
        for width in (320,390,1440):
            page.set_viewport_size({'width':width,'height':844});check_layout()
    try:
        # A healthy configured server must provide the canonical official public source.
        open_catalog()
        assert '/api/public-library/catalog.json' in f.server_log, f.server_log
        assert f.direct_log==[],f.direct_log
        href=card().locator('a').first.get_attribute('href')
        assert href and 'r'+digest((OFFICIAL_ID+':shared').encode()) in href, ('must use same canonical ID as server acquisition',href)
        assert not any('manifest.json' in x or '/原文/' in x for x in f.server_log)
        # Same-origin server failure must trigger direct official GitHub, without
        # changing the canonical public book identity and its progress keys.
        f.server_ok=False;reset_requests();open_catalog()
        assert 'catalog.json' in f.direct_log,f.direct_log
        assert card().locator('a').first.get_attribute('href')==href
        assert not any('manifest.json' in x or '/原文/' in x for x in f.direct_log)
        # Direct public reading still acquires only a selected book/chapters.
        card().locator('a').first.click()
        expect(page.locator('#content')).to_contain_text('中译 A/shared/r1')
        assert all(OTHER not in p for p in f.direct_log)
        # Reading changes the chapter link from the initial placeholder to the
        # saved chapter. Require BOTH canonical identity and the resumed chapter,
        # not equality with the pre-read placeholder.
        saved_href=href.rsplit('/',1)[0]+'/C001'
        canonical_id=href.split('/')[2]
        assert page.evaluate("(id)=>localStorage.getItem('obl.chapter.'+id)",canonical_id)=='C001'
        # HTTP 200 invalid catalog also falls back rather than replacing cache.
        f.server_ok=True;f.server_invalid=True;reset_requests();open_catalog()
        assert '/api/public-library/catalog.json' in f.server_log and 'catalog.json' in f.direct_log
        assert card().locator('a').first.get_attribute('href')==saved_href, (saved_href,card().locator('a').first.get_attribute('href'))
        # Registry with malformed official must not suppress the canonical official.
        f.registry_invalid=True;reset_requests();open_catalog()
        assert 'catalog.json' in f.direct_log
        assert card().locator('a').first.get_attribute('href')==saved_href, (saved_href,card().locator('a').first.get_attribute('href'))
        # No deployed registry = static website/local UI still uses the same official.
        f.registry_invalid=False;f.registry_ok=False;reset_requests();open_catalog()
        assert 'sources.json' in f.direct_log and 'catalog.json' in f.direct_log
        assert card().locator('a').first.get_attribute('href')==saved_href, (saved_href,card().locator('a').first.get_attribute('href'))
        # After successful browse, both transports fail. Last valid catalog
        # remains, and visiting the private shelf never exposes server private files.
        f.direct_ok=False;reset_requests();open_catalog()
        assert card().locator('a').first.get_attribute('href')==saved_href
        private.click();assert_navigation()
        expect(page.locator('.card:visible').filter(has_text=PRIVATE_SENTINEL)).to_have_count(0)
        more=page.locator('#advancedSearch')
        if not more.evaluate('d=>d.open'): more.locator(':scope > summary').click()
        expect(page.locator('#sourcesButton')).to_be_visible()
        assert not f.private_writes
        assert not any(PRIVATE_ID in p for p in f.server_log)
    finally:
        context.close();server.shutdown();server.server_close()
    print('PASS: canonical public transport priority, 503 fallback, warm offline catalog, source identity, private isolation, no upload')


def main():
    import sys
    assert_fixture()
    if '--fixture-only' in sys.argv:
        print('PASS: synthetic catalog and manifest hashes')
        return
    from playwright.sync_api import sync_playwright
    chromium=os.getenv('OPENBOOK_TEST_CHROMIUM') or os.getenv('OPENBOOK_CHROMIUM') or shutil.which('chromium')
    with sync_playwright() as p:
        browser=p.chromium.launch(executable_path=chromium,args=['--no-sandbox'])
        try: check(browser)
        finally: browser.close()


if __name__=='__main__':
    main()
