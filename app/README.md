# OpenBook Project · 开放书库

双击启动即可读内置示例；也可读取本机书库，或将标准章节 JSON 导入独立站点。游客免登录阅读上架书籍，首次默认纯读，管理员用一个密码管理上下架、按段修改译文。程序自带原创短文《山谷来信》。本机导入的书、密码和编辑记录保存在 data 目录，不随发布包传播。 本机阅读、整理与校订不依赖官网；官网可随时按主仓代码和独立书库重新部署，程序与数据分别管理。

## Windows 快速使用

按 [安装说明](RELEASE.md) 下载 Windows 程序包，解压后双击「启动.bat」。若从源码拉取，安装 Rust stable 后启动器会增量构建发布版。打开 http://127.0.0.1:8787/ 即可阅读。

要读自己的书库，从程序根目录运行 `app\run.cmd serve --library-dir "完整书库路径"`，或设置 `OBL_LIBRARY_DIR`。也可在「公共」书架从默认 GitHub 公版书库按需下载。

未指定路径时，本机启动会优先识别相邻的 `openbook-library` 或 `书库`，然后才找公版示例。对外监听时不会自动加载本机工作区。书名下切换译本，工作台设置中可选底本；个人修改保存在当前浏览器。「站内」列出已导入的副本。

### 管理站内副本（仅部署者需要）

1. 双击 `app/设置管理员.bat`，两次输入同一密码，至少 12 个字符。输入时屏幕不回显。重设后旧登录失效。
2. 在书架点「登录」。无需注册。未设密码时只能保留个人改稿，无法更新站内译本。
3. 双击 `app/导入书籍.bat`，给出书目录、译本、正标题和作者。导入的副本默认下架。上架后所有能访问站点的人都可以读取该书原文、所选译本及相关图片。

### 工作台校订

1. 「工作台」可直接改现译。点「复制」，可选「复制选文」「复制双语整段」等方式。桌面右侧参照区可切换现译、原文或底本。个人改稿保存在当前浏览器。「···」可[导出文字与替换图](CONTRIBUTIONS.md)，管理员确认「更新站内译文」后写入站内副本。
2. 工作台不会自动展开原图；点现译的插图才会在参照区查看。编辑时点「替换」优先读剪贴板，没有图片时选文件；也能直接粘贴、拖入、删除此图片或恢复原图。改动只保存在当前浏览器的个人稿里。

### 公网网页直读（只读）

「公共」是统一书架，默认官方目录；官网存在时优先经站点的官方公版目录接口获取，失败或未部署时尝试官方 GitHub，再失败保留已有公版目录缓存。维护者可登记社区源，自定义订阅归私人。读者按章直读或按需获取单书，保留管理员的上架、校订功能；旧 `/public-read` 入口仍可访问。浏览器必须能访问所选来源，书目可按标题、作者和语言筛选；正文 SVG 插图与跨会话离线、真实公网兼容仍需验证。

## 从仓库部署

在主程序根目录构建：

~~~sh
cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features
cd app
./target/release/openbook-server password
./target/release/openbook-server serve --site-only
~~~

已有管理员密码时不需要重设。Docker Compose、Linux systemd 与低功耗 ARM 设备见 [部署说明](../deploy/README.md)。`--site-only` 和容器模式不加载旁边的本机工作稿，也不与 `OBL_BOOKS_DIR` 直读混用。默认监听回环地址；部署外网时用同源 HTTPS 反向代理。相同数据目录只运行一个服务进程。会话有效期 12 小时，重启后需重新登录。

先用原创示例验收：匿名浏览能读已上架章节，不能打开未上架章节、封面和插图的直连地址，也不能修改站内译文。管理员在书架确认所选书及版次后才上架。公开前确认有权发布所选原文、译文和图片。

备份前停服务，完整备份 `data`（容器中为 `/opt/obl/data`，不要用 `docker compose down -v` 删除数据卷）。恢复到新数据目录或新卷，先核对书架、章节和最近改稿，再接回 HTTPS 入口。GitHub Pages 可另做只读演示，不能运行管理员编辑服务。

## 批量导入与上架

清单用 UTF-8 JSON。每行一个书目和版次；`book_id` 是书目固定编号，目录可更名或搬迁，不用随之改编号。路径相对于清单文件，可选填预期章节；如果原文和译文都少了同一章，预期章节清单可以查出。也可填写 `title`、`author` 和 `start` 覆盖书稿默认值。

~~~json
[
  {"book_id":"example","path":"./demo","edition":"V1","chapters":["C001"]}
]
~~~

~~~sh
./target/release/openbook-server batch --manifest books.json
./target/release/openbook-server batch --manifest books.json --apply
~~~

第一条只预检并输出结果，不写入站内书库。第二条把通过的书导入为未上架副本；仍需管理员逐本选定书和版次上架。单本失败不阻断其他书，退出码为 2 表示批内有失败；把失败项单独留在清单里即可重试。同一书目与版次、相同内容重复导入会跳过；内容变了则保留站内原有记录，另建版次再导入。清单和报告可能含未发布书稿信息，只供本地使用。


## 书架搜索与标签

在「搜书」里输入书名、作者、主题或来源，多个词用空格分隔。书架会匹配常用近义词。站内启用向量索引后，还会补充语义搜索结果。公开主题和来源分别取自 `数据/项目.json` 的 `public_tags` 和 `public_source`。

想参与公共校订，可 fork [公共公版书库](https://github.com/Jangtsorngnan/openbook-public-library)，按统一格式维护有权分享的书稿。发回上游须提交 PR 并审核原文、译文及素材权利。

## 书库来源与本机副本

从仓库根目录可运行 `python -B "Skill/脚本/pack_book.py" "<书目录>" --out "<新文件.zip>"` 离线打包全部版次；`python -B "Skill/脚本/unpack_book.py" "<新文件.zip>" --root "<已有私人书库目录>"` 校验后新增本机书，或将包直接从 App 私人书架设置导入。原书格式不变，不上传、不覆盖，也不是整机备份。

本机从「公共」书架找书，默认浏览官方目录。可按书名、作者、标签或来源搜索，在搜索旁的「更多」筛选语言、切换封面或列表、选择来源和刷新目录。两边书架共用显示偏好。点「获取」将选中的书和所含译本保存到私人书架，之后从任一书架点书就能读本机副本。外网断开也能在运行中的本机阅读器读书、校订和导出。

「私人」书架汇集本机书、下载副本和收藏。星标可保留书目，取消星标不会删除书。旧收藏仍用原书籍 ID，移除下载副本后暂不可读，重新获取同来源同 ID 的书即可续读。

在私人书架的「导入与订阅」可添加公开 HTTPS 原始 `catalog.json` 地址，也可直接输入使用 `main` 的 GitHub 或 Gitee 仓库地址。其他分支、固定提交及兼容平台请提供直达目录的地址。自行添加的来源显示为「自定义」。维护者可在本机数据目录创建 `library-sources.json` 登记审核过的来源，例如：

~~~json
[
  {"kind":"community","name":"社区公版书库","url":"https://books.example.org/catalog.json"}
]
~~~

维护者配置支持 `official` 与 `community`。客户端共用[公开书库格式](FORMAT.md#公开书库目录和清单)。HTTPS 目录及书稿请求使用同一来源，地址不接受凭据、查询参数或重定向。刷新目录会标记有新副本的书，完整校验后才切换。通过哈希复用未更改的文件，失败可直接重试。

私人书架的「导入与订阅」可添加或取消订阅，查看和移除已获取的书。本机阅读器识别配置好的书库目录；公网浏览器需主动选取目录、文件或 ZIP，再在浏览器本地保存，不上传、不读取站点服务器的私人书。取消订阅不会删除已获取的副本。默认官方 GitHub 书库保留；原生 App 可填写信任的官网公版目录 HTTPS 地址，失败自动回退 GitHub。收藏、进度和个人改稿留在各自设备或浏览器。

## 离线阅读

在 HTTPS 站内书架，点已上架书籍旁的「保存离线」。同一浏览器断网时仍可打开已保存的书，回到上次的位置。重新联网并打开该书时会检查更新，未完整下载的新版本不会替换旧版。离线时不能修改站内译文，不保存未上架书籍或管理员资料；清空浏览器站点数据也会清除离线副本。

## 本地部署与局域网访问

主程序与书库分开存放。公开直读部署仅使用独立的公共公版书库目录及独立数据目录，绝不将个人工作区作为公开挂载源。Linux ARM、局域网监听、Docker 数据卷升级与恢复见 [部署说明](../deploy/README.md)。不要移动或删除 `app/data`。

书稿变更用 Git 管理，浏览器里的个人修改仍需导出。[书籍格式](FORMAT.md) · [Skill](../Skill/SKILL.md)

## 开发验证

在仓库根目录检查 Rust 和共享读者界面（测试脚本是开发工具，安装包不需要它们）：

~~~sh
cargo test --manifest-path app/Cargo.toml --locked --no-default-features
cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features
python app/tests/startup.py --rust-bin app/target/release/openbook-server
python app/tests/contract.py --rust-bin app/target/release/openbook-server --direct --auth-offline
python app/tests/transaction_parity.py --rust-bin app/target/release/openbook-server
node --test app/tests/*.test.cjs
~~~

安装 Playwright 与 Chromium 后可运行 `app/tests/browser_parity.py` 和 `app/tests/offline-browser.py`，测试合成数据，不使用真实书稿。性能验证见 `tools/benchmark_reader.py`。


## 外部 Agent 接入

已有 Agent 可以直接读取本地标准书稿 JSON，或调用用户已授权访问的运行中 OpenBook 服务。默认本地地址 `http://127.0.0.1:8787`，不需要内置 AI 的 API Key。按以下顺序查询；以书架与书目接口实际返回的书目 ID、章节 ID 与版次为准，不虚构段号。

| 只读 HTTP（GET） | 用途 |
| --- | --- |
| `/api/books` | 获取当前权限可见书目 |
| `/api/book/{key}?edition=V1` | 获取书目及章节目录 |
| `/api/book/{key}/chapter/{cid}?edition=V1` | 读取该版原文、译文和段号；响应头含 `x-chapter-revision` |
| `/api/search?q=关键词&mode=exact` | 精确检索 |

将 `{key}`、`{cid}` 替换为实际书目 ID 和章节 ID，用实际版次替换示例 `V1`；路径和查询内容按 URL 编码。语义搜索是可选能力，先查看 `/api/search/status`，仅处理公开站内书籍。个人改稿须先由用户导出，不会通过只读接口任意读取浏览器里的私人稿。

书稿按 [Skill](../Skill/SKILL.md) 生成或校订。CLI 的 `import`、`batch` 默认只预检，`preflight` 检查改稿包；先运行对应命令的 `--help` 确认参数。明确获准时才使用 `--apply` 写入未公开副本；公开、修改原稿、向 GitHub 投稿均须另有明确授权。详见 [校订提交](CONTRIBUTIONS.md)。外部 Agent 使用自己的模型，不需调用 OpenBook 内置 AI 接口。

## 可选 AI 伴读（默认关闭）

默认阅读界面与服务端均不启用 AI。仅在受信任的个人／小范围部署中，启动服务前设置 `OBL_ENABLE_AI=1`，再在阅读器「全局阅读设置」启用 AI 伴读。服务不提供模型额度。在「AI 设置」填写自备 API 的地址、模型和密钥，并按需勾选选中文字、所在整段（当前语言）、对应参照段（另一语言）；默认全部勾选，普通偏好持久化，API Key 仅保留在当前页面内存，刷新需重新填写。打开 AI 后正文选区自动跟随，关闭时可点「问 AI」打开；只有确认发送后才请求模型。勾选针对自动附带正文，AI 仍可能按需查询额外双语书文及已配置搜索服务；问题、会话、选文、检索结果和附件都可能发往自备服务。附件在本部署服务中解析，勿上传敏感或不可信文件。

不要把此实验性 AI 接口直接开放到公网，尤其不要开放文档解析接口。公网部署请保持默认关闭，待独立资源隔离与认证完成后再启用。默认拒绝 HTTP、私网目标与重定向。仅在受信任部署中如需本机模型，可单独设置 `OBL_ALLOW_LOCAL_LLM=1`；此模式只允许管理员；确认不经反向代理、不开放给他人的独立本机部署，可以再设置 `OBL_AI_LOCAL_ONLY=1`，且服务仅绑定 loopback 地址时才允许无转发头的本机直连。文档解析、生成同样需要管理员或显式独立本机部署。接口按实际对端地址限流，并限制并发任务。
