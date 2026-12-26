# 已完成

Rust 开发版 `0.2.1-dev.18`，原生端 `0.2.1-dev.16+32`。[下载 dev.16 长期预览](https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.1-dev.16) · [待办与待验收](TODO.md)

## 阅读与工作台

- 纯读、对照、工作台共用阅读设置。工作台可改译文、复制选段或双语整段。无独立正文的分部标题淡显，保留正式章节导航。
- 深色主题覆盖原文、引文、注释、参照区、版本按钮和搜索高亮，保留原文、现译、底本的颜色区分。
- 桌面参照区可换语言和版次。第三语言栏可拖到左侧或右上，位置和尺寸分开记忆。正文、主参照和第三栏按段号跟随，划词优先，近似对齐用波浪线。回章首时参照一起归位，收起后点「参照」恢复。
- 「版本」用于打开译本；自动对照放在阅读设置里。书架、阅读模式、手动参照和墨水屏翻页等偏好可恢复。
- 工作台插图可点选、粘贴或拖入替换，支持删除和恢复。当前译文可直接导出纯译或双语 Word，保留脚注和插图。
- AI 伴读按需开启，独立开合和滚动，选区可随阅读更新，显式发送时才调用自备 API。Web 和 Android 提供墨水屏翻页，Android 支持音量键。
- Web 纯读及对照模式下有注码的脚注默认折叠，原位展开并支持注释搜索、直接链接及双语、跨章定位；无锚点及工作台保留。真实《小逻辑》十二次注码实测及三平台 CI 通过。[PR #35](https://github.com/Jangtsorngnan/openbook-project/pull/35)。

参照跟随、关开、拖动及多语划词已在 Windows 和局域网 HTTPS 的 Chromium 验证，含真实公版书和受控多语言样本。[阅读器回归与检索改动](https://github.com/Jangtsorngnan/openbook-project/commit/7ae98df)

## 书架、订阅与离线

- 公共和私人书架共用封面／列表视图，记住视图选择。书卡显示书名、作者和原译语言，其余译语按需展开。「更多」浮层不挤动书卡。
- 公共来源支持本地部署共享、官方 GitHub／Gitee、登记分仓及自定义订阅，按书读取目录、清单和正文。同名异源书独立；官方镜像保留同一书籍身份。
- 局域网站点在「更多」可一步选官方 GitHub 或 Gitee。失联时保留选择并显示可用的本站书架；已显示的回退书卡仍可打开。私人书架刷新优先读本机，私人订阅管理与公共选源分别记忆。已通过 Chromium 换源、失联恢复和私库首屏回归。
- 打开已显示的书或切章时复用书架。返回时刷新目录，按书籍 ID 恢复原来的位置。收藏直接更新星标，保留其他书卡和焦点。
- 私人书架可直读获准目录。导入和获取写入选定目录；标准 ZIP 可离线携带，校验后新增副本。目录撤权、失败更新或断网时，现有本地副本和旧改稿仍可使用。
- 本地部署可记住书库目录，Rust 提供局域网 HTTPS 共享。已用隔离目录验证读写、撤权、换目录、重新打开和冲突处理，ARM64 局域网部署已验书目、章节和插图。

[公私书架与目录 CI](https://github.com/Jangtsorngnan/openbook-project/pull/29) · [多语书架与原生构建 CI](https://github.com/Jangtsorngnan/openbook-project/pull/28)

## 搜索

- 书架可搜书目，也可在支持的站点选择「内容」，点结果跳到段落。书内可搜原文和译文，工作台也可搜个人稿。
- 公开站点可选语义检索。首次查询可启动建索引，准备期间回退关键词；正文范围排除书目概览。静态订阅支持搜书和书内检索。
- Web 收起「更多」保留本次筛选，清除条件保留关键词。开合面板不重新搜书。书内搜索框位置固定，方向键选结果，回车跳转。
- Chromium 已验证搜索回退、跳转、刷新恢复及公私书架，语义流程采用测试数据。[搜索基准](app/tests/PERFORMANCE.md) · [历史回归记录](https://github.com/Jangtsorngnan/openbook-project/blob/52fe3ac/DONE.md)

## Skill、投稿与发布

- 共用章段格式和出版工具。Skill 提供多语制批、术语、断点续作、结构校验、Word 成书、书籍包和公开稿预检。
- README 提供可复制的一句话 Agent 接入入口；Skill 改用实际公版书封面作为离线样例，统一版式而保留独立意象。
- 公共目录支持独立分仓登记、分类及停用。Git 工具可预检新书、追加译本和准备单章文字校订；站内管理员可审核和撤销单章校订。
- Rust 是现行服务端，提供 Windows、Linux x64／ARM64 构建，Flutter 提供 Android 和 iOS 构建。代码与公开书稿独立发布，各自沿用许可。

[公开目录与单章投稿 CI](https://github.com/Jangtsorngnan/openbook-project/pull/26) · [GitHub 发布记录](https://github.com/Jangtsorngnan/openbook-project/releases) · [完整历史验收记录](https://github.com/Jangtsorngnan/openbook-project/blob/7ae98df2f68b378f308885357a741960af8b8c03/DONE.md)
