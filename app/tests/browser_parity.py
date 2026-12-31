"""Actual shared-frontend Chromium smoke tests for the Rust development server.
Uses only disposable synthetic data. See contract.py.
"""
import argparse
import importlib.util
import json
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from playwright.sync_api import expect, sync_playwright
from contract import ROOT, server, write_json, PNG, IMAGE


def choose_view(page, mode):
    page.locator('#size').click()
    page.locator(f'#preferences button[data-view="{mode}"]').click()
    expect(page.locator('body')).to_have_attribute('data-view', mode)
    page.locator('#preferences button[aria-label=关闭]').click()


def open_advanced(page):
    advanced=page.locator('#advancedPreferences')
    if not advanced.evaluate('el=>el.open'):
        advanced.locator('summary').click()


def original_test(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / 'app/tests' / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def create_book(data, key, title, public=True, long=False):
    book = data / "books" / key
    chapters = ["C001", "C002", "C003"] if long else ["C001"]
    write_json(book / "book.json", {
        "id":key, "title":title, "author":"作者", "edition":"V1", "public":public,
        "start":"C001", "color":1, "count":len(chapters),
        "toc":[{"id":c,"title":c,"order":i+1} for i,c in enumerate(chapters)]
    })
    for c in chapters:
        rows=[{"id":f"{c}-P{i:03}", "kind":"paragraph","text":("Read this paragraph "+str(i)+". ")*18}
              for i in range(1,31 if long else 3)]
        write_json(book/"数据/译文/zh/V1"/(c+".json"), {row["id"]:c+" 原始译文。"*30 for row in rows})
        if long and c=="C001":
            rows.append({"id":"C001-figure","kind":"figure","text":"图","image":IMAGE})
        write_json(book/"数据/原文"/(c+".json"),rows)
    if long:
        r=book/"数据/资源";r.mkdir(parents=True)
        (r/"封面.png").write_bytes(PNG);(r/IMAGE).write_bytes(PNG)


def create_offline_fixture(data):
    create_book(data,"test","离线测试书",long=True)
    create_book(data,"private","未公开测试书",public=False,long=True)
    salt=bytes(range(16))
    digest=hashlib.scrypt(b"offline-regression-fixture",salt=salt,n=32768,r=8,p=3,maxmem=80*1024*1024)
    write_json(data/"account.json",{"salt":salt.hex(),"hash":digest.hex()})


def revision_image_status(binary, automation, root):
    """Review must distinguish unknown image changes from a known empty list."""
    data=root/'revision-review'
    create_offline_fixture(data)
    with server(root,data,binary) as port, automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox']) as browser:
        origin=f'http://127.0.0.1:{port}'
        page=browser.new_page(service_workers='block')
        login=page.request.post(origin+'/api/login',headers={'X-OBL':'1'},data={'password':'offline-regression-fixture'})
        assert login.ok
        page.goto(origin+'/?mode=desk#/read/test/C001')
        page.locator('#content .blk').first.wait_for()
        page.locator('#more').click()
        page.get_by_role('button',name='核对改稿').click()
        dialog=page.get_by_role('dialog',name='核对改稿 · C001')
        book=data/'books/test/数据'
        tr=book/'译文/zh/V1/C001.json'
        before=tr.read_bytes()
        change={'chapter':'C001','id':'C001-P001','previous':json.loads(before)['C001-P001'],'text':'我建议这样译。'}
        for version,extra,expected in [
            (2,{'images':[],'imagesUnavailable':True},'导出时未能读取插图改动'),
            (2,{'images':[]},'插图改动 0 项'),
            (2,{'images':[{'chapter':'C001','id':'C001-figure','original':IMAGE,'action':'delete'}]},'插图改动 1 项'),
            (1,{},'旧版改稿包仅含文字'),
        ]:
            payload={'format':f'open-book-library/revisions/{version}','book':{'id':'test','edition':'V1'},'changes':[change],**extra}
            dialog.get_by_label('选择改稿包').set_input_files({'name':f'改稿{version}.json','mimeType':'application/json','buffer':json.dumps(payload).encode()})
            expect(dialog.locator('[aria-live]')).to_contain_text(expected)
            check=dialog.get_by_role('checkbox')
            expect(check).to_be_enabled()
            check.check()
            expect(dialog.get_by_role('button',name='合入选中段落')).to_be_enabled()
        assert tr.read_bytes()==before and (book/'资源'/IMAGE).read_bytes()==PNG
    print('PASS revision review: omitted images vs no images; v1/v2 text remains selectable')


def navigation(binary, automation, root):
    data = root/'navigation'
    create_book(data,"first","第一本")
    create_book(data,"second","第二本")
    module = original_test('reader-navigation-browser')
    with server(root, data, binary) as port:
        module.ReaderNavigation().exercise(automation, f'http://127.0.0.1:{port}')
    print('PASS stale navigation and unsaved draft isolation on Rust')


def draft_search(binary, automation, root):
    data = root/'draft_search'
    create_book(data, 'test', '搜索测试书', long=True)
    create_book(data, 'other', '另一册', long=True)
    with server(root, data, binary) as port:
        origin = f'http://127.0.0.1:{port}'
        browser = automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'), args=['--no-sandbox'])
        try:
            page = browser.new_page(service_workers='block', viewport={'width':1280, 'height':800})
            page.goto(origin+'/?mode=desk#/read/test/C002')
            edit = page.locator('#content .blk[contenteditable=true]').first
            edit.fill('这是第二章的个人修改')
            page.locator('#chapter-nav .prev').click()
            expect(page).to_have_url(origin+'/?mode=desk#/read/test/C001/~public')
            page.locator('#find-book').click()
            query=page.locator('#find-text')
            top=query.bounding_box()['y']
            query.fill('第二章的个人修改')
            expect(page.locator('#find-count')).to_have_text('1 条结果')
            assert abs(query.bounding_box()['y']-top)<1
            query.press('ArrowDown')
            expect(page.locator('#find-results button').first).to_be_focused()
            page.keyboard.press('ArrowUp')
            expect(query).to_be_focused()
            query.press('Enter')
            expect(page.locator('#content .blk[contenteditable=true]').first).to_have_text('这是第二章的个人修改')
            for mode in ('pure', 'parallel'):
                choose_view(page, mode)
                page.locator('#find-book').click()
                page.locator('#find-text').fill('第二章的个人修改')
                expect(page.locator('#find-count')).to_have_text('0 条结果')
                page.keyboard.press('Escape')
                expect(page.locator('#book-search')).to_be_hidden()

            # Separate book, same chapter and paragraph IDs: returning to desk must not leak the prior draft.
            page.locator('#btn-library').click()
            page.locator('#search').fill('另一册')
            expect(page.locator('#grid .card')).to_have_count(1)
            page.locator('#grid .card a').click()
            expect(page).to_have_title('另一册 · OpenBook Project')
            choose_view(page, 'desk')
            page.locator('#find-book').click()
            page.locator('#find-text').fill('第二章的个人修改')
            expect(page.locator('#find-count')).to_have_text('0 条结果')
        finally:
            browser.close()
    print('PASS workbench search finds saved drafts across chapters; reading modes use published text')


def offline(binary, automation, root):
    data = root/'offline'
    create_offline_fixture(data)
    with server(root, data, binary) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'), args=['--no-sandbox'])
        context=browser.new_context(viewport={'width':420,'height':780})
        page=context.new_page()
        page.goto(origin)
        page.get_by_role('button', name='离线测试书 · 保存离线').click()
        page.get_by_text('已离线保存',exact=True).wait_for()
        assert page.request.get(origin+'/api/offline/book/private').status==404
        admin=context.request.post(origin+'/api/login',headers={'X-OBL':'1'},data={'password':'offline-regression-fixture'})
        assert admin.status==200
        assert page.request.get(origin+'/api/offline/book/private').status==404
        page.goto(origin+'/#/read/test/C001')
        d=page.locator('#content p').first; d.wait_for()
        for mode in ('pure','parallel','desk'):
            choose_view(page, mode)
            expect(page.locator('#content p').first).to_be_visible()
        choose_view(page, 'pure')
        page.locator('#reader-wrap').evaluate('(el)=>el.scrollTop=1400')
        key='reader.position.["test","V1","C001"]'
        page.wait_for_function('key => JSON.parse(localStorage.getItem(key))?.y >= 1000',arg=key)
        context.set_offline(True)
        page.reload(wait_until='domcontentloaded')
        page.locator('#content p').first.wait_for()
        page.wait_for_function("()=>document.querySelector('#reader-wrap').scrollTop>=1000")
        assert page.evaluate("(async()=>await (await fetch('/api/books')).json())()")["admin"] is False
        assert '原始译文' in page.locator('#content').inner_text()
        context.set_offline(False)
        file=data/'books/test/数据/译文/zh/V1/C001.json'
        changed=json.loads(file.read_text()); changed['C001-P001']='更新版本'; file.write_text(json.dumps(changed,ensure_ascii=False))
        assert page.evaluate("()=>OpenBookOffline.send('refresh',{id:'test'})")['saved']
        context.set_offline(True)
        page.reload(wait_until='domcontentloaded')
        page.locator('#content p').first.wait_for(); expect(page.locator('#content')).to_contain_text('更新版本')
        context.set_offline(False)
        assert context.request.put(origin+'/api/book/test',headers={'X-OBL':'1'},data={'public':False}).status==200
        assert not page.evaluate("()=>OpenBookOffline.send('refresh',{id:'test'})")['saved']
        assert not page.evaluate("()=>OpenBookOffline.send('list')")
        browser.close()
    print('PASS all 3 reader modes, save/read offline, scroll position, refresh and unpublish on Rust')

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust-bin',type=Path,required=True); args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='openbook-browser-rust-') as tmp,sync_playwright() as automation:
        root=Path(tmp); binary=args.rust_bin.resolve()
        navigation(binary,automation,root); draft_search(binary,automation,root); offline(binary,automation,root)
        revision_image_status(binary,automation,root)
        original_test('reader-preferences-browser').exercise(binary,automation,root)
        original_test('reader-eink-browser').exercise(binary,automation,root)
        original_test("reader-figures-browser").exercise(binary,automation,root)
        original_test("reader-word-browser").exercise(binary,automation,root)
        original_test("reader-ai-browser").exercise(binary,automation,root)
        original_test("reader-language-browser").exercise(binary,automation,root)
