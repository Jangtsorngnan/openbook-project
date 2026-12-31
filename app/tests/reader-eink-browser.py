"""Exercise actual Web e-ink 80% jumps and chapter edges on Rust."""
import os
from browser_parity import choose_view, open_advanced
from playwright.sync_api import expect
from contract import server, write_json

def exercise(binary, automation, root):
    from browser_parity import create_book
    data=root/'eink'
    create_book(data,'eink','长段阅读',long=True)
    write_json(data/'books/eink/数据/原文/C002.json',[
        {'id':'C002-LONG','kind':'paragraph','text':'This is a long paragraph. '*300}])
    write_json(data/'books/eink/数据/译文/zh/V1/C002.json',{'C002-LONG':'超长段落。'*1300})
    with server(root,data,binary) as port:
        origin=f'http://127.0.0.1:{port}'
        browser=automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'),args=['--no-sandbox'])
        try:
            page=browser.new_page(viewport={'width':1280,'height':800},service_workers='block')
            page.goto(origin)
            expect(page.locator('#einkToggleShelf')).to_have_count(0)
            page.goto(origin+'/?mode=pure#/read/eink/C002')
            expect(page.locator('#content p').first).to_contain_text('超长段落')
            page.locator('#size').click()
            open_advanced(page)
            page.locator('#einkToggleReader').click()
            expect(page.locator('#einkScrollToggle')).to_have_text('点击翻页')
            page.locator('#preferences [aria-label=关闭]').click()
            expect(page.locator('#einkBar')).to_be_visible()
            wrap=page.locator('#reader-wrap')
            def pos():return wrap.evaluate('e=>e.scrollTop')
            def height():return wrap.evaluate('e=>e.clientHeight')
            def maximum():return wrap.evaluate('e=>e.scrollHeight-e.clientHeight')
            def setpos(v):wrap.evaluate('(e,v)=>e.scrollTop=v',v)
            def close(v):assert abs(pos()-v)<=1,(pos(),v)
            def jump(x):
                b=wrap.bounding_box()
                page.mouse.click(b['x']+b['width']*x,b['y']+b['height']*0.6)

            # Start away from a virtual page boundary: never snap to a page index.
            setpos(123)
            step=round(height()*.8)
            page.keyboard.press('PageDown');close(123+step)
            page.keyboard.press('ArrowLeft');close(123)
            jump(.9);close(123+step)
            jump(.1);close(123)
            # No native scrolling in jump mode.
            b=wrap.bounding_box()
            page.mouse.move(b['x']+b['width']*.5,b['y']+b['height']*.6)
            page.mouse.wheel(0,200);page.wait_for_timeout(100)
            close(123)
            # Selection or settings must not cause a turn.
            page.evaluate("()=>{const r=document.createRange();r.selectNodeContents(document.querySelector('#content p'));getSelection().removeAllRanges();getSelection().addRange(r)}")
            page.keyboard.press('PageDown');close(123)
            page.evaluate('()=>getSelection().removeAllRanges()')
            # At last partial screen clamp; then next page moves to next chapter start.
            setpos(maximum()-100)
            jump(.9);close(maximum())
            jump(.9)
            expect(page.locator('#content p').first).to_contain_text('C003')
            page.wait_for_function("()=>document.querySelector('#reader-wrap').scrollTop===0")
            jump(.1)
            expect(page.locator('#content p').first).to_contain_text('超长段落')
            page.wait_for_function("()=>{const e=document.querySelector('#reader-wrap');return e.scrollTop>=e.scrollHeight-e.clientHeight-1}")
            # Resize and recalculate step from actual reader height.
            page.set_viewport_size({'width':390,'height':700})
            setpos(101)
            jump(.9);close(101+round(height()*.8))
            # Explicit continuous mode keeps normal scroll behavior.
            page.locator('#size').click()
            page.locator('#einkScrollToggle').click()
            expect(page.locator('#einkScrollToggle')).to_have_text('连续滚动')
            page.locator('#preferences [aria-label=关闭]').click()
            expect(page.locator('#einkBar')).to_be_hidden()
            assert wrap.evaluate("e=>getComputedStyle(e).overflowY")!='hidden'
            page.locator('#size').click()
            open_advanced(page)
            page.locator('#einkToggleReader').click()
            page.locator('#preferences [aria-label=关闭]').click()
            assert not page.evaluate("()=>document.documentElement.classList.contains('eink-mode')")
            # The last explicitly selected reading style survives re-enabling.
            page.locator('#size').click()
            open_advanced(page)
            page.locator('#einkToggleReader').click()
            expect(page.locator('#einkScrollToggle')).to_have_text('连续滚动')
            page.locator('#preferences [aria-label=关闭]').click()
            expect(page.locator('#einkBar')).to_be_hidden()
        finally: browser.close()
    print('PASS Web e-ink relative 80% jumps, selection, resize, chapter edges and continuous fallback')
