#!/usr/bin/env python3
"""Synthetic Chromium end-to-end guest, admin, external draft and download."""
from argparse import ArgumentParser
import json
from pathlib import Path
import tempfile
from playwright.sync_api import expect,sync_playwright
from community_http import (setup,server,trees,KEY,CHAPTER,EDITION,FIRST,BEFORE,
                            NEW,DRAFT,NOTE,EXT,bundle,grant,task_req,assert_ok)

def desk(page):
    page.locator("#reviewButton").click()
    dlg=page.locator("#reviewDesk")
    expect(dlg).to_be_visible(timeout=10000)
    return dlg

def e2e(binary, chromium, width):
    with tempfile.TemporaryDirectory(prefix="openbook-review-browser-") as tmp:
        data=Path(tmp)/"site";setup(data);before=trees(data)
        with server(data,binary) as c,sync_playwright() as p:
            browser=p.chromium.launch(executable_path=chromium,args=["--no-sandbox"])
            errors=[]
            guest=browser.new_page(viewport={"width":width,"height":850},service_workers="block")
            admin=browser.new_page(viewport={"width":width,"height":850},service_workers="block")
            for page in (guest,admin):
                page.on("pageerror",lambda e:errors.append(str(e)))
            origin=f"http://127.0.0.1:{c.port}"
            guest.goto(origin)
            g=desk(guest)
            g.get_by_label("站内书目").select_option(KEY)
            g.get_by_label("章节").select_option(CHAPTER)
            g.get_by_placeholder("说明校订范围及授权依据，请勿填写私人资料").fill(NOTE)
            request_keys=[]
            def lose_first_reply(route):
                body=route.request.post_data_json
                request_keys.append(body["request_key"])
                if len(request_keys)==1:
                    reply=route.fetch();assert reply.ok
                    route.abort()
                else:route.continue_()
            guest.route("**/api/review/apply",lose_first_reply)
            g.get_by_role("button",name="申请校订").click()
            expect(g.get_by_role("status")).to_contain_text("fetch",ignore_case=True,timeout=10000)
            g.get_by_role("button",name="申请校订").click()
            expect(g.get_by_text("已申请，请保存私密回执")).to_be_visible(timeout=10000)
            assert len(request_keys)==2 and request_keys[0]==request_keys[1],"lost-response retry changed receipt key"
            guest.unroute("**/api/review/apply",lose_first_reply)
            receipt=g.get_by_label("私密回执",exact=True).input_value()
            assert receipt
            login=admin.request.post(origin+"/api/login",headers={"X-OBL":"1","Content-Type":"application/json"},
              data={"password":"fictional-密码-fixture"})
            assert login.ok
            admin.goto(origin)
            a=desk(admin)
            expect(a.get_by_text("投稿队列 · 1")).to_be_visible(timeout=10000)
            a.locator(".review-open").click()
            a.get_by_role("button",name="授权单次交稿").click()
            expect(a.get_by_text("可交稿",exact=True)).to_be_visible()
            g.get_by_role("button",name="查看进度").click()
            expect(g.get_by_text("可交稿",exact=True)).to_be_visible()
            g.get_by_label("选择单章改稿").set_input_files({"name":"revision.json","mimeType":"application/json",
              "buffer":json.dumps(bundle(),ensure_ascii=False).encode()})
            expect(g.get_by_text(NEW,exact=True)).to_be_visible()
            g.get_by_label("投稿授权").check()
            g.get_by_label("校对接收方").select_option(EXT["id"])
            g.get_by_role("button",name="私密交稿").click()
            expect(g.get_by_text("待审核",exact=True)).to_be_visible(timeout=10000)
            a.get_by_role("button",name="‹ 投稿队列").click()
            a.locator(".review-open").click()
            expect(a.get_by_text("原文 · Original one",exact=True)).to_be_visible()
            expect(a.get_by_text("投稿 · "+NEW,exact=True)).to_be_visible()
            # External Agent changes exactly one isolated candidate; UI sees it.
            sub=c.ok("list")["items"][0]
            job=assert_ok(grant(c,[sub]))
            assert_ok(c.guest("claim",task_req(job,sub),token=job["token"]))
            assert_ok(c.guest("propose",task_req(job,sub,report="synthetic review",edits=[{"id":FIRST,"text":DRAFT}]),token=job["token"]))
            a.get_by_role("button",name="‹ 投稿队列").click()
            expect(a.get_by_text("待核对建议",exact=True)).to_be_visible()
            a.locator(".review-open").click()
            expect(a.get_by_text("采用建议 · "+DRAFT,exact=True)).to_be_visible()
            a.get_by_label("采用建议 "+FIRST).check()
            expect(a.get_by_label(FIRST,exact=True)).to_be_checked()
            admin.on("dialog",lambda dialog:dialog.accept())
            with admin.expect_download() as dl:
                a.get_by_role("button",name="导出选中改稿").click()
            result=json.loads(Path(dl.value.path()).read_bytes())
            assert result["changes"]==[{"chapter":CHAPTER,"id":FIRST,"previous":BEFORE[FIRST],"text":DRAFT}],result
            expect(a.get_by_text("已导出候选稿",exact=True)).to_be_visible()
            with admin.expect_download() as redl:
                a.get_by_role("button",name="重新下载候选稿").click()
            assert json.loads(Path(redl.value.path()).read_bytes())==result,"re-export UI lost chosen payload"
            g.get_by_role("button",name="刷新").click()
            expect(g.get_by_text("已导出候选稿",exact=True)).to_be_visible()
            assert trees(data)==before,"UI and Agent changed official/private data"
            assert not errors,errors
            # No horizontal overflow in either role's modal.
            for dlg in (g,a):
                assert dlg.evaluate("(el)=>el.scrollWidth <= el.clientWidth+1")
            browser.close()
    print("PASS community browser workflow at",width,flush=True)

if __name__=="__main__":
    parser=ArgumentParser(description=__doc__)
    parser.add_argument("--rust-bin",type=Path,required=True)
    parser.add_argument("--chromium",default="/usr/bin/chromium")
    args=parser.parse_args()
    for width in (390,1440): e2e(args.rust_bin.resolve(strict=True),args.chromium,width)

