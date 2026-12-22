# Rust 后端 · 开发预览

0.2.0-dev.1 基于 [PR #1](https://github.com/Jangtsorngnan/openbook-project/pull/1) 的 Rust 后端，保留 Virginids-Cavendish 的贡献，融合主线书稿、权限、搜索和校订规则。与 Python 0.1.x 共用 `app/web/`，不复制前端，也不修改书稿和 Skill。

当前为并行候选版。根目录「启动.bat」、Python CLI 和现有部署暂不改；尚未完成真实手机、目标 ARM 设备和部署切换验收。

## 本地预览

安装 Rust stable 工具链，在仓库根目录执行：

```sh
cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features
```

首次验证使用独立的临时数据目录，不要与正在运行的 Python 服务共用数据。下面的示例只在本机监听 8788；需要直读有权公开的示例书库时，显式设置 `OBL_BOOKS_DIR`，不使用 `--site-only`。Windows 可用同样的参数运行 `openbook-server.exe`。

```sh
OBL_DATA="$(mktemp -d)" app/target/release/openbook-server serve --site-only --host 127.0.0.1 --port 8788 --web-dir app/web
```

- `--version` 显示 Rust 程序版本；`password` 配置独立数据目录的管理员账号。`import --path <书目录> --edition V1` 与 `batch --manifest <清单>` 默认为只预检；加 `--apply` 才导入未上架副本。旧交互式导入及贡献预检仍使用 Python。
- 精确检索后端可用，现有书架及公共/私人标签界面保持不变。语义检索默认关闭；不下载模型、不发送书稿。预览未挂载上传、自动 Fork/PR、额外元数据修改入口。
- 低配设备 / ARM64 Docker 部署与「离线预建分片（`index-vectors`）+ 只读语义查询（`--query-only-vector` / `OBL_LOCAL_MODEL=bge-small-zh`）」见 [DEPLOY_LOWSPEC.md](DEPLOY_LOWSPEC.md) 与 [Dockerfile.arm64](Dockerfile.arm64)。
- 具体迁移和验证状态见 [TODO](../TODO.md) 与 [DONE](../DONE.md)。没有完成兼容性和同设备性能验收前，不直接将主服务切换为 Rust。

## 验证

```sh
cargo test --manifest-path app/Cargo.toml --locked --no-default-features
python app/tests/contract.py --rust-bin app/target/debug/openbook-server --direct --auth-offline
python app/tests/transaction_parity.py --rust-bin app/target/debug/openbook-server
# 安装 Playwright/Chromium 后运行：
python app/tests/browser_parity.py --rust-bin app/target/debug/openbook-server
```

临时数据、模型、账号和缓存不提交。相同书库只能有一个写入进程；正式切换前停旧进程、完整备份并验证恢复。回退时保留新写入，不用旧副本覆盖。
