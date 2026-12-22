# OpenBook Mobile（Android / iOS 跨平台本地阅读器）

`mobile/` 是基于 Flutter 构建的 OpenBook 跨平台本地双语阅读客户端，同时包含完整的 Android 与 iOS 原生工程。内置示例书《山谷来信》，零网络开箱即读，并支持直接拉取 Git 书库、10 类预设标签筛选、离线精确搜索（含 ISBN 归一化）、可选远程语义向量检索，以及专为手机与电纸书打造的**软件墨水屏模式**。

## 核心特性

1. **OpenBook 0.1 书库解析与本地离线存储**
   - 首次启动自动展开内置示例书《山谷来信》（附 `文学` 标签）至本地文档目录。
   - 完整解析 `<书名>/数据/项目.json`、`数据/原文/C001.json`（兼容块数组与 `{blocks, title, order}` 对象，支持 `heading`/`paragraph`/`quote`/`list`/`table`/`caption`/`note`/`figure`/`gap`）、`数据/<版次>/C001.json`（支持数字版次 `V3 -> V2 -> V1` 按段回退继承与命名版次独立读取）及 `数据/资源/` 封面与插图。
   - 自动记录每本书的章节、页码、译本版次与阅读偏好；支持在书架直接编辑作者、ISBN 与 10 类标签并原子写回本地 `数据/项目.json`。

2. **跨平台直接拉取 Git 书库（Android & iOS 原生免依赖）**
   - 默认预设书库 `https://github.com/Jangtsorngnan/openbook-library`（分支 `main`），支持保存与切换多个 GitHub、Gitee、GitLab 或自定义 `.zip` 归档源，可选填访问 Token 拉取私有书库。
   - 纯 Dart HTTPS 归档拉取与解压（无需系统 `git` 命令行，iOS 沙盒与 Android 均原生可用），严格防护 zip-slip 路径穿越，按书原子替换并保留本地阅读进度。

3. **10 类预设标签与双模搜索**
   - 固定 10 类标签：`历史`、`哲学`、`文学`、`人类学`、`社会学`、`数学`、`密码学`、`人工智能`、`金融学`、`经济学`，支持实时计数、多选筛选与一键清除。
   - **离线精确搜索**：零网络按「全部 / 书名 / 作者 / ISBN / 正文」检索本地全部书籍，ISBN 自动归一化忽略 `-`、空格及 `ISBN:` 前缀（兼容 ISBN-10 末尾 `X` 与 ISBN-13），高亮正文命中片段并点击直达章节段落。
   - **可选远程语义向量检索**：可在「Git 书库同步与服务」页配置局域网或云端 OpenBook 服务器地址，切至「语义」模式调用 `/api/search?mode=semantic`。

4. **双语阅读器与软件墨水屏模式**
   - 正常模式延续暖纸极简视觉（`#F9F7F2` 底、深炭墨字、墨绿主色），支持译文、原文、双语对照（手机上下排、平板自适应左右并排）、目录抽屉、版次切换、长按复制双语段落、单语时双击或点按段尾标签快速对照。
   - **软件墨水屏模式**：一键切换纯白底 `#FFFFFF`、纯黑字 `#000000`、1px 清晰边框、零阴影零渐变、黑白线框封面，全局禁用路由与水波纹动画（`Duration.zero`、`NoSplash`、`ClampingScrollPhysics`）。
   - **墨水屏点击分页与硬件翻页**：从阅读设置开启后默认以可读视口的 80% 瞬间跳屏，前后约 20% 内容重叠，不播放滚动动画。左 30% 上一屏、右 30% 下一屏、中 40% 呼出菜单；音量键开启时，音量 + 返回、音量 − 前进。章尾下一次点按进入下一章，返回时回到前章尾部；可选连续滚动和每 N 屏黑白全刷。

## 本地开发与构建

以下命令均在仓库的 `mobile/` 目录下执行：

```bash
cd mobile
```

### 环境要求

- Flutter Stable（Dart 3.x）
- Android 构建：JDK 17 + Android SDK（API 35/36）
- iOS 构建：macOS + Xcode + CocoaPods（或通过仓库根 `.github/workflows/build-mobile.yml` 工作流自动构建）

### 运行静态检查与测试

```bash
cd mobile
flutter pub get
flutter analyze --no-fatal-infos
flutter test
```

### 编译 Android Release APK 并安装

```bash
cd mobile
flutter build apk --release
```

产物位于 `mobile/build/app/outputs/flutter-apk/app-release.apk`。可通过 USB 调试直接安装：

```bash
adb install -r build/app/outputs/flutter-apk/app-release.apk
```

也可将 `app-release.apk` 传输至 Android 手机或墨水屏阅读器（如文石、海信、掌阅等开放系统设备），在文件管理器中直接点击安装（首次安装需允许「安装未知来源应用」）。

### 在 macOS / Xcode 构建 iOS 应用

1. 在 macOS 上进入 `mobile/` 目录执行：
   ```bash
   cd mobile
   flutter pub get
   flutter build ios --release --no-codesign
   ```
2. 使用 Xcode 打开 `mobile/ios/Runner.xcworkspace`，在 `Signing & Capabilities` 中选择你的 Apple 开发者团队签名，即可真机运行或导出 `.ipa`。
3. GitHub 主分支的移动端改动自动构建无签名 iOS IPA；也可在 **Actions → Build OpenBook Mobile (Android & iOS)** 手动触发，同时构建 Android APK。iOS 下载后必须使用自己的 Apple 开发签名（如 Xcode 或 AltStore）安装；IPA 未签名，不能直接在 iPhone 上点开安装。
