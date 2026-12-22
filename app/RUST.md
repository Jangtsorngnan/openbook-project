# Rust 后端 · 启动与回退

0.2.0-dev.2 基于 [PR #1](https://github.com/Jangtsorngnan/openbook-project/pull/1) 的 Rust 后端，保留 Virginids-Cavendish 的贡献，融合主线书稿、权限、搜索和校订规则。沿用 `app/web/` 及 `app/data`，不复制前端、不迁移书稿。

Rust 现为唯一服务端及默认启动入口。Python 后端已从当前版本移除，翻译 Skill 中独立的 Python 工具仍保留。真实 Windows 双击、目标 ARM 和线上 HTTPS 部署仍待验收。

## 本地启动

安装 Rust stable 工具链，在仓库根目录执行：

```sh
cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features
```

更新时先关掉旧 Python 服务。若使用现有 app/data，无需迁移数据。首次独立验证建议使用临时数据目录，下面的示例只监听本机 8788；需要直读有权公开的示例书库时，显式设置 `OBL_BOOKS_DIR`，不使用 `--site-only`。Windows 可用同样的参数运行 `openbook-server.exe`。

```sh
OBL_DATA="$(mktemp -d)" app/target/release/openbook-server serve --site-only --host 127.0.0.1 --port 8788 --web-dir app/web
```

- `--version` 显示 Rust 程序版本；`password` 配置独立数据目录的管理员账号。`import --path <书目录> --edition V1` 与 `batch --manifest <清单>` 默认为只预检；加 `--apply` 才导入未上架副本。`import-interactive` 提供交互式导入，`preflight` 验证改稿包。
- 精确检索后端可用，现有书架及公共/私人标签界面保持不变。语义检索默认关闭；不下载模型、不发送书稿。预览未挂载上传、自动 Fork/PR、额外元数据修改入口。
- 具体迁移和验证状态见 [TODO](../TODO.md) 与 [DONE](../DONE.md)。旧 Python 运行版本可从 Git 历史恢复，生产部署先备份及验证。

## 验证

```sh
cargo test --manifest-path app/Cargo.toml --locked --no-default-features
python app/tests/cutover.py --rust-bin app/target/debug/openbook-server
python app/tests/contract.py --rust-bin app/target/debug/openbook-server --direct --auth-offline
python app/tests/transaction_parity.py --rust-bin app/target/debug/openbook-server
# 安装 Playwright/Chromium 后运行：
python app/tests/browser_parity.py --rust-bin app/target/debug/openbook-server
```

临时数据、模型、账号和缓存不提交。相同书库只能有一个写入进程；切换前停旧进程并备份完整数据。

Python 的最后兼容版为提交 [`c04dfa3`](https://github.com/Jangtsorngnan/openbook-project/commit/c04dfa3a53e99895b9114a956ea49de15e596e35)。回退时先停服务，在独立 Git 工作树检出旧提交并用数据副本核验，再接入现有数据路径；保留新写入，不用旧备份覆盖。历史 Python 对照测试用 `--python-oracle <旧工作树>/app`，无需把旧后端装回主线。归档当前已提交源码可用 `git archive --prefix=openbook-project/ -o openbook-project.zip HEAD`。
