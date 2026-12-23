"""Export Word from the workbench; a cancelled request cannot affect a retry."""
import os
import zipfile
from xml.etree import ElementTree as ET

from playwright.sync_api import expect

from browser_parity import create_book
from contract import PNG, server


def exercise(binary, automation, root):
    data = root / 'word'
    create_book(data, 'doc', '导出测试', long=True)
    with server(root, data, binary) as port:
        browser = automation.chromium.launch(executable_path=os.getenv('OPENBOOK_CHROMIUM'), args=['--no-sandbox'])
        try:
            page = browser.new_page(viewport={'width': 1280, 'height': 800}, service_workers='block')
            page.goto(f'http://127.0.0.1:{port}/?mode=desk#/read/doc/C001')
            dialog = page.get_by_role('dialog', name='导出 Word')
            translated = dialog.locator('#word-translation')
            parallel = dialog.get_by_role('button', name='双语对照')
            dedication = dialog.locator('#word-dedication')

            def open_export():
                page.get_by_role('button', name='更多', exact=True).click()
                page.get_by_role('button', name='导出 Word', exact=True).click()

            # Hold the first download's module load to simulate a slow connection.
            loads, downloads = [], []
            page.route('**/word.js*', lambda route: loads.append(route))
            page.on('download', lambda file: downloads.append(file))
            page.on('dialog', lambda notice: notice.accept())
            open_export()
            with page.expect_request('**/word.js*'):
                translated.click()
            dialog.get_by_role('button', name='关闭').click()
            open_export()
            expect(parallel).to_be_enabled(timeout=2000)
            expect(dedication).to_be_checked()
            parallel.click()
            with page.expect_download() as result:
                loads.pop().continue_()
            expect(dialog).to_be_hidden()
            assert len(downloads) == 1 and result.value.suggested_filename.endswith('.docx')
            assert '双语对照' in result.value.suggested_filename
            # Validate the actual downloaded file rather than an isolated writer output.
            with zipfile.ZipFile(result.value.path()) as package:
                assert package.testzip() is None and package.read('word/media/1.png') == PNG
                doc = ET.fromstring(package.read('word/document.xml'))
                text = ''.join(doc.itertext())
                assert 'Read this paragraph' in text
                assert '献给互联网的广大朋友们' in text and 'To all our friends on the Internet.' in text
                assert all(code + ' 原始译文' in text for code in ('C001', 'C002', 'C003'))

            # A separate translation-only export must still work after the retry.
            open_export()
            dedication.uncheck()
            with page.expect_download() as result:
                translated.click()
            with zipfile.ZipFile(result.value.path()) as package:
                text = ''.join(ET.fromstring(package.read('word/document.xml')).itertext())
                assert '原始译文' in text and 'Read this paragraph' not in text
                assert '献给互联网的广大朋友们' not in text and 'To all our friends on the Internet.' not in text
            open_export()
            expect(dedication).to_be_checked()
            dialog.get_by_role('button', name='关闭').click()
        finally:
            browser.close()
    print('PASS real Word downloads: cancel/retry, both formats, chapters and image')
