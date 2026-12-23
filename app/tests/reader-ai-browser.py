"""Real Web reader: optional tools, independent panels, split order, settings memory."""
import os
from pathlib import Path
from playwright.sync_api import expect
from contract import server
from browser_parity import choose_view, open_advanced


def exercise(binary, automation, root):
    from browser_parity import create_book
    data=root/'ai-ui'
    create_book(data,'test','伴读测试书',long=True)
    with server(root,data,binary) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            for width in (1440,390,320):
                context=browser.new_context(viewport={'width':width,'height':800},color_scheme='dark',service_workers='block')
                page=context.new_page()
                external=[]
                errors=[]
                page.on('request',lambda req:external.append(req.url) if '/api/ai/' in req.url else None)
                page.on('pageerror',lambda error:errors.append(str(error)))
                page.goto(origin)
                expect(page.locator('#grid .card')).to_have_count(1)
                expect(page.locator('#aiToggleShelf')).to_be_hidden()
                expect(page.locator('#searchField')).to_be_hidden()
                page.locator('#advancedSearch summary').click()
                expect(page.locator('#searchField')).to_be_visible()
                page.locator('#searchField').select_option('author')
                page.locator('#search').fill('伴读')
                expect(page.locator('#grid .card')).to_have_count(0)
                page.locator('#advancedSearch summary').click()
                expect(page.locator('#grid .card')).to_have_count(1)
                page.goto(origin+'/#/read/test/C001')
                expect(page.locator('#content p').first).to_be_visible()
                assert page.locator('body').get_attribute('data-view')=='pure'
                assert not page.locator('html').evaluate('e=>e.classList.contains("dark-theme")')
                expect(page.locator('#panel')).to_be_hidden()
                expect(page.locator('#aiDrawer')).to_be_hidden()
                expect(page.locator('#aiToggleReader')).to_be_hidden()
                expect(page.locator('#auxToggle')).to_be_hidden()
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
                page.locator('#aiEnabled').check()
                page.locator('#refEnabled').check()
                page.locator('#preferences [aria-label=关闭]').click()
                if width<901:
                    expect(page.locator('#panel')).to_be_visible()
                    page.locator('#auxClose').click()
                    expect(page.locator('#panel')).to_be_hidden()
                    page.locator('#auxToggle').click()
                else:
                    choose_view(page,'desk')
                    expect(page.locator('#referencePane')).to_be_visible()
                    before=page.locator('#panel').bounding_box()
                    reader_before=page.locator('#reader-wrap').bounding_box()
                    page.locator('#aiToggleReader').click()
                expect(page.locator('#aiDrawer')).to_be_visible()
                expect(page.locator('#referencePane')).to_be_visible()
                expect(page.locator('#auxSplit')).to_be_visible()
                expect(page.locator('#ws-list .ws-row.focus')).to_be_visible()
                ai=page.locator('#aiDrawer').bounding_box()
                ref=page.locator('#referencePane').bounding_box()
                if width>900:
                    assert ai['y']+ai['height']<=ref['y']+1,(ai,ref)
                    assert abs(ai['x']-before['x'])<=1 and abs(page.locator('#reader-wrap').bounding_box()['width']-reader_before['width'])<=1
                else:
                    assert ref['y']+ref['height']<=ai['y']+1,(ai,ref)
                    expect(page.locator('#ws-list .ws-src')).to_be_visible()
                    expect(page.locator('#ws-list .ws-src')).to_contain_text('Read this paragraph')
                    before_ref=page.locator('#ws-list').inner_text()
                    page.locator('#ws-mode [data-disp=current]').click()
                    expect(page.locator('#ws-list')).to_contain_text('原始译文')
                    assert before_ref!=page.locator('#ws-list').inner_text()
                    page.locator('#ws-mode [data-disp=source]').click()
                split=page.locator('#auxSplit').bounding_box()
                page.mouse.move(split['x']+split['width']/2,split['y']+split['height']/2)
                page.mouse.down();page.mouse.move(split['x']+split['width']/2,split['y']+split['height']/2+60,steps=5);page.mouse.up()
                assert abs(page.locator('#aiDrawer').bounding_box()['height']-ai['height'])>10
                page.locator('#auxSplit').dblclick()
                expect(page.locator('#aiTools nav')).to_be_hidden()
                if os.getenv('OPENBOOK_SCREENSHOTS') and width in (1440,390):
                    dest=Path(os.environ['OPENBOOK_SCREENSHOTS']);dest.mkdir(parents=True,exist_ok=True)
                    page.screenshot(path=dest/f'web-tools-{width}.png')
                page.locator('#aiTools summary').click()
                page.locator('[data-ai-tab=settings]').click()
                page.locator('#aiApiKey').fill('synthetic-not-a-real-secret')
                page.locator('#aiSaveBtn').click()
                assert 'synthetic-not-a-real-secret' not in page.evaluate('JSON.stringify(localStorage)')
                page.locator('#aiClose').click()
                expect(page.locator('#aiDrawer')).to_be_hidden()
                expect(page.locator('#referencePane')).to_be_visible()
                if width>900:
                    page.locator('#aiToggleReader').click()
                else:
                    page.locator('#auxClose').click()
                    page.locator('#auxToggle').click()
                expect(page.locator('#aiDrawer')).to_be_visible()
                page.locator('#refClose').click()
                expect(page.locator('#referencePane')).to_be_hidden()
                expect(page.locator('#aiDrawer')).to_be_visible()
                if width<901:page.locator('#auxClose').click()
                page.locator('#size').click()
                open_advanced(page)
                page.locator('#aiEnabled').uncheck()
                page.locator('#preferences [aria-label=关闭]').click()
                expect(page.locator('#panel')).to_be_hidden()
                expect(page.locator('#aiDrawer')).to_be_hidden()
                expect(page.locator('#aiToggleReader')).to_be_hidden()
                page.locator('#size').click()
                open_advanced(page)
                page.locator('#refEnabled').check()
                page.locator('#aiEnabled').check()
                page.locator('#preferences [aria-label=关闭]').click()
                if width>900:page.locator('#aiToggleReader').click()
                else:
                    page.locator('#auxClose').click()
                    page.locator('#auxToggle').click()
                expect(page.locator('#referencePane')).to_be_visible()
                if width<901:page.locator('#auxClose').click()
                page.locator('#size').click()
                page.locator('#aiEnabled').uncheck()
                page.locator('#preferences [aria-label=关闭]').click()
                if width<901:page.locator('#auxToggle').click()
                expect(page.locator('#referencePane')).to_be_visible()
                expect(page.locator('#aiDrawer')).to_be_hidden()
                assert not external,external
                assert not errors,errors
                assert page.locator('body').evaluate('e=>e.scrollWidth<=e.clientWidth')
                context.close()
        finally: browser.close()
    print('PASS optional AI; desktop/mobile independent split and drag; advanced settings memory; no persisted key or unsolicited AI requests')
