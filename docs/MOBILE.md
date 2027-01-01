# 移动端与 Web 主线

Web 是功能与交互的唯一基准。Android、iOS 优先复用随应用打包的 Web 前端与 Rust 核心；原生只负责系统接口、生命周期和设备权限。官网是可选远端，不是阅读运行前提。旧 Flutter 阅读器在新方案通过双端真机验收前保留。

## 验收账本（基准 d864e9a）

状态是当前审计结论，不是实现完成声明。Web 已验收的能力见 [DONE](../DONE.md)；未完成的通用功能仍见 [TODO](../TODO.md)，不重复列为移动端已完成。

| 领域 | 现有原生能力 | 必须同步 / 验收（Web 回归基准） |
| --- | --- | --- |
| 书架与来源 | 私人本地书库、ZIP 校验、官方/自定义 catalog、离线副本、封面/列表、语言 | 同页公私、来源记忆/本站优先/GitHub/Gitee 回退、跨源同 ID、收藏与下载分开、返回位置、私人多级分组、真正外部目录授权/撤权、单书直接读及多译本获取；`shelf-unified-browser.py`、`shelf-transport-browser.py`、`public-source-browser.py`、`local-source-shelf-browser.py`、`browser-library-local.py`、`offline-browser.py` |
| 阅读、版次与定位 | 原生纯译/原文/双语、单段参照、续读、字号/主题、EInk、草稿保护 | 独立参照与编辑译本、同语异版、缺译不跨语、直线/波浪标记、跨句选取、短章、划选后恢复跟随、双击、上下/左右、工作台双 pane 双向段内比例、回章首、AI 开合、拖动与焦点记忆、复制模式、原文/译文/底本及引文样式；`reference-switch-browser.py`、`reference-adversarial-browser.py`、`reader-navigation-browser.py`、`reader-preferences-browser.py`、`reader-language-browser.py`、`reader-eink-browser.py` |
| 脚注、插图、校订与成书 | 标准块、可编辑文本草稿、导出校订包、基础图片 | 跨章注码、默认折叠/孤儿注/双语与工作台、SVG、点选粘贴替换/删/恢复、纯译/双语 Word 插图脚注、个人稿冲突与保留；`reader-notes-browser.py`、`reader-figures-browser.py`、`reader-word-browser.py`、`word.test.cjs` |
| 搜索 | 私人关键词、标签、远程语义入口 | 公共内容/语言筛选、索引准备关键词回退、结果身份绑定、迟到响应防护、跳转准确；`shelf-search-browser.py`。远程同名结果不允许绑定错误的私人书。语言语义筛选待共用服务支持 |
| AI | BYOK、上下文勾选、选区跟随、深度研究、附件与报告 | 实际参照/译文版次及选区上下文、打开不发送、显式预览确认、附件快照、关闭/取消后拒绝迟到响应、API 密钥仅会话；`reader-ai-browser.py` |
| 文库导入、社区 | 本机标准 ZIP、个人校订包 | 六文库/TXT、同站子页/章序/限额和 Agent 清洗提示；可选官方站点求书、认领、投稿、回执、登录与审核入口。后台、Harness 仍在实际部署站点，手机不额外开公网管理服务；`text-import-browser.py`、`community_browser.py`、`community_http.py` |

## 已验证的实验进度（2027-01-01）

- [隔离分支 CI](https://github.com/Jangtsorngnan/openbook-project/actions/runs/53049406248)：Rust 本地 IPC（模拟远端目录）、共享 Web 浏览器交互（模拟原生桥）、Flutter 自动回归、iOS arm64 无签名 IPA、Android arm64-v8a/x86_64 APK 均通过。实验支持 HTTPS Git 目录来源、私人副本和离线重开；这不是手机实机证明。
- [无 Flutter 原生预览 CI](https://github.com/Jangtsorngnan/openbook-project/actions/runs/53141355566)（`9b81644`）：五项成功，直接系统 WebView + Rust + 同一 Web。Android x86_64 模拟器真实订阅公版目录、下载书籍、关闭进程、飞行模式重启、可见章节和 Web 存储通过；iOS ARM64 Simulator 真实 WKWebView、IPC、拒绝非法请求、页面重载 localStorage 通过，尚不等于进程冷启/订阅/实际 iPhone 验收。Rust+Chromium 通过 ZIP、参照、草稿重启、JSON、DOCX、明确确认的模拟伴读；不是移动端系统文件选择器或真实 AI 供应商证明。iOS 无签名 IPA 6.1 MB，Android 双 ABI APK 28.9 MB，分别较 Flutter 实验包 15.3/69.5 MB 缩小约 60%/58%；尚未测冷启动及内存。保留独立应用 ID 和旧正式入口。
- [追加验收](https://github.com/Jangtsorngnan/openbook-project/actions/runs/53147103461)（`687b57c`）：Android 真实模拟器在飞行模式下通过系统 ZIP 选择/取消、私人书架导入、参照、校订草稿、系统 JSON/DOCX 保存及实际导出内容校验、关闭进程重开保留草稿且原文不变；Rust+Chromium 通过模拟伴读关闭清理会话密钥、拒收迟到回复及隐藏不可用导出。iOS 设备构建和五项原有 Simulator XCTest 通过；新增目录界面测试尚因软键盘遮挡输入焦点而未完成。
- [双端阶段验收](https://github.com/Jangtsorngnan/openbook-project/actions/runs/53150376267)（`7fdc3e3`）：五组成功。iOS 真 Simulator 界面完成固定公版 GitHub 来源订阅与书籍获取，真实 WKWebView 阅读私人副本并写入 IndexedDB/localStorage；明确终止进程后以独立 PID 冷启动，核实同一私架书籍、章内容、两种存储及禁用后台路由。此为模拟器进程重启，不等于 iOS 断网或真机验收。
- [本地 TXT 导入复验](https://github.com/Jangtsorngnan/openbook-project/actions/runs/53164475371)（`af0b99c`）：Rust + Chromium 通过本地 TXT 预览、超限/非 TXT 拒绝、原子入库、重复拒绝和纯读原文；Android 打包、既有订阅断网冷启、系统 ZIP/校订/导出全部复验通过，但新增 TXT 系统文件选择器未启动（DocumentsUI 超时），未验收；iOS 构建与既有订阅/冷启回归通过，新增 TXT 系统文件选择器未测。保留上轮五组全绿的 `7fdc3e3` 安装包，不以此轮构建替代。
- 下一关：iOS 真实断网、iOS 系统选文件、校订/导出、双端拒权及目录授权、长书、真实 iPhone/Android 安装、完整 AI 和旧数据复制迁移。旧书库、草稿、密钥不进入测试数据目录；正式应用及主线不切换。

## 可行性关卡

1. 隔离试验：同一 Web 资产从构建时打包并可核对哈希。初代 HTTP 试验通过自动测试，但固定 origin 存在同机端口抢占风险，后续实验改为无 TCP、类型化 IPC，将只读请求交给共用 Rust Router；iOS 使用私有 scheme，Android 使用保留虚拟 HTTPS origin。拒绝外部 WebView 来源、任意路径和未授权写请求；明确许可后经 Rust HTTPS 访问订阅来源。独立实验 App ID、独立合成及公版目录测试，保留 Flutter 正式入口。
2. iOS arm64 / Android ABI 构建与真实打开；同一稳定 origin 与持久 Web 数据，进程终止/重启恢复。不以 ServiceWorker 为唯一离线手段，不弱化 ATS 或网络安全。
3. 原生桥仅处理显式用户动作（文件/目录选择、持久授权、ZIP、安全分享、音量键、生命周期）；权限限定文件/相对路径，禁止任意 URL 或命令。先只读盘点旧私库、草稿/续读/收藏/来源与版次映射，隔离复制验证，保留旧数据。重复升级幂等；撤权、失败和回滚不丢稿。
4. 同一 Web 行为合同在 Web、Android、iOS 逐项跑上表的历史场景，含无官网、无公网、同源/异源、冷启动、升级、双语长书、输入法及隐私。原生真机未完成前保留旧版；不得把同一源码、绿色编译或新增版本号当作全功能完成。

临时 Flutter 安装包仍可独立验证与交付。新共享架构达到关卡后停止重复维护 UI；尚未完成的 Web 功能不在移动端提前宣称完成。
