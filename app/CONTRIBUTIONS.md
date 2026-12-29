# 投稿与反馈

无需 Git 账号。书架「参与 → 投稿」交链接或书籍包，工作台「⋯ → 提交我的版本」交完整译本、指定章节或只交改动。问题用「反馈本书」，可在本站匿名反馈，也可直接去来源仓库提 Issue。保存私密回执，在「参与 → 查进度」查看回复或撤回。

后台「投稿队列」收件。链接只登记，ZIP / JSON 限 10 MiB，只检查文件类型。完整译本和选章用 `openbook-translation/1`，按章保留段号、当前译文和插图改动，不附整本原文。只交改动沿用下方改稿包。请求上限 16 MiB，收件箱上限 128 MiB 或 2000 条。结案前先下载需保留的文件，结案或撤回清除正文与附件，记录满 90 天后在下次收件时清理。结案不发布。

## 离线导出与预检

工作台点「··· → 导出修改」。同一本书、底本和个人稿里的文字和插图改动会放进同一个 JSON；只改图也可以导出。只分享获准分享的改稿，不要把私人内容放进公开议题。

维护者把 JSON 放到有同一站内书目 ID 和底本版次的部署，先在 app/ 运行：

    ./target/release/openbook-server preflight /path/to/改稿.json --data /path/to/data

Windows 也可用 `run.cmd preflight` 加相同参数；Docker 可把包复制进容器临时目录后用 `docker compose exec library openbook-server preflight`。结果按章号和段号给出旧底本、当前译文、拟改文字；冲突项保留两边，缺段、注码异常单列。旧版纯文字包也可读。插图列出核对用的原图标识、类型和大小，必须人工看图。删除图片以 `action: "delete"` 记录，只是待审核建议，不删除书库原图。BMP 和 AVIF 只能核对，若要上架，应先转换为站点支持的格式。预检只检查现有站内副本，不写入、不上架，也不自动合并。退出码 2 表示有冲突或无效条目，1 表示无法预检。

想提书、认领章节或报告某段译文问题，可用 GitHub 议题模板；提交变更时由维护者看差异。未授权公开的书稿不要提交。

## 站内投稿审核（默认关闭）

部署者在独立站点设置管理员密码后，以同一专用数据目录启用 `OBL_ENABLE_REVIEW=1`，例如从 `app/` 启动：

~~~sh
OBL_DATA=/path/to/site-data ./target/release/openbook-server password
OBL_DATA=/path/to/site-data OBL_ENABLE_REVIEW=1 ./target/release/openbook-server serve --site-only
~~~

不与本机私人书库、直读或局域网只读共享混用。数据目录不能位于 Web 静态目录内；保护 `review.sqlite3` 及其备份，绝不提交 Git。对外试用须使用可信 HTTPS 反向代理，限制匿名请求及请求体，不记录凭证或投稿正文。审核关闭不影响阅读与原有 Git 投稿。

1. 访客点书架右上角「参与 → 投稿 → 其他方式 → 申请单章校订」，选本站已上架书目、版次和章节，说明校订范围；保存唯一私密回执。获准后上传工作台导出的改稿 JSON（单章 1–50 段纯文字，网页限 500 KiB），核对分享权利。未授权申请三天过期，单次交稿授权一天有效；每书号/版次/章最多 20 份未交稿申请、全站最多 500 份未结束投稿，这些限制不替代公网防滥用措施。
2. 登录后点右上角「管理后台」进入独立页面；查看投稿、原文和底本，授权、退修、结束或选段导出候选稿。退修保留最近一轮投稿，重新授权及交稿；撤回或结束清除暂存稿，不能召回已导出副本。已导出候选稿可重新下载，底本变化时重新核对。审核与导出不修改原书或正式书库，不代表已经发布。
3. 如需正式发布，使用下文 `prepare_revision_pr.py` 生成 Git 补丁；核对确切 Git 书号、版本、HEAD、清单摘要、投稿状态与权利，再提交人工 PR。发布状态不与 Git 自动联动，重复导出不等于允许重复发布。

### 委托校对（可选）

默认仅人工审核。部署者可通过 `OBL_REVIEW_RECIPIENTS` 注册明确可信的接收方（JSON 数组，最多 20 个，勿填密钥），例如：

~~~json
[
  {"id":"editor-harness","label":"编辑部审核工具","mode":"external"},
  {"id":"editor-model","label":"编辑部模型","mode":"byok","endpoint":"https://llm.example.org/v1/chat/completions","model":"review-model"}
]
~~~

`byok` 另需启用 `OBL_ENABLE_AI=1`，遵循[AI 伴读部署边界](README.md#可选-ai-伴读默认关闭)。投稿人交稿时可选择具体接收方或保持仅人工审核；未明确同意、不匹配或撤销的接收方不获得稿件。注册名称、接口与模型变化须再次授权。外部 Agent 取得稿件后，本站不能控制其后续传输。

管理员在当前投稿队列直接勾选同一授权接收方的 1–20 稿，填写自然语言要求，一次确认；默认 15 分钟，稿次按所选数量确定，授权时限可展开调整。历史记录另行分页查看。外部工具领取限权任务，只写建议；内置模型使用已获准的接口、模型及当次输入的 API Key，不提供任意工具调用。领取稿件消耗一个稿次；内置模型每稿最多请求一次、输出上限 2048 tokens，失败需重新授权，稿次不是金额或总 token 上限，费用以供应商实际计费为准。建议可在审核详情逐段采纳或丢弃，撤销凭证停止后续领取和提交；不保证追回已交给接收方的内容。

### AI 管理（可选）

管理员可在审核队列展开「AI 管理」，明确勾选最多 20 份当前投稿，选择已登记模型并输入当次密钥、指令；同意仅将所选公开书目、版次、章节、处理状态等必要管理元数据交给该模型。书稿正文、投稿说明、回执、内部 ID 和密钥不进入模型对话。模型只产生有限操作方案，查看、标记及草拟建议不写入；授权、退修、结束和丢弃建议需预览准确对象与后果，再确认一次。方案 15 分钟内有效且只能成功执行一次；执行复核每稿版本，授权/退修另核对底本；任一项冲突则整批回滚。关闭 AI 后手工管理仍完整，暂不含自动发布、跨章抽检或外部 Agent 的高权限管理。外部管理参谋可单独授权，不要求启用内置 AI。

### 外部管理参谋

在审核队列的「AI 管理 → 外部 Agent 管理授权」选稿、接收方、动作和期限，填写指令并确认。凭证仅显示一次，通过安全方式交给该 Agent。它只能领取管理元数据并提出计划；回到「有效授权」查看提案，管理员确认后才执行授权/退修。撤销或过期使尚未执行的计划失效。完整站点无需内置 AI 或互联网，客户端能访问站点即可；只读共享模式仍不开放后台。

### 书稿审校

管理员在审核队列点「书稿审校」，或在本站公开书的工作台点「更多 → 本章审校」。选择当前正式译本的章节、抽检数量与种子，或精校首末段。先预览真实范围与排除项；人工查看不调用模型，使用 BYOK 时每批明确确认接收方。自然语言规划是可选项，仅发送所选章节的管理元数据与指令，不粘贴私稿。未完成和原批次报告会明确标识，下载审校报告不修改正式书稿，也不等于校订投稿 JSON。目前不支持任意译本、跨章及整书审校。

### HTTP 接入

均为 `POST /api/review/{action}`，JSON 请求，带 `Content-Type: application/json` 和 `X-OBL: 1`。同源管理员会话执行管理操作；投稿回执与任务凭证独立，用 `Authorization: Bearer <凭证>`，不得写入 URL、公开仓、日志或聊天记录。未授权操作拒绝；版本冲突时重新读取，不猜段号，不自动重试发布。

- 访客：`apply` 提交 `book, edition, chapter, note`；保存返回的 `id, receipt`。默认由服务端生成回执；仅需支持丢失响应重试的客户端可附加 `request_key`（密码学安全随机 32 字节编码为 64 位小写十六进制，它本身就是私密回执，相同请求才能重试）。`status` 返回当前版本；`upload` 带 `version, bundle, rights: true, recipient`（仅人工为 `null`，其他必须为 `status` 返回的精确接收方对象）；`withdraw` 带当前 `version`。
- 管理员：`list`（默认当前投稿、`history:true` 查看历史，支持 `offset`、`limit`，每页最多 50 条）、`inspect`（`id`）、`authorize`、`return`（含 `feedback`）、`discard`、`prepare`（`selected` 段号、`use_draft` 采用建议段号、`confirm: true`）、`reexport`、`close`（含 `feedback`）；有写入或重新导出时提供当前 `id, version`。`grant` 接受 `items:[{id,version}], instruction, mode, recipient`（已登记 ID）、`minutes, budget, confirm:true`；`tasks` 查看任务，`revoke` 带 `task` 撤销。`byok` 的 `run` 带 `task, id, llm:{base_url,model,api_key}`，服务端仅认可授权接收方。
- 管理命令：管理员 `command_profiles` 查看可用 BYOK；`command_plan` 接受 `items:[{id,version}], recipient`（完整登记对象）、`instruction, consent:true, llm:{base_url,model,api_key}`，只返回查询结果或待确认方案。仅在真实管理员确认准确预览后以 `command_execute` 提供 `plan,digest,confirm:true`；旧方案不自动重试。
- 公开书稿：管理员 `proof_index` 提供 `book, edition, chapter`，返回版本摘要、文字段 `text_ids` 与合格段 `eligible_ids`。`proof_plan` 再提供 `mode:sample, seed, count` 或 `mode:range, first, last`，及完整已登记 `recipient`（人工预览为 `null`）；返回实际范围、摘要和分批状态。`command_plan` 可用 `proof_scope:{book,edition,chapter}` 替代投稿 `items`，只生成同样的预览，不自动提交正文。明确确认后 `proof_run` 提供原计划字段、`digest, ids, batch, confirm:true, llm:{base_url,model,api_key}`。失败或不确定状态不自动重试，正式书保持只读。
- 外部管理：管理员 `manager_grant` 提供 `items:[{id,version}], instruction, recipient`（完整登记 external 对象）、`allowed_actions, minutes`（不超过15）、`confirm:true`；外部 Bearer 凭证调用 `manager_claim`（`task`）获取有序管理元数据，`manager_propose`（`task, intent:{action,items,feedback?}`；items 是领取序号）提出计划。允许查询、查看、标记、拟稿、授权和退修，以实际授权集合为准。管理员 `manager_preview`（`task`）查看提案，并使用原 `command_execute` 确认；外部凭证不能执行、访问正文或发布。
- 外部 Agent：管理者授权后私下提供返回的任务 ID、凭证与授权投稿 ID；Agent 使用任务 Bearer 调 `claim`，仅读本稿审核上下文，再用 `propose` 保存报告与改稿候选。不得领取其他稿件或代替管理员决定发布。

外部工具的两个请求体示意（ID 用实际授权响应值替换，凭证仅置于安全传输头中）：

~~~text
POST /api/review/claim
{"task":"<任务 ID>","id":"<投稿 ID>"}

POST /api/review/propose
{"task":"<任务 ID>","id":"<投稿 ID>","report":"建议与依据","edits":[{"id":"<已领取段号>","text":"建议译文"}]}
~~~

只提供所授稿件的改动、对应底本及原文。外部建议仍须符合预检，不能自行审批、写正式稿或发布。当前模型审核不含整书/跨章/图片包、自动 PR、自动发布或实测模型质量与金额控制；Git 与人工流程独立可用。

## 合入本站文字

管理员在对应章的工作台点「··· → 核对改稿」，选择导出的 JSON。对照旧底本、当前站内译文和拟改内容，勾选需要合入的段落；冲突项不能直接合入。一次只提交本章勾选的文字，原文、未选段和图不变。合入后可在同一浏览器重新打开该入口撤销，撤销前会核对本章其后有没有新修改。站内数据卷需随站保留。插图改动与跨章批量合入仍需人工处理。

## 不经过官网，向 Git 书库投稿

已有完整书稿时，使用主程序源码附带的 Skill 工具，以目标书库已提交的 `catalog.json` 为基准生成补丁；需要 Git 和 Python 3.10+，无需 OpenBook 账号或联网。请先准备供公开的 `RIGHTS.md`，逐项写明原文、译文和图片的来源与授权；AI 辅助译稿注明状态。工具不会核实权利，也不直接上传。

~~~sh
python -B "Skill/脚本/prepare_book_pr.py" "/path/to/书稿" --edition V1 --id my-book --repo "/path/to/书库fork" --rights "/path/to/RIGHTS.md" --patch "/path/to/投稿.patch"
cd "/path/to/书库fork"
git switch -c submit-my-book
git rev-parse HEAD # 与生成补丁时输出的完整提交一致，否则重新生成
git apply --stat "/path/to/投稿.patch"
git apply --check "/path/to/投稿.patch"
git -c core.autocrlf=false apply --index "/path/to/投稿.patch"
git diff --cached
~~~

应用前必须核对 `git rev-parse HEAD` 与工具输出的完整提交一致；不同则重新生成补丁。逐项确认仅含准备公开的书目、原文、所选译本、图片和授权说明，再自行 commit 并推送**自己的投稿分支**，向目标书库提 PR；维护者审核合入后才进入该库。自建分库可按同一格式独立发布。目录有冲突时同步后重新生成，不要强推。新书模式只新增一本书，不覆盖同 ID 或已有目录。给已有书追加同语或其他语言的完整新译本时，沿用已登记书目 ID，改用未占用的版次并传入 `--append-edition`；只添加对应原文的完整译文、独立快照和该版授权说明，保留旧版、原文、现有默认译本及其他元数据，更新单书清单和总目录。段落校订仍走上面的改稿流程。若新建自有书库，先提交初始 `catalog.json`：`{"schema":1,"books":[]}`。


## Git 书库单章文字校订

先确认改稿包可公开分享；包内 `book.id`、`edition` 必须对应确切书号、译本。公共书库下载后的读者改稿包使用派生编号：额外指定 `--source-catalog-url` 为该来源的确切 canonical HTTPS catalog.json 地址（不是中转镜像），自动严格校验派生编号；其他站内编号需人工核对后仅在审核副本中写明 Git 书号。不猜测映射、不发送私人改稿。核对底本的完整 `git rev-parse HEAD` 和该目录条目的 `locator.sha256`，再生成投稿补丁：

```sh
python -B "Skill/脚本/prepare_revision_pr.py" /path/to/审核改稿.json --repo /path/to/书库fork --id my-book --edition V1 --chapter C001 --base-head 完整提交SHA --base-manifest 清单SHA256 --confirm-public-rights --patch /path/to/校订.patch
```

一次只改本章已有的非空文字段落；旧译必须逐字相等，注码必须与原文一致，未经确认的图片或跨章改动、清空译文、影响其他版次回退均会拒绝。补丁只更新本章译文及单书清单、总目录校验；仍按上节人工核对 HEAD、`git apply --check`、`git apply --index`、审核和投稿，不自动上架。

## OpenBook Harness

管理员在 AI 总控选择稿件，填写指令，展开「外部 Agent 管理授权」，限定接收方、动作和有效期。只将该任务凭证交给指定工具。不要传管理员密码、API Key 或将回执放进 Git。

外部工具需要 Node.js 18 或更新版。将凭证 JSON 通过标准输入传入，站点地址由操作者独立指定。下面用示意域名，替换为实际站点。

~~~sh
node tools/openbook-harness.mjs https://books.example.org claim
node tools/openbook-harness.mjs https://books.example.org propose plan.json
~~~

两次都需传入同一凭证。领取后根据返回的指令和稿件序号生成计划。例如已获准建议授权第一稿时，plan.json 为 `{"action":"authorize","items":[1]}`。管理员在有效授权中查看提案并确认。凭证过期或撤销后不可继续使用。
