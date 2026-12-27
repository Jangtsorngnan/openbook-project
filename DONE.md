# 已完成

Rust 开发版 `0.2.1-dev.24`，原生端 `0.2.1-dev.16+32`。[下载 dev.16 长期预览](https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.1-dev.16) · [待办与待验收](TODO.md)

## 阅读与工作台

- 纯读、对照、工作台共用阅读设置。工作台可改译文、复制选段或对照整段。无独立正文的分部标题淡显，保留正式章节导航。
- 「复制」按下拉选定的模式操作。划选时箭头亮起，菜单用彩色细框标出「译文」「参照」「对照」。组合内容带标识，选段放最后。首次读取参照时保留剪贴板，读完即可复制完整对照。按 Esc 只收起当前菜单。
- 深色主题覆盖原文、引文、注释、参照区、版本按钮和搜索高亮，保留原文、现译、底本的颜色区分。
- 桌面参照区可换语言和版次。第三语言栏可拖到左侧或右上，位置和尺寸分开记忆。正文、主参照和第三栏按段号跟随，划词优先，近似对齐用波浪线。回章首时参照一起归位，收起后点「参照区」恢复。
- Web「版本」可独立选择译本与参照；「参照／译文」切换正文，默认参照原文，也能选择同语或异语译本。参照只读，切换不改底本、个人稿或原文导出。真实《小逻辑》三屏及同语多版、空版、跨章注、失败重试、迟到请求、AI 与续读隔离测试通过。自动对照及其他阅读偏好仍可记忆。
- Web 手机纯读划选后切换「参照／译文」保留句或段内锚点；工作台正文在上、参照在下，独立滚动、可拖动并按同段位置双向跟随，双击临时对焦。AI 开合、重回同章章首、短章、延迟参照及书源身份回归通过；320/390 移动视口和桌面 Chromium、Windows/Linux x64/ARM64 CI 全绿。[PR #43](https://github.com/Jangtsorngnan/openbook-project/pull/43) · [验收记录](https://github.com/Jangtsorngnan/openbook-project/actions/runs/52174995957)。原生端及真机手势、墨水屏仍待验收。
- 工作台插图可点选、粘贴或拖入替换，支持删除和恢复。当前译文可直接导出纯译或双语 Word，保留脚注和插图。
- 阅读设置的 AI 开关从关闭切到开启时直接进入伴读。已开启时可点同一行的「打开伴读」。设置的关闭按钮始终可见。手机和桌面都用顶栏「AI」开合。公开阅读与局域网只读页面也初始化主题和面板，并说明模型请求需要可用的本机部署。Web 和 Android 提供墨水屏翻页，Android 支持音量键。
- 清空 AI 对话、关闭 AI 或修改正在测试的连接时，已取消的请求结果不再写回。未启用 AI 的部署会在面板说明状态。
- Web 纯读及对照模式下有注码的脚注默认折叠，可原位展开，支持搜索、链接及双语、跨章定位。打开脚注链接时等待选定参照加载并展开对应版次。工作台有注码时只显示可编辑的随文脚注，保留无锚点的独立注释。[PR #35](https://github.com/Jangtsorngnan/openbook-project/pull/35)。

参照跟随、关开、拖动及多语划词已在 Windows 和局域网 HTTPS 的 Chromium 验证，含真实公版书和受控多语言样本。[阅读器回归与检索改动](https://github.com/Jangtsorngnan/openbook-project/commit/7ae98df)

## 书架、订阅与离线

- 公共和私人书架共用封面／列表视图，记住视图选择。书卡显示书名、作者和原译语言，其余译语按需展开。「更多」浮层不挤动书卡。
- 公共来源支持本地部署共享、官方 GitHub／Gitee、登记分仓及自定义订阅，按书读取目录、清单和正文。同名异源书独立；官方镜像保留同一书籍身份。
- 局域网站点在「更多」可一步选官方 GitHub 或 Gitee。失联时保留选择并显示可用的本站书架；已显示的回退书卡仍可打开。私人书架刷新优先读本机，私人订阅管理与公共选源分别记忆。已通过 Chromium 换源、失联恢复和私库首屏回归。
- 打开已显示的书或切章时复用书架。返回时刷新目录，按书籍 ID 恢复原来的位置。收藏直接更新星标，保留其他书卡和焦点。私人书架区分仅收藏未下载和副本不可用，复用获取及找回入口，不自动下载；导入、订阅后打开私书保留书架偏好和章节位置。
- 私人书架可直读获准目录。导入和获取写入选定目录；标准 ZIP 可离线携带，校验后新增副本。目录撤权、失败更新或断网时，现有本地副本和旧改稿仍可使用。 公共混合书架的本站书可正常保存离线，移除缓存不丢收藏和续读位置。
- 本地部署可记住书库目录，Rust 提供局域网 HTTPS 共享。已用隔离目录验证读写、撤权、换目录、重新打开和冲突处理，ARM64 局域网部署已验书目、章节和插图。

- 本站共享书架先独立显示，公网挂起及私人存储阻塞不拖住公共阅读；私人浏览不探公网。公私同 ID 仍按显式来源读取、下载和 ZIP 保留章序、目录失联不隐藏旧副本；新版底本冲突提示仍保留个人稿及原始基准。真实 Rust/Chromium 模拟双断网、目录移除、旧深链和丢失目录恢复，Node 21/21、三平台 CI 通过。[PR #42](https://github.com/Jangtsorngnan/openbook-project/pull/42) · [验收记录](https://github.com/Jangtsorngnan/openbook-project/actions/runs/52171064240)。实际移动设备、局域网硬件及真实断网仍待验。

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
- 站点可选开启私密单章投稿审核，访客凭回执申请、跟进、授权交稿及撤回，管理员退修保留最近一轮、按段采纳候选、重复下载准确补丁输入。申请幂等、到期清理、SQLite 索引和分页；公共书架可经 Issue 入口求书、认领与推荐分仓。阅读和私库不受影响。
- 人工后台、限权外部审核 Agent 与内置 BYOK 共用审核和版本约束；准确接收方授权、模型返回段号覆盖校验、人工选择、稿次和撤销。自然语言管理支持所选投稿的元数据查询、拟定授权、退修、结束及丢弃草稿；仅在管理员确认具体计划后执行，计划一次有效、版本冲突整批回滚。13组实际 HTTP 验收与390/1440 Chromium 完整界面流程通过，模拟模型协议/失败/隐私验证及三平台 CI 全绿。[PR #38](https://github.com/Jangtsorngnan/openbook-project/pull/38) · [构建记录](https://github.com/Jangtsorngnan/openbook-project/actions/runs/52157553396)。尚未实测真实低价模型语义质量、整书抽检和实际 Git 发布链路；[48例离线盲测草案](app/tests/review-quality/README.md)可构建评分，未调用模型。
- 管理员审核后台和工作台共用「书稿审校」：当前本站公开正式译本单章可固定种子抽检或按段范围精校，先排除缺译及超长段，显示入选、未查、失败与完成；手工预览不调用模型，自然语言只规划范围，正文每批明确确认。按版本及接收方隔离记录，重叠、并发及重启不重复调用；原批次风险标明适用范围，候选仅随报告下载，不写正式书。16组真实 HTTP、390/1440 Chromium 与 Windows／Linux x64／ARM64 CI 通过，使用合成样本与模拟模型。[PR #39](https://github.com/Jangtsorngnan/openbook-project/pull/39) · [验收记录](https://github.com/Jangtsorngnan/openbook-project/actions/runs/52164104196)。真实公版长书、真实模型语义质量、任意版次与整书审校仍待验收。
- 外部 Harness 可领取管理员选中的至多20稿元数据和有限操作授权，提出待确认计划；沿用同一任务、SQLite、管理员预览和事务执行。凭证与外部校对/投稿回执隔离，重放、过期、撤权、底本及接收方变化均复核。关闭内置 AI 时仍可使用，17组真实 HTTP、390/1440 Chromium 人机流程和三平台 CI 通过；测试服务及外部 HTTP 客户端在隔离环境。[PR #40](https://github.com/Jangtsorngnan/openbook-project/pull/40) · [验收记录](https://github.com/Jangtsorngnan/openbook-project/actions/runs/52167361146)。真实局域网设备、实际外部模型和正式 Git 发布待验。
- Rust 是现行服务端，提供 Windows、Linux x64／ARM64 构建，Flutter 提供 Android 和 iOS 构建。代码与公开书稿独立发布，各自沿用许可。

[公开目录与单章投稿 CI](https://github.com/Jangtsorngnan/openbook-project/pull/26) · [GitHub 发布记录](https://github.com/Jangtsorngnan/openbook-project/releases) · [完整历史验收记录](https://github.com/Jangtsorngnan/openbook-project/blob/7ae98df2f68b378f308885357a741960af8b8c03/DONE.md)
