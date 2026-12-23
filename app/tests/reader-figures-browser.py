"""Workbench image actions: no automatic figure focus and private editable drafts."""
import base64
import json
import os
import zipfile
from browser_parity import choose_view, open_advanced
from playwright.sync_api import expect
from contract import server, write_json, PNG, IMAGE


def exercise(binary, automation, root):
    from browser_parity import create_book
    data=root/'figures'
    create_book(data,'figures','插图测试',long=True)
    book=data/'books/figures'
    src=book/'数据/原文/C001.json'
    rows=json.loads(src.read_text())
    figure=rows.pop()
    rows.insert(3,figure)
    write_json(src,rows)
    original=src.read_bytes()
    with server(root,data,binary) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        context=browser.new_context(viewport={'width':1280,'height':800},service_workers='block',permissions=['clipboard-read','clipboard-write'])
        page=context.new_page()
        try:
            page.goto(origin+'/?mode=desk#/read/figures/C001')
            fig=page.locator('#content .blk-figure')
            ref=page.locator('#ws-list .ws-figure')
            first=page.locator('#content .blk').nth(2)
            first.click()
            # Test a tall image occupying the full viewport: scroll does not switch focus.
            fig.locator('img').evaluate("e=>{e.style.width='100%';e.style.height='600px'}")
            fig.scroll_into_view_if_needed()
            page.wait_for_timeout(800)
            assert 'focus' not in (ref.get_attribute('class') or '')
            expect(ref.locator('img')).to_have_css('width','31px')
            expect(fig.locator('.figure-actions')).to_be_hidden()
            fig.click()
            expect(ref).to_have_class('ws-row ws-figure focus')
            expect(fig.get_by_role('button',name='替换',exact=True)).to_be_visible()
            expect(fig.get_by_role('button',name='恢复原图')).to_be_hidden()
            # Native Clipboard API ingestion: write a valid PNG using the browser, then click.
            png=base64.b64encode(PNG).decode()
            page.evaluate("""async b=>{const bytes=Uint8Array.from(atob(b),c=>c.charCodeAt(0));
                await navigator.clipboard.write([new ClipboardItem({'image/png':new Blob([bytes],{type:'image/png'})})])}""",png)
            fig.get_by_role('button',name='替换',exact=True).click()
            expect(fig.locator('canvas')).to_be_visible()
            expect(ref.locator('img')).to_be_visible()
            # Replace with file picker when clipboard contains text.
            page.evaluate("()=>navigator.clipboard.writeText('only text')")
            with page.expect_file_chooser() as choose:
                fig.get_by_role('button',name='替换',exact=True).click()
            choose.value.set_files({'name':'replacement.png','mimeType':'image/png','buffer':PNG})
            expect(fig.locator('canvas')).to_be_visible()
            # If clipboard access is unavailable (e.g. local HTTP on a phone), use the picker.
            page.evaluate("()=>Object.defineProperty(navigator.clipboard,'read',{configurable:true,value:()=>Promise.reject(new Error('denied'))})")
            with page.expect_file_chooser() as choose:
                fig.get_by_role('button',name='替换',exact=True).click()
            choose.value.set_files({'name':'invalid.txt','mimeType':'text/plain','buffer':b'not an image'})
            expect(page.get_by_text('无法读取这张图片',exact=True)).to_be_visible()
            expect(fig.locator('canvas')).to_be_visible()
            # A delayed permission prompt can consume transient activation. Offer a direct file click.
            page.evaluate("()=>Object.defineProperty(navigator.userActivation,'isActive',{configurable:true,value:false})")
            fig.get_by_role('button',name='替换',exact=True).click()
            expect(fig.get_by_role('button',name='选择文件')).to_be_visible()
            with page.expect_file_chooser() as choose:
                fig.get_by_role('button',name='选择文件').click()
            choose.value.set_files({'name':'replacement.png','mimeType':'image/png','buffer':PNG})
            expect(fig.get_by_role('button',name='替换',exact=True)).to_be_visible()
            page.evaluate("()=>delete navigator.userActivation.isActive")
            # Ctrl+V is scoped to focused figure and never modifies the source.
            fig.evaluate("""(e,b)=>{const dt=new DataTransfer();dt.items.add(new File([Uint8Array.from(atob(b),c=>c.charCodeAt(0))],'paste.png',{type:'image/png'}));e.dispatchEvent(new ClipboardEvent('paste',{clipboardData:dt,bubbles:true,cancelable:true}))}""",png)
            expect(fig.locator('canvas')).to_be_visible()
            fig.get_by_role('button',name='删除此图片').click()
            expect(fig.locator('.fig-removed')).to_be_visible()
            expect(fig.locator('img')).to_be_hidden()
            expect(ref.locator('img')).to_be_visible()
            page.locator('#mode-en').click()
            expect(fig.locator('img')).to_be_visible()
            expect(fig.locator('.figure-actions')).to_be_hidden()
            page.locator('#mode-zh').click()
            expect(fig.locator('.fig-removed')).to_be_visible()
            # Persist deletion; reopen does not automatically expand the reference.
            page.reload()
            expect(fig.locator('.fig-removed')).to_be_visible()
            expect(ref.locator('img')).to_have_css('width','31px')
            # Clicking the reference thumbnail also explicitly selects the image.
            ref.click()
            expect(fig.get_by_role('button',name='恢复原图')).to_be_visible()
            # Download a private revision with an explicit deletion marker.
            with page.expect_download() as download:
                page.locator('#exportDraft').evaluate('e=>e.click()')
            payload=json.loads(download.value.path().read_text())
            assert payload['images']==[{'chapter':'C001','id':figure['id'],'original':IMAGE,'action':'delete'}],payload
            page.locator('#exportWord').evaluate('e=>e.click()')
            with page.expect_download() as word:
                page.locator('#word-translation').click()
            with zipfile.ZipFile(word.value.path()) as doc:
                assert not any(n.startswith('word/media/') for n in doc.namelist())
            # Restore original, verify the deleted marker is gone and original data intact.
            fig.click()
            fig.get_by_role('button',name='恢复原图').click()
            expect(fig.locator('.fig-removed')).to_be_hidden()
            expect(fig.locator('img')).to_be_visible()
            expect(fig.get_by_role('button',name='恢复原图')).to_be_hidden()
            page.reload()
            expect(fig.locator('img')).to_be_visible()
            expect(fig.locator('.fig-removed')).to_be_hidden()
            assert src.read_bytes()==original
            assert (book/'数据/资源'/IMAGE).read_bytes()==PNG
            choose_view(page, 'pure')
            expect(page.locator('#content .blk-figure img')).to_be_visible()
            expect(page.locator('#content .figure-actions')).to_have_count(0)
        finally:
            browser.close()
    print('PASS workbench figures: explicit focus, clipboard, file fallback, paste, private deletion, export, restore')
