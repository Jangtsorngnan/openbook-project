# OpenBook Rust 后端低配与 ARM64 设备部署指南

本文面向内存或算力受限的 ARM64 设备（如旧手机 Linux / Android Termux、树莓派、入门 NAS、轻量云服务器），介绍如何以轻量配置运行 `openbook-server`，以及如何通过「电脑离线预建向量分片 + 低配设备只读查询」获得轻量语义检索能力。

## 一、运行模式对比

`app/Cargo.toml` 默认特性为 `default = []`（零 ONNX 依赖，不下载模型、不发送书稿），可按设备硬件条件选择：

| 模式 | 编译特性 | 运行参数 / 环境变量 | 适用设备 |
| --- | --- | --- | --- |
| 极轻量精确模式（默认） | `--no-default-features` | 仅精确检索与正常阅读，无 ONNX 依赖 | 1–2 GB 内存旧手机、Termux、树莓派 Zero / 入门板 |
| 只读轻量中文语义模式 | `--features semantic-local` | `OBL_SEMANTIC=local` + `OBL_LOCAL_MODEL=bge-small-zh` + `--query-only-vector` | 3–4 GB ARM64 设备（~33 MB INT8 模型，512 维，仅编码单次查询） |
| 只读多语言语义模式 | `--features semantic-local` | `OBL_SEMANTIC=local` + `--query-only-vector`（默认 `multilingual-e5-small`） | 4 GB+ ARM64 设备 / 轻量云主机（~113 MB INT8 模型，384 维） |
| 完整自动建索引模式 | `--features semantic-local` | `OBL_SEMANTIC=local`（不传 `--query-only-vector`） | 个人电脑 / 桌面主机（首次语义检索时后台增量建分片） |

表中内存和模型体积供选型参考，不是全平台实测门槛；性能还取决于书量、架构和系统。Linux 安装包和 Android/Termux 的 ABI 不同，见[安装说明](RELEASE.md)。

> 隐私与离线说明：本地模型不会静默联网下载；如需首次拉取模型文件，请显式设置 `OBL_MODEL_DOWNLOAD=1`（或提前将模型放入 `OBL_MODEL_CACHE_DIR`）。站内语义检索仅作用于当前已公开的站内副本章节。

---

## 二、方案 A：电脑离线预建分片，拷入低配设备只读运行（推荐）

在低算力 ARM64 CPU 上整库建索引耗时较长。推荐在桌面电脑上一次性运行 `index-vectors` 生成 `.bin` 分片，拷贝到目标设备后以 `--query-only-vector`（或 `OBL_VECTOR_READONLY=1`）启动。

### 1. 在电脑上编译支持本地向量的二进制并预建分片

```sh
cargo build --manifest-path app/Cargo.toml --locked --release --features semantic-local

# 方案 1：默认多语言模型（intfloat/multilingual-e5-small，384 维）
OBL_MODEL_DOWNLOAD=1 ./app/target/release/openbook-server index-vectors \
  --data-dir /path/to/data \
  --out-dir /path/to/export-vectors

# 方案 2：33 MB 超轻量中文量化模型（BAAI/bge-small-zh-v1.5，512 维）
OBL_MODEL_DOWNLOAD=1 OBL_LOCAL_MODEL=bge-small-zh ./app/target/release/openbook-server index-vectors \
  --data-dir /path/to/data \
  --out-dir /path/to/export-vectors
```

说明：
- 默认索引 `<data-dir>/books` 中已公开的站内副本，输出到 `<out-dir>/<model_slug>/<book_id>.bin`（不同模型的分片目录完全隔离）。
- 如需为本机工作区书库预建，可显式传入 `--library-dir /path/to/library`（需要同时包含已公开站内副本时追加 `--include-site`）。
- 重复执行会自动跳过签名未变化的已有分片，支持断点续建。

### 2. 拷贝到 ARM64 设备并以只读模式启动

将导出的 `export-vectors/` 拷入目标设备的 `<OBL_DATA>/vectors-public-v2/`，并可将模型缓存目录拷入 `<OBL_MODEL_CACHE_DIR>` 实现完全离线运行：

```sh
OBL_DATA=/var/lib/openbook/data \
OBL_MODEL_CACHE_DIR=/var/lib/openbook/models \
OBL_SEMANTIC=local \
OBL_LOCAL_MODEL=bge-small-zh \
./openbook-server serve \
  --host 127.0.0.1 --port 8787 \
  --site-only \
  --web-dir /opt/obl/web \
  --query-only-vector
```

只读模式特性：
- 不启动后台建索引线程，编辑或新增书目不会在低配设备端触发 CPU 重算。
- 加载预建 `.bin` 分片时兼容跨设备拷贝导致的文件 `mtime` 变化，同时实时校验站内公开状态与已发布章节列表。
- 发起语义查询时仅对单条查询词编码一次并做内存点积；`/api/search/status` 会返回 `"readonly": true`。

---

## 三、方案 B：ARM64 Docker 与 `systemd` 部署

### 1. Docker 多架构构建（`app/Dockerfile.arm64`）

在仓库根目录执行。从下面两个镜像中选一个；本机运行用 `--load` 把镜像载入 Docker。两种示例使用同一容器名和端口，不要同时启动。

```sh
# 极轻量默认镜像（零 ONNX 依赖）
docker buildx build --load --platform linux/arm64 -f app/Dockerfile.arm64 -t openbook-server:arm64 app

docker run -d --name openbook -p 127.0.0.1:8787:8787 \
  -v /srv/openbook/data:/opt/obl/data \
  openbook-server:arm64

# 带本地只读语义检索的 ARM64 镜像
docker buildx build --load --platform linux/arm64 \
  --build-arg CARGO_FEATURES=semantic-local \
  -f app/Dockerfile.arm64 -t openbook-server:arm64-semantic app

docker run -d --name openbook -p 127.0.0.1:8787:8787 \
  -e OBL_SEMANTIC=local \
  -e OBL_LOCAL_MODEL=bge-small-zh \
  -e OBL_VECTOR_READONLY=1 \
  -e OBL_MODEL_CACHE_DIR=/opt/obl/models \
  -v /srv/openbook/data:/opt/obl/data \
  -v /srv/openbook/models:/opt/obl/models:ro \
  openbook-server:arm64-semantic \
  serve --host 0.0.0.0 --port 8787 --site-only --web-dir /opt/obl/web --query-only-vector
```

### 2. Linux ARM64 `systemd` 示例

将编译产物 `openbook-server`、`web/`、`demo/`（若启用了 `semantic-local`，一并放入同目录的 `libonnxruntime.so*`）部署到 `/opt/obl/`，创建 `/etc/systemd/system/openbook.service`：

```ini
[Unit]
Description=OpenBook Rust Server (Low-Spec ARM64)
After=network.target

[Service]
Type=simple
User=reader
WorkingDirectory=/opt/obl
Environment="LD_LIBRARY_PATH=/opt/obl"
Environment="OBL_DATA=/var/lib/openbook/data"
# 极轻量精确模式可直接启动；启用预建只读语义时取消以下注释：
# Environment="OBL_SEMANTIC=local"
# Environment="OBL_LOCAL_MODEL=bge-small-zh"
# Environment="OBL_VECTOR_READONLY=1"
ExecStart=/opt/obl/openbook-server serve --host 127.0.0.1 --port 8787 --site-only --web-dir /opt/obl/web
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
```

---

## 四、方案 C：Android Termux 源码构建

在已拉取的主仓根目录运行。不要使用 GNU/Linux 的预编译包；以下命令需在实际设备上验证，不能视为已通过真机测试。

```sh
pkg update && pkg install git rust openssl pkg-config
CARGO_BUILD_JOBS=2 cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features
OBL_DATA="$HOME/openbook-data" ./app/target/release/openbook-server \
  serve --host 127.0.0.1 --port 8787 --site-only --web-dir app/web
```

在手机浏览器打开 `http://127.0.0.1:8787/` 即可使用。
