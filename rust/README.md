# OpenBook Rust 后端（可选）

本目录提供独立、零破坏的可选 Rust（Axum + Tokio）后端实现，与原有 Python 后端（`app/`）相互独立，完整兼容 OpenBook 书稿格式、现有阅读器三种模式（纯读 / 对照 / 工作台）、管理员登录与校订合入、离线阅读清单，并扩展了以下能力：

- **五格式上传书本**：本机工作区模式支持上传标准 OpenBook `.zip`、`.txt`（UTF-8 / GB18030 自动识别与中英章节拆分）、`.md`、`.epub`、`.docx`，含安全校验（防 zip-slip / 解压炸弹 / 静态 SVG 与图片魔数校验）、预检编辑与原子写入本机 `openbook-library`，并可选在独立临时目录调用本机 `gh` 自动 Fork 并提交 Pull Request。
- **10 类预设标签管理**：内置 `历史、哲学、文学、人类学、社会学、数学、密码学、人工智能、金融学、经济学` 10 个预设分类标签，支持书架芯片单/多选筛选与快捷编辑（本机书写入 `数据/项目.json`，站内书管理员写入 `book.json`）。
- **纯语义向量检索**：基于 Rust 原生 ONNX Runtime（默认本地多语言 INT8 量化模型 `intfloat/multilingual-e5-small`，384 维，支持中英文跨语语义检索）与按书分片二进制持久化增量索引（`data/vectors/<model_slug>/<book_id>.bin`），同时预留 OpenAI 兼容 `/v1/embeddings` 云端接口，并支持与 10 类标签联合筛选及严格的未上架书籍权限隔离。

## 快速构建与启动

需要安装 Rust 工具链（推荐最新 stable 版本）：

```bash
cd rust
cargo build --release
```

启动本地服务（默认监听 `127.0.0.1:8787`，自动探测同级或上级同级的 `openbook-library` 书库目录；首次启动自动导入 `rust/demo` 示例书《山谷来信》）：

```bash
# 直接运行
./target/release/openbook-server serve --host 127.0.0.1 --port 8787 --open

# Windows 可双击 rust/启动.bat
# 查看版本
./target/release/openbook-server --version

# 设置管理员密码（写入 data/account.json）
./target/release/openbook-server password

# 仅站内副本模式（不挂载本机书库，关闭上传入口）
./target/release/openbook-server serve --site-only

# 显式指定本机书库目录
./target/release/openbook-server serve --library-dir /path/to/openbook-library
```

> Windows 部署提示：如果将构建产物复制到其他目录单独运行，请将 `target/release/` 下的 `openbook-server.exe` 与同目录动态库（如 `DirectML.dll`）放在同一目录。

## 同级 `openbook-library` 探测顺序

在回环地址监听且未指定 `--site-only` 时，服务按以下顺序自动探测本机工作区书库：

1. CLI 参数 `--library-dir <path>`
2. 环境变量 `OBL_LIBRARY_DIR`
3. 与 `rust/` 同级的 `../openbook-library`、`../书库`，以及与主仓库同级的 `../../openbook-library`、`../../书库`

## 环境变量说明

| 环境变量 | 说明 | 默认值 |
| --- | --- | --- |
| `OBL_DATA` | 站内副本、管理员账户与向量分片数据目录 | `<rust目录>/data` |
| `OBL_LIBRARY_DIR` | 指定本机工作区书库目录 | 自动探测 |
| `OBL_BOOKS_DIR` | 直读模式书籍目录（不可与 `--site-only` 同用） | 未启用 |
| `OBL_MODEL_CACHE_DIR` | 本地 ONNX 模型与分词器缓存目录 | `<OBL_DATA>/models` |
| `HF_ENDPOINT` | 模型首次自动下载时的 HuggingFace 镜像地址 | `https://huggingface.co` |
| `OBL_EMBEDDING_API_KEY` | 设置非空时自动切换至 OpenAI 兼容云端 Embedding API | 未设置（默认本地 ONNX） |
| `OBL_EMBEDDING_BASE_URL` | OpenAI 兼容接口地址（自动拼接 `/embeddings`） | `https://api.openai.com/v1` |
| `OBL_EMBEDDING_MODEL` | 云端 Embedding 模型名 | `text-embedding-3-small` |
| `OBL_EMBEDDING_BATCH_SIZE` | 云端批处理大小（`1..=256`） | `32` |
| `OBL_UPSTREAM_LIBRARY_REPO` | 上传书本自动提 PR 的目标书库仓库 | `Jangtsorngnan/openbook-library` |

## 运行测试

```bash
cd rust
cargo test
```

> 首次运行 `test_real_local_onnx_multilingual_semantic_retrieval` 时会自动下载量化模型到 `OBL_MODEL_CACHE_DIR`（默认临时目录或配置路径）；已缓存后可离线重复运行。
