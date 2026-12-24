# 交回校订

工作台点「··· → 导出修改」。同一本书、底本和个人稿里的文字和插图改动会放进同一个 JSON；只改图也可以导出。只分享获准分享的改稿，不要把私人内容放进公开议题。

维护者把 JSON 放到有同一站内书目 ID 和底本版次的部署，先在 app/ 运行：

    ./target/release/openbook-server preflight /path/to/改稿.json --data /path/to/data

Windows 也可用 `run.cmd preflight` 加相同参数；Docker 可把包复制进容器临时目录后用 `docker compose exec library openbook-server preflight`。结果按章号和段号给出旧底本、当前译文、拟改文字；冲突项保留两边，缺段、注码异常单列。旧版纯文字包也可读。插图列出核对用的原图标识、类型和大小，必须人工看图。删除图片以 `action: "delete"` 记录，只是待审核建议，不删除书库原图。BMP 和 AVIF 只能核对，若要上架，应先转换为站点支持的格式。预检只检查现有站内副本，不写入、不上架，也不自动合并。退出码 2 表示有冲突或无效条目，1 表示无法预检。

想提书、认领章节或报告某段译文问题，可用 GitHub 议题模板；提交变更时由维护者看差异。未授权公开的书稿不要提交。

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
