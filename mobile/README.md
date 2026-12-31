# OpenBook Mobile（Android / iOS 跨平台本地阅读器）

`mobile/` 是基于 Flutter 构建的 OpenBook 跨平台本地双语阅读客户端，同时包含完整的 Android 与 iOS 原生工程。内置示例书《山谷来信》，零网络开箱即读，并支持直接拉取 Git 书库、10 类预设标签筛选、离线精确搜索（含 ISBN 归一化）、可选远程语义向量检索，以及专为手机与电纸书打造的**软件墨水屏模式**。

## 核心特性

1. **书库交换格式 0.1 与本地离线存储**
   - 首次启动自动展开内置示例书《山谷来信》（附 `文学` 标签）至本地文档目录。
   - 完整解析 `<书名>/数据/项目.json`、`数据/原文/C001.json`（兼容块数组与 `{blocks, title, order}` 对象，支持 `heading`/`paragraph`/`quote`/`list`/`table`/`caption`/`note`/`figure`/`gap`）、`数据/译文/<语言>/<版次ID>/C001.json`（未标记的数字版按同语言旧版回退；独立快照、命名版只读本版，见[版次规则](../app/FORMAT.md#书架与版次)）及 `数据/资源/` 封面与插图。
   - 在私人书架设置中选择「导入本地书稿」可离线导入普通标准 OpenBook ZIP；有单书 manifest 时还须校验全部文件大小与 SHA-256，通过归档、路径和书稿结构校验后新增独立本机副本，不上传、不覆盖已持有书籍。
   - 自动记录每本书的章节、页码、译本版次与阅读偏好；支持在书架编辑作者、ISBN 与标签。本机书稿写入 `数据/项目.json`，下载书籍的个人元数据与收藏独立保存。

2. **书库目录与离线下载**
   - 打开「公共书库」→「浏览书库目录」，点一本书即可离线阅读全部随书译本；同名作品按来源分开，已验证目录按来源缓存；网络或目录校验失败时标为「离线目录」，已下载书仍可阅读。支持公开 GitHub/Gitee 仓库或直接填写 HTTPS `catalog.json`，目录下载不会发送 Token。长按书架上的下载书可移除副本；有本地修改时不覆盖、不删除，进度保留。
   - 没有目录的来源仍可显式选择「旧版书库：整仓 ZIP 同步」。
   - 固定公共入口 `https://github.com/Jangtsorngnan/openbook-public-library`（分支 `main`，免 Token），已有私人来源与自定义来源保留。展开「其他书库与服务」后支持保存与切换多个 GitHub、Gitee、GitLab 或自定义 `.zip` 归档源，可选填访问 Token 拉取有访问权限的私人书库；不会把旧来源的凭据转给新公共预设。
   - 纯 Dart HTTPS 归档拉取与解压（无需系统 `git` 命令行，iOS 沙盒与 Android 均原生可用），严格防护 zip-slip 路径穿越，按书原子替换并保留本地阅读进度。旧版整仓同步按原目录名导入；需要同名分库隔离时请使用单书目录。

3. **书架筛选与搜索**
   - 手机端提供 10 类预设筛选：`历史`、`哲学`、`文学`、`人类学`、`社会学`、`数学`、`密码学`、`人工智能`、`金融学`、`经济学`，支持实时计数、多选筛选与一键清除。
   - **离线精确搜索**：零网络按「全部 / 书名 / 作者 / ISBN / 正文」检索本地全部书籍，ISBN 自动归一化忽略 `-`、空格及 `ISBN:` 前缀（兼容 ISBN-10 末尾 `X` 与 ISBN-13），高亮正文命中片段并点击直达章节段落。
   - **可选远程语义向量检索**：可在「公共书库」→「其他书库与服务」配置局域网或云端 OpenBook 服务器地址，切至「语义」模式调用 `/api/search?mode=semantic`。

4. **双语阅读器、暗色主题与软件墨水屏模式**
   - 正常模式支持**暖纸浅色**（`#F9F7F2`）与**深色暖炭**（`#1C1B18`）默认暖纸浅色，可在设置开启深色，保留原有书架封面；支持译文、原文、双语对照（手机上下排、平板自适应左右并排）、目录抽屉、版次切换、长按段落复制双语；在设置开启 AI 伴读后可问 AI 解读、单语时双击或点按段尾标签快速对照。
   - 在阅读器解锁校订后可编辑已有独立译文，改稿仅保存在本机；锁定即恢复只读交互。底本变化时提示冲突，导出个人改稿需核对目标站内书号及译本，不自动发布。
   - **软件墨水屏模式**：一键切换纯白底 `#FFFFFF`、纯黑字 `#000000`、1px 清晰边框、零阴影零渐变、黑白线框封面，全局禁用路由与水波纹动画（`Duration.zero`、`NoSplash`、`ClampingScrollPhysics`）。
   - **墨水屏点击分页与硬件翻页**：从阅读设置开启后默认以可读视口的 80% 瞬间跳屏，前后约 20% 内容重叠，不播放滚动动画。左 30% 上一屏、右 30% 下一屏、中 40% 呼出菜单；音量键开启时，音量 + 返回、音量 − 前进。章尾下一次点按进入下一章，返回时回到前章尾部；可选连续滚动和每 N 屏黑白全刷。

5. **可选 AI 伴读与深度研究（自备 API）**
   - **BYOK 本机直连**：用户自带 OpenAI 兼容接口（内置 DeepSeek / OpenAI / 通义千问 / Kimi / 硅基流动 / OpenRouter / 自定义预设），AI 伴读默认关闭，需在设置开启；仅通过 HTTPS 直连，不跟随重定向。API Key 仅保留在本次应用会话内存，重启需重新输入。非密钥设置保存在本机。
   - **可选联网搜索**：支持厂商模型原生联网参数（通义千问 `enable_search`、Kimi `$web_search`、OpenRouter `:online`、智谱 `web_search`、自定义 JSON）与可选独立搜索 Key（Tavily / Brave / Serper，留空时不注入 `web_search` 工具）。
   - **读取与导出文档**：支持选择读取 `.docx` / `.pdf` / `.txt` / `.md`（上限 `15 MiB`）作为上下文参考，并支持将笔记或研究报告导出为 `.md` / `.docx` / `.pdf` 后调用系统原生分享面板。
   - **多轮工具伴读与四阶段深度研究**：伴读对话支持最多 6 轮本地书库检索、双语精读与文件生成；深度研究支持多书 + 附件四阶段推进（拆解子问题 → 跨章检索精读 → 缺口补充 → 结构化报告）。回复与报告中的 `[书名 · 段落ID]` / `[书名 · 章节 · 第N段]` 引用可点击直达目标章节段落（普通滚动与墨水屏跳屏模式均兼容）。

## 本地开发与构建

从仓库根目录进入 `mobile/` 一次，以下命令均从该目录执行：

```bash
cd mobile
```

### 环境要求

- Flutter Stable（Dart 3.x）
- Android 构建：JDK 17 + Android SDK（API 35/36）
- iOS 构建：macOS + Xcode + CocoaPods（或通过仓库根 `.github/workflows/build-mobile.yml` 工作流自动构建）

### 运行静态检查与测试

```bash
flutter pub get
flutter analyze --no-fatal-infos
flutter test
```

### 验证按需书库

在「公共书库」点「浏览书库目录」直接打开 GitHub 公版目录；其他书库在「其他书库与服务」配置。选中书籍下载后，返回本机书架打开。长按书卡可收藏或移除下载副本，右上角的星形按钮进入收藏。移除副本后可重新下载，之前的收藏、阅读进度和个人元数据可继续使用。

使用共同的合成目录复验按需下载及正常、损坏和断网更新：

~~~sh
flutter test integration_checks/catalog_sources_test.dart
~~~

### 编译 Android Release APK 并安装

```bash
flutter build apk --release
```

产物位于 `build/app/outputs/flutter-apk/app-release.apk`。可通过 USB 调试直接安装：

```bash
adb install -r build/app/outputs/flutter-apk/app-release.apk
```

也可将 `app-release.apk` 传输至 Android 手机或墨水屏阅读器（如文石、海信、掌阅等开放系统设备），在文件管理器中直接点击安装（首次安装需允许「安装未知来源应用」）。

### 在 macOS / Xcode 构建 iOS 应用

1. 在 macOS 上进入 `mobile/` 目录执行：
   ```bash
   flutter pub get
   flutter build ios --release --no-codesign
   ```
2. 使用 Xcode 打开 `ios/Runner.xcworkspace`，在 `Signing & Capabilities` 中选择你的 Apple 开发者团队签名，即可真机运行或导出 `.ipa`。
3. GitHub 主分支的移动端改动自动构建无签名 iOS IPA；也可在 **Actions → Build OpenBook Mobile (Android & iOS)** 手动触发，同时构建 Android APK。iOS 下载后必须使用自己的 Apple 开发签名（如 Xcode 或 AltStore）安装；IPA 未签名，不能直接在 iPhone 上点开安装。
