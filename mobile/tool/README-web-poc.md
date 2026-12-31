# 原生 Web 壳实验（不用于正式发行）

基准为当前仓库的 app/web，完全不复制读者 UI 或书稿格式逻辑。旧 Flutter 默认入口不变。仅实验分支合入这些文件。

1. 在完整实验 checkout 执行 `python3 mobile/tool/stage_web_poc.py`。这将逐文件复制 app/web 到生成目录 mobile/assets/web_poc 并写 manifest，Flutter 启动时再次校验 SHA256。生成物不入 Git。
2. Rust crate openbook-server 实验 feature mobile-poc，通过 ob_mobile_start / health / stop / string_free C ABI。构建对应 CPU 的库并打包装载。Android：将 `libopenbook_server.so` 放到 mobile/android/app/src/main/jniLibs/<abi>/（arm64-v8a、armeabi-v7a 或 x86_64，必须只发布实际构建的 ABI）；iOS：链接 `libopenbook_server.a` 到 Runner，使用 Xcode 的 Other Linker Flags 的 `-force_load <绝对路径/libopenbook_server.a>` 保留 FFI 符号，设备 archive 使用 aarch64-apple-ios，模拟器必须独立对应目标，不可混装。链接检查 nm 中存在四个 ob_mobile_* 符号。
3. `cd mobile && flutter pub get && flutter analyze --no-fatal-infos && flutter test test/local_web_server_test.dart`。构建实验使用 `flutter build apk --dart-define=OPENBOOK_WEB_SHELL=true` 或 `flutter build ios --release --no-codesign --dart-define=OPENBOOK_WEB_SHELL=true`。普通 Flutter 构建不设置 dart-define；此实验 pubspec 不覆盖正式分支。
4. 启动失败（缺库、端口占用、资产错误、非法 origin）时关闭服务且显示实验失败，不请求公网。实验数据保存在独立 App sandbox，未迁移旧书与进度，不提供任意文件路径桥或 JS channel。

不得添加 NSAllowsArbitraryLoads / NSAllowsArbitraryLoadsInWebContent 或宽松 SSL 回调。现工程已有 NSAllowsLocalNetworking 与 Android cleartext=true，本实验没有修改既有安全边界。后续正式壳需实机验证并将 Android 清晰限定到 loopback、评估旧 Flutter 局域网功能是否仍需要。WebView 顶层和子框导航交由固定 origin allowlist；Rust 负责 Host、bootstrap token、会话 cookie 和 CSP 出站限制。单靠 WebView navigation delegate 不足以拦截 fetch、外部资源或 ServiceWorker，因此 Rust CSP 和 endpoint allowlist 是必须验收项。iOS 15/17+ 与 Android 不同版本均验证 WebView 真实启动、HTTP 303 + cookie、断网与重启、占端口、拒错 Host/Origin。

**重要：** 该实验仅可使用仓库自带合成样书，不导入真实私人书稿、密钥、个人收藏或进度。固定 HTTP origin 在另一个本机进程抢占端口时不能保证历史浏览器状态安全；正式私库必须先改为受控私有 IPC/无 TCP 方案或经独立实测的可信传输，并验两端 Web 存储及设备权限。
