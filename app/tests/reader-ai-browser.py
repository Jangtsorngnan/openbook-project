"""Verify optional companion UX and credential handling in the real Web reader."""
import os
from playwright.sync_api import expect
from contract import server


def exercise(binary, automation, root):
    from browser_parity import create_book
    data=root/'ai-ui'
    create_book(data,'test','伴读测试书',long=True)
    with server(root,data,binary) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            for width in (1440,390,320):
                page=browser.new_page(viewport={'width':width,'height':800},color_scheme='dark',service_workers='block')
                external=[]
                page.on('request',lambda req:external.append(req.url) if '/api/ai/' in req.url else None)
                page.goto(origin)
                expect(page.locator('#grid .card')).to_have_count(1)
                expect(page.locator('#aiToggleShelf')).to_be_hidden()
                page.goto(origin+'/#/read/test/C001')
                expect(page.locator('#content p').first).to_be_visible()
                assert page.locator('body').get_attribute('data-view')=='pure'
                assert not page.locator('html').evaluate('e=>e.classList.contains("dark-theme")')
                expect(page.locator('#aiDrawer')).to_be_hidden()
                expect(page.locator('#aiToggleReader')).to_be_hidden()
                page.locator('#size').click()
                expect(page.locator('#aiEnabled')).not_to_be_checked()
                expect(page.locator('#darkThemeEnabled')).not_to_be_checked()
                page.locator('#aiEnabled').check()
                page.locator('#preferences [aria-label=关闭]').click()
                page.locator('#content p').first.evaluate("""e=>{const r=document.createRange();r.selectNodeContents(e);getSelection().removeAllRanges();getSelection().addRange(r);document.dispatchEvent(new Event('selectionchange'))}""")
                expect(page.locator('#selection-ask-ai')).to_be_visible()
                page.locator('#selection-ask-ai').click()
                expect(page.locator('#aiDrawer')).to_be_visible()
                page.locator('[data-ai-tab=settings]').click()
                page.locator('#aiApiKey').fill('synthetic-not-a-real-secret')
                page.locator('#aiSaveBtn').click()
                assert 'synthetic-not-a-real-secret' not in page.evaluate('JSON.stringify(localStorage)')
                page.locator('#aiClose').click()
                page.evaluate('getSelection().removeAllRanges()')
                if width>900:
                    page.locator('button[data-view=desk]').click()
                    expect(page.locator('#panel')).to_be_visible()
                    before=page.locator('#panel').bounding_box()
                    reader_before=page.locator('#reader-wrap').bounding_box()
                    page.locator('#aiToggleReader').click()
                    expect(page.locator('#aiDrawer')).to_be_visible()
                    drawer=page.locator('#aiDrawer').bounding_box()
                    assert abs(drawer['x']-before['x'])<=1 and abs(drawer['width']-before['width'])<=1,(drawer,before)
                    assert abs(page.locator('#reader-wrap').bounding_box()['width']-reader_before['width'])<=1
                    expect(page.locator('#panel')).to_be_hidden()
                    page.locator('#aiClose').click()
                    expect(page.locator('#panel')).to_be_visible()
                page.locator('#size').click()
                page.locator('#aiEnabled').uncheck()
                page.locator('#preferences [aria-label=关闭]').click()
                expect(page.locator('#aiDrawer')).to_be_hidden()
                expect(page.locator('#aiToggleReader')).to_be_hidden()
                assert not external,external
                assert page.locator('body').evaluate('e=>e.scrollWidth<=e.clientWidth')
                page.close()
        finally: browser.close()
    print('PASS default pure, AI/theme opt-in, reference slot unchanged, no secret on disk or unsolicited requests')
