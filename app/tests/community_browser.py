#!/usr/bin/env python3
"""Synthetic Chromium end-to-end guest, admin, external draft and download."""
from argparse import ArgumentParser
import json
from pathlib import Path
import tempfile
from urllib.parse import urlsplit
from playwright.sync_api import expect,sync_playwright
from community_http import (SECOND,provider_response,setup,server,trees,KEY,CHAPTER,EDITION,FIRST,BEFORE,
                            NEW,DRAFT,NOTE,EXT,EXT2,bundle,submit,task_req,assert_ok,provider,command_provider,KEY_AI,apply,mgr_claim,mgr_propose,mgr_proposal)

def isolate_unrelated_sources(page,origin):
    # Only real local site API/review requests pass through. Supply disposable
    # catalog results for the unrelated Git source (and its optional proxy).
    site=urlsplit(origin)
    def dispatch(route):
        url=urlsplit(route.request.url)
        same=(url.scheme,url.netloc)==(site.scheme,site.netloc)
        if (same and url.path=="/api/public-sources"):
            route.fulfill(status=200,json=[]);return
        if same and not url.path.startswith("/api/public-library/"):
            route.continue_();return
        if url.path.endswith("/catalog.json"):
            route.fulfill(status=200,json={"schema":1,"books":[]},headers={"Access-Control-Allow-Origin":"*"})
        else:
            route.fulfill(status=503,json={"detail":"Synthetic remote source unavailable"},
                          headers={"Access-Control-Allow-Origin":"*"})
    page.route("**/*",dispatch)

def desk(page,origin,errors):
    state=page.request.get(origin+"/api/books")
    assert state.ok and state.json().get("review_available") is True, "real /api/books lacks review_available"
    try:
        if state.json().get("admin"):
            page.get_by_role("button",name="管理后台").click()
            page.wait_for_url("**/web/admin.html")
            expect(page.locator("#shelf")).to_have_count(0)
            page.get_by_role("link",name="投稿队列").click()
        else:
            page.get_by_role("button",name="参与",exact=True).click()
            page.get_by_role("button",name="投稿",exact=True).click()
            page.get_by_text("其他方式",exact=True).click()
            page.get_by_role("button",name="申请单章校订").click()
        dlg=page.locator("#reviewDesk")
        expect(dlg).to_be_visible(timeout=10000)
        return dlg
    except Exception:
        print("Review entry diagnostic:",page.evaluate("""() => {
          const d=document.querySelector('#advancedSearch'), b=document.querySelector('#reviewButton');
          return {moreOpen:d?.open,buttonHidden:b?.hidden,buttonDisplay:b&&getComputedStyle(b).display,
            shelf:document.querySelector('#shelfName')?.textContent,notice:document.querySelector('#notice')?.textContent,
            hash:location.hash};
        }"""),"page errors:",errors,flush=True)
        raise

def e2e(binary, chromium, width):
    with tempfile.TemporaryDirectory(prefix="openbook-review-browser-") as tmp:
        data=Path(tmp)/"site";setup(data);before=trees(data)
        with provider([(200,command_provider("close",[1],"结束合成投稿")),(200,provider_response(reviewed=[FIRST,SECOND]))]) as (llm,calls):
            profile={"id":"ui-command-model","mode":"byok","label":"Synthetic browser command",
                     "endpoint":llm["base_url"]+"/chat/completions","model":llm["model"]}
            with server(data,binary,recipients=[EXT,EXT2,profile]) as c,sync_playwright() as p:
                browser=p.chromium.launch(executable_path=chromium,args=["--no-sandbox"])
                errors=[]
                guest=browser.new_page(viewport={"width":width,"height":850},service_workers="block")
                admin=browser.new_page(viewport={"width":width,"height":850},service_workers="block")
                for page in (guest,admin):
                    page.on("pageerror",lambda e:errors.append(str(e)))
                origin=f"http://127.0.0.1:{c.port}"
                for page in (guest,admin):
                    isolate_unrelated_sources(page,origin)
                # Open the submission form before the first request list returns.
                pending=[]
                guest.route("**/api/review/requests",lambda route:pending.append(route),times=1)
                guest.goto(origin)
                g=desk(guest,origin,errors)
                assert len(pending)==1
                with guest.expect_event("requestfinished",predicate=lambda r:r.url.endswith("/api/review/requests")):
                    pending[0].fulfill(response=pending[0].fetch())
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
                a=desk(admin,origin,errors)
                expect(a.get_by_text("投稿队列",exact=True)).to_be_visible(timeout=10000)
                expect(a.locator(".review-open")).to_have_count(1)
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
                # Actual admin UI selects an inline queue item and authorizes the
                # external harness; mismatched recipients cannot be co-selected.
                sub=c.ok("list")["items"][0]
                other=submit(c,EXT2["id"],text="其他接收方的投稿")
                a.get_by_role("button",name="‹ 投稿队列").click()
                pick=a.get_by_role("checkbox",name=sub["id"],exact=True)
                incompatible=a.get_by_role("checkbox",name=other["id"],exact=True)
                expect(pick).to_be_visible()
                expect(incompatible).to_be_enabled()
                pick.check()
                expect(incompatible).to_be_disabled()
                pick.uncheck()
                expect(incompatible).to_be_enabled()
                pick.check()
                instruction=a.get_by_label("校对任务",exact=True)
                expect(instruction).to_be_visible()
                instruction.fill("检查术语，只提供校对建议")
                admin.on("dialog",lambda dialog:dialog.accept())
                a.get_by_role("button",name="核对并授权").click()
                expect(a.get_by_text("外部 Agent 授权",exact=True)).to_be_visible(timeout=10000)
                job=json.loads(a.locator("textarea[readonly]").input_value())
                assert job["recipient"]["id"]==EXT["id"]
                assert job["items"]==[{"id":sub["id"],"version":sub["version"]}]
                task=next(t for t in c.ok("tasks")["tasks"] if t["task"]==job["task"])
                assert task["remaining"]==1
                a.get_by_role("button",name="返回队列").click()
                assert_ok(c.guest("claim",task_req(job,sub),token=job["token"]))
                assert_ok(c.guest("propose",task_req(job,sub,report="synthetic review",edits=[{"id":FIRST,"text":DRAFT}]),token=job["token"]))
                a.get_by_role("button",name="刷新").click()
                expect(a.get_by_text("待核对建议",exact=True)).to_be_visible()
                a.locator(".review-open").filter(has_text=sub["id"][:8]).click()
                expect(a.get_by_text("采用建议 · "+DRAFT,exact=True)).to_be_visible()
                a.get_by_label("采用建议 "+FIRST).check()
                expect(a.get_by_label(FIRST,exact=True)).to_be_checked()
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
                # Archive toggle only shows closed records; active candidate stays active.
                a.get_by_role("button",name="‹ 投稿队列").click()
                command=a.locator("#reviewCommand")
                admin.get_by_role("link",name="AI 总控").click()
                command.get_by_label("管理模型接收方").select_option(profile["id"])
                command.get_by_text("选择稿件 · 0",exact=True).click()
                command.get_by_role("checkbox",name="选择稿件 "+other["id"],exact=True).check()
                command.get_by_label("管理命令").fill("结束这一份稿件")
                command.get_by_label("管理模型 API Key").fill(KEY_AI)
                command.get_by_label("同意发送管理元数据").check()
                command.get_by_role("button",name="生成操作计划").click()
                preview=a.locator("#reviewCommandPreview")
                expect(preview.get_by_text("结束处理",exact=True)).to_be_visible(timeout=10000)
                expect(preview.get_by_text("结束合成投稿",exact=True)).to_be_visible()
                expect(preview).to_contain_text(other["id"])
                assert c.inspect(other)["status"]=="pending","UI preview committed before confirmation"
                assert len(calls)==1
                preview.get_by_role("button",name="确认并执行").click()
                result_panel=a.locator("#reviewCommandResult")
                expect(result_panel.get_by_text("已完成 · 结束处理",exact=True)).to_be_visible(timeout=10000)
                assert c.inspect(other)["status"]=="closed","UI command didn't execute real closing"
                a.get_by_role("button",name="返回队列").click()
                expect(a.locator(".review-open")).to_have_count(1)
                expect(a.locator(".review-open").filter(has_text=sub["id"][:8])).to_be_visible()
                admin.get_by_role("link",name="历史记录").click()
                expect(a.locator(".review-open")).to_have_count(1)
                expect(a.locator(".review-open").filter(has_text=other["id"][:8])).to_be_visible()
                admin.get_by_role("link",name="投稿队列").click()
                expect(a.locator(".review-open").filter(has_text=sub["id"][:8])).to_be_visible()
                # Manual preview in the same desk must not call a model.
                admin.get_by_role("link",name="书稿审校").click()
                a.get_by_label("审校接收方").select_option("")
                a.get_by_label("抽检种子").fill("fixed-synthetic")
                a.get_by_label("抽检段数").fill("2")
                a.get_by_role("button",name="预览范围").click()
                expect(a.locator("#reviewManuscriptPreview")).to_contain_text("入选 2 / 2 段")
                expect(a.locator("#reviewManuscriptCoverage")).to_contain_text("待查 2")
                expect(a.locator("#reviewManuscriptPreview")).to_contain_text("Original one")
                assert len(calls)==1,"manual manuscript preview reached provider"
                # Real workbench route and normal More menu, then choose the exact
                # first/last paragraphs through the chapter-review range controls.
                admin.goto(origin+"/?mode=desk#/read/"+KEY+"/"+CHAPTER)
                expect(admin.locator("#content .blk[data-id='"+FIRST+"']")).to_be_visible(timeout=10000)
                expect(admin.locator("#content .blk[data-id='"+SECOND+"']")).to_be_visible(timeout=10000)
                admin.locator("#more").click()
                expect(admin.locator("#reviewManuscriptChapter")).to_be_visible(timeout=10000)
                admin.locator("#reviewManuscriptChapter").click()
                a=admin.locator("#reviewDesk")
                expect(a).to_be_visible()
                expect(a.get_by_label("公开书目")).to_have_value(KEY)
                expect(a.get_by_label("所查章节")).to_have_value(CHAPTER)
                a.get_by_label("审校方式").select_option("range")
                a.get_by_label("首段").select_option(FIRST)
                a.get_by_label("末段").select_option(SECOND)
                a.get_by_label("审校接收方").select_option(profile["id"])
                a.get_by_role("button",name="预览范围").click()
                expect(a.locator("#reviewManuscriptPreview")).to_contain_text("入选 2 / 2 段")
                expect(a.locator("#reviewManuscriptCoverage")).to_contain_text("待查 2")
                assert len(calls)==1,"range preview sent manuscript before consent"
                a.get_by_label("审校 API Key").fill(KEY_AI)
                confirm=a.get_by_role("button",name="确认发送第 1 批 · 2 段",exact=True)
                expect(confirm).to_be_disabled()
                a.get_by_label("同意发送选中书稿").check()
                expect(confirm).to_be_enabled()
                confirm.click()
                expect(a.locator("#reviewManuscriptPreview")).to_contain_text("候选 · "+DRAFT,timeout=10000)
                expect(a.locator("#reviewManuscriptCoverage")).to_contain_text("模型已查 2")
                expect(a.locator("#reviewManuscriptCoverage")).to_contain_text("待查 0")
                assert len(calls)==2 and trees(data)==before
                with admin.expect_download() as report_download:
                    a.get_by_role("button",name="下载审校报告").click()
                report_bytes=Path(report_download.value.path()).read_bytes()
                assert DRAFT.encode() in report_bytes and KEY_AI.encode() not in report_bytes
                report=json.loads(report_bytes)
                assert len(report["original_batch_reports"])==1
                assert report["original_batch_reports"][0]["report_ids"]==[FIRST,SECOND]
                assert report["original_batch_reports"][0]["current_scope_ids"]==[FIRST,SECOND]
                assert a.evaluate("(el)=>el.scrollWidth<=el.clientWidth+1")
                a.get_by_role("button",name="‹ 调整范围").click()
                a.get_by_label("审校方式").select_option("range")
                a.get_by_label("首段").select_option(SECOND)
                a.get_by_label("末段").select_option(SECOND)
                a.get_by_role("button",name="预览范围").click()
                expect(a.locator("#reviewManuscriptCoverage")).to_contain_text("模型已查 1")
                expect(a.locator(".proof-report")).to_contain_text("含本次未选段落")
                with admin.expect_download() as narrowed_download:
                    a.get_by_role("button",name="下载审校报告").click()
                narrowed=json.loads(Path(narrowed_download.value.path()).read_bytes())
                assert narrowed["original_batch_reports"][0]["report_ids"]==[FIRST,SECOND]
                assert narrowed["original_batch_reports"][0]["current_scope_ids"]==[SECOND]
                assert [row["id"] for batch in narrowed["batches"] for row in batch]==[SECOND]
                assert a.get_by_role("button",name="确认发送第").count()==0 and len(calls)==2
                assert trees(data)==before,"UI and Agent changed official/private data"
                assert not errors,errors
                # No horizontal overflow in either role's modal.
                for dlg in (g,a):
                    assert dlg.evaluate("(el)=>el.scrollWidth <= el.clientWidth+1")
                browser.close()
    print("PASS community browser workflow at",width,flush=True)

def manager_e2e(binary,chromium,width):
    # Actual independent external client over HTTP; no provider enabled or mocked.
    with tempfile.TemporaryDirectory(prefix="openbook-manager-browser-") as tmp:
        data=Path(tmp)/"site";setup(data);before=trees(data)
        with server(data,binary,ai=False,recipients=[EXT,EXT2]) as c,sync_playwright() as p:
            sub=dict(apply(c),version=1)
            browser=p.chromium.launch(executable_path=chromium,args=["--no-sandbox"])
            admin=browser.new_page(viewport={"width":width,"height":850},service_workers="block")
            errors=[];admin.on("pageerror",lambda e:errors.append(str(e)))
            origin=f"http://127.0.0.1:{c.port}"
            isolate_unrelated_sources(admin,origin)
            login=admin.request.post(origin+"/api/login",headers={"X-OBL":"1","Content-Type":"application/json"},
                                     data={"password":"fictional-密码-fixture"})
            assert login.ok
            admin.goto(origin)
            a=desk(admin,origin,errors)
            command=a.locator("#reviewCommand")
            admin.get_by_role("link",name="AI 总控").click()
            command.get_by_text("选择稿件 · 0",exact=True).click()
            command.get_by_role("checkbox",name="选择稿件 "+sub["id"],exact=True).check()
            command.get_by_label("管理命令").fill("审查所列投稿，建议授权")
            command.get_by_text("外部 Agent 管理授权",exact=True).click()
            command.get_by_label("外部管理接收方").select_option(EXT["id"])
            command.get_by_label("允许 授权").check()
            command.get_by_label("外部管理有效分钟").fill("5")
            action=command.get_by_role("button",name="生成外部管理授权")
            # UI must require explicit consent to sharing management metadata.
            expect(action).to_be_disabled()
            command.get_by_label("同意外部管理元数据授权").check()
            expect(action).to_be_enabled()
            action.click()
            credential=a.get_by_label("外部管理凭证")
            expect(credential).to_be_visible(timeout=10000)
            job=json.loads(credential.input_value())
            assert job["task"] and job["token"] and job["recipient"]==EXT
            assert "authorize" in job["allowed_actions"] and not {"close","discard","publish"}&set(job["allowed_actions"])
            assert c.inspect(sub)["status"]=="requested","UI delegated before human approval"
            assert a.evaluate("(el)=>el.scrollWidth<=el.clientWidth+1")
            credential_el=credential.element_handle()
            a.get_by_role("button",name="返回队列").click()
            expect(credential).to_have_count(0,timeout=10000)
            assert credential_el.evaluate("(el)=>el.value")==""
            expect(a.get_by_text("有效授权 · 1",exact=True)).to_be_visible(timeout=10000)
            claim=mgr_claim(c,job)
            assert claim["items"]==[{"ordinal":1,"book":KEY,"edition":EDITION,"chapter":CHAPTER,"status":"requested"}]
            assert NOTE not in json.dumps(claim,ensure_ascii=False)
            plan=mgr_propose(c,job,mgr_proposal(c,job,"authorize",[1]))
            assert plan["accepted"] and plan["requires_confirmation"] and "plan" not in plan
            assert c.inspect(sub)["status"]=="requested","external proposal actually authorized"
            a.get_by_role("button",name="刷新",exact=True).click()
            live=a.get_by_text("有效授权 · 1",exact=True)
            expect(live).to_be_visible(timeout=10000)
            if not live.evaluate("(el)=>el.closest('details')?.open"):
                live.click()
            view=a.get_by_role("button",name="查看管理提案",exact=True)
            expect(view).to_be_visible()
            view.click()
            preview=a.locator("#reviewCommandPreview")
            expect(preview).to_contain_text(sub["id"])
            expect(preview).to_contain_text("授权")
            assert c.inspect(sub)["status"]=="requested","viewing proposal executed it"
            preview.get_by_role("button",name="确认并执行",exact=True).click()
            expect(a.locator("#reviewCommandResult")).to_contain_text("已完成",timeout=10000)
            assert c.inspect(sub)["status"]=="authorized","human confirmation did not execute"
            assert a.evaluate("(el)=>el.scrollWidth<=el.clientWidth+1") and not errors,errors
            assert trees(data)==before,"manager changed book files"
            browser.close()
    print("PASS external manager workflow (AI off) at",width,flush=True)

def intake_e2e(binary,chromium,width):
    with tempfile.TemporaryDirectory() as tmp,sync_playwright() as pw:
        data=Path(tmp)/"site"
        setup(data)
        before=trees(data)
        with server(data,binary) as c:
            b=pw.chromium.launch(executable_path=chromium)
            errors=[]
            p=b.new_page(viewport={"width":width,"height":850},service_workers="block")
            p.set_default_timeout(6000)
            p.on("dialog",lambda d:d.accept())
            p.on("pageerror",lambda e:errors.append(str(e)))
            url=f'http://127.0.0.1:{c.port}'
            probes=[]
            def reject_remote(route):
                address=route.request.url
                if address.startswith(url+"/") and "/api/public-" not in address:
                    return route.continue_()
                probes.append(urlsplit(address).path)
                route.abort()
            p.route("**/*",reject_remote)
            p.goto(url)
            picker=p.locator("#publicSourcePicker")
            expect(picker).to_have_value("local-shared")
            expect(picker.locator("option").first).to_have_text("本站书库")
            expect(p.locator("#grid .book-link")).to_have_count(1)
            assert not probes,probes
            github=picker.locator("option").nth(1).get_attribute("value")
            p.goto(url+"/?source="+github)
            expect(p.locator("#sourceAvailability")).to_contain_text("订阅源暂不可用")
            expect(p.locator("#grid .book-link")).to_have_count(1)
            expect(picker).to_have_value(github)
            assert probes
            p.goto(url)
            def click(t):p.get_by_role("button",name=t,exact=True).click()
            click('参与')
            click('投稿')
            g=p.locator('#reviewDesk')
            g.get_by_placeholder("书名",exact=True).fill('测试新书')
            g.get_by_placeholder('GitHub、Gitee 或 HTTP(S) 地址').fill('https://gitee.com/test/books')
            g.get_by_role('checkbox').check()
            click('匿名投稿')
            token=g.get_by_label('私密回执',exact=True).input_value()
            click('查看进度')
            expect(g).to_contain_text('待审核')
            items=c.ok('intake_list')['items']
            assert len(items)==1
            item=items[0]
            assert c.guest('intake_detail',{'id':item['id']})[0]==403
            a=b.new_page(service_workers='block')
            a.set_default_timeout(4000)
            a.on("dialog",lambda d:d.accept())
            a.context.add_cookies([{'name':c.cookie.split('=')[0],'value':c.cookie.split('=',1)[1],'url':url}])
            a.goto(url+'/web/admin.html?view=queue')
            a.locator('.review-open').first.click()
            expect(a.locator('#reviewDesk')).to_contain_text('https://gitee.com/test/books')
            a.get_by_placeholder('回复投稿人，可附处理链接').fill('已收到')
            a.get_by_role('button',name='完成处理').click()
            expect(a.locator('#reviewDesk')).to_contain_text('暂无待处理')
            g.get_by_role('button',name='刷新').click()
            expect(g).to_contain_text('已收到')

            click('关闭')
            p.goto(url+'/?mode=desk#/read/cross-runtime/C001')
            p.locator('#more').click()
            click('提交我的版本')
            g.get_by_role('checkbox').check()
            click('匿名投稿')

            expect(g.get_by_label('私密回执',exact=True)).to_be_visible(timeout=3000)
            id=c.ok('intake_list')['items'][0]['id']
            d=c.ok('intake_detail',{'id':id})['data']['payload']
            assert len(d['chapters'])==2 and d['chapters'][0]['translations'][FIRST]==BEFORE[FIRST]
            assert "Original one" not in json.dumps(d)
            click('关闭')
            p.locator('#more').click()
            click('提交我的版本')
            g.get_by_label("提交范围").select_option("some")
            g.locator(".chapter-picks input").first.check()
            g.get_by_label("确认投稿权利").check()
            click("匿名投稿")
            expect(g.get_by_label('私密回执',exact=True)).to_be_visible()
            detail=lambda i:c.ok("intake_detail",{"id":i["id"]})["data"]["payload"]
            assert any(len(detail(i)['chapters'])==1 for i in c.ok('intake_list')['items'])
            click('关闭')
            p.evaluate("d=>localStorage.setItem('obl.edits.1.'+JSON.stringify(d[0]),JSON.stringify(d[1]))",
                [[KEY,EDITION],[{"chapter":CHAPTER,"id":FIRST,"text":NEW,"previous":BEFORE[FIRST]}]])
            p.reload()
            p.locator('#more').click()
            click('提交我的版本')
            g.get_by_label("提交范围").select_option("changes")
            g.get_by_label("确认投稿权利").check()
            click("匿名投稿")
            expect(g.get_by_label('私密回执',exact=True)).to_be_visible()
            assert any(detail(i).get("changes",[{}])[0].get("text")==NEW for i in c.ok('intake_list')['items'])
            click('关闭')
            p.locator('#more').click()
            click('反馈本书')
            g.locator("textarea").fill('测试书的反馈')
            click('匿名反馈')
            expect(g.get_by_label('私密回执',exact=True)).to_be_visible()
            click('查看进度')
            click('撤回投稿')
            expect(g).to_contain_text('已撤回')
            assert trees(data)==before and not errors,errors
            assert g.evaluate("e=>e.scrollWidth<=e.clientWidth+1")
            b.close()
    print("PASS contribution inbox at",width,flush=True)

if __name__=="__main__":
    parser=ArgumentParser(description=__doc__)
    parser.add_argument("--rust-bin",type=Path,required=True)
    parser.add_argument("--chromium",default="/usr/bin/chromium")
    args=parser.parse_args()
    for width in (390,1440):
        intake_e2e(args.rust_bin.resolve(strict=True),args.chromium,width)
        e2e(args.rust_bin.resolve(strict=True),args.chromium,width)
        manager_e2e(args.rust_bin.resolve(strict=True),args.chromium,width)





