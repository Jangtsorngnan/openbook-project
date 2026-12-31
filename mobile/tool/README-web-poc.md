# 原生 Web 壳实验（不用于正式发行）

同一份 app/web 与 Rust API；实验分支默认仍保留 Flutter 原生阅读器。此前 HTTP loopback 试验已通过 Linux 与 Flutter 自动测试，但同机进程可能抢占稳定 HTTP origin。此版本撤掉 listener，改由私有原生视图向同一 Rust Router 发送有界、类型化的只读请求。

- 构建前执行 `python3 mobile/tool/stage_web_poc.py`，复制并校验 Web 资产，生成物不入 Git。默认只写入独立沙盒中的合成样书；订阅验证模式仅使用新的独立沙盒，不导入旧书库、草稿、密钥、收藏或用户数据。
- 核心：`cargo test --manifest-path app/Cargo.toml --locked --features mobile-ipc mobile_ipc::tests`。Rust IPC 无监听器、无任意 URI、无任意写请求、AI 或管理权限；订阅验证仅开放已允许的目录和来源操作、经过原生确认的书库写入。路径、限长、超时、CSP、安全沙盒仍适用。保留正式服务器默认 feature。
- Android：`mobile/tool/build_android_ipc.sh` 需要 Android NDK、cargo-ndk、Rust arm64-v8a / x86_64 目标；JNI 与 Rust 库同时打包。实验 APK 构建须指定 `--target-platform android-arm64,android-x64 --android-project-arg=disable-abi-filtering=true`，避免 Flutter 默认加入未构建的 32 位 ABI。使用不同 applicationId 后缀 .ipclab，不覆盖原生正式 App。
- iOS：`mobile/tool/build_ios_ipc.sh` 需要 Xcode；device staticlib force_load 与 原生 IPC 符号检查；实验包的 Bundle ID 后缀 .ipclab，不覆盖正式 App。无签名 IPA 需用户个人签名。
- `flutter build … --dart-define=OPENBOOK_WEB_SHELL=true` 才打开实验视图。两个平台的 WebView 虚拟 origin 仅访问应用内资源，拒外部网络和任意顶层导航、禁止 ServiceWorker。合成书的 actual render、custom-scheme fetch、DOMContentLoaded、脚本模块、IndexedDB/localStorage、重启、目录权限、流式响应在真机验证前均不宣称通过。默认样书模式仍只读。另加 `--dart-define=OPENBOOK_WEB_CATALOG=true` 使用新的独立书库目录、现有书架来源对话框及受控原生通信；允许 HTTPS 来源订阅、目录刷新、核验后下载私人副本，写入需原生确认。真机须验证订阅→下载→断网重启后阅读，尚不开放旧库数据、校订写入、AI、管理和成书导出。

以 [验收矩阵](../../docs/MOBILE.md) 管控历史功能。只有真机对照矩阵全部通过后，才考虑正式迁移，不清除老 Flutter 入口。不得降低 ATS/CSP、开放任意路径或公网。
