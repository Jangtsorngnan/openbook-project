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
- 下一关：签名安装、真实公共目录订阅→下载→关闭应用→断网重启→阅读；核对 WebView 存储、权限和生命周期。旧书库、草稿、密钥不进入实验数据目录。参照、校订、AI、导入导出与迁移仍按矩阵逐项验收，正式应用及主线不切换。

## 可行性关卡

1. 隔离试验：同一 Web 资产从构建时打包并可核对哈希。初代 HTTP 试验通过自动测试，但固定 origin 存在同机端口抢占风险，后续实验改为无 TCP、类型化 IPC，将只读请求交给共用 Rust Router；iOS 使用私有 scheme，Android 使用保留虚拟 HTTPS origin。拒绝外部来源、任意路径和写请求。独立实验 App ID、仅合成书，保留 Flutter 正式入口。
2. iOS arm64 / Android ABI 构建与真实打开；同一稳定 origin 与持久 Web 数据，进程终止/重启恢复。不以 ServiceWorker 为唯一离线手段，不弱化 ATS 或网络安全。
3. 原生桥仅处理显式用户动作（文件/目录选择、持久授权、ZIP、安全分享、音量键、生命周期）；权限限定文件/相对路径，禁止任意 URL 或命令。先只读盘点旧私库、草稿/续读/收藏/来源与版次映射，隔离复制验证，保留旧数据。重复升级幂等；撤权、失败和回滚不丢稿。
4. 同一 Web 行为合同在 Web、Android、iOS 逐项跑上表的历史场景，含无官网、无公网、同源/异源、冷启动、升级、双语长书、输入法及隐私。原生真机未完成前保留旧版；不得把同一源码、绿色编译或新增版本号当作全功能完成。

临时 Flutter 安装包仍可独立验证与交付。新共享架构达到关卡后停止重复维护 UI；尚未完成的 Web 功能不在移动端提前宣称完成。
