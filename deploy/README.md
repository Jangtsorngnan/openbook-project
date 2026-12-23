# Linux 与容器部署

程序和书库分开；默认构建不启用模型功能、不下载模型。不要让旧版程序或多个服务同时使用同一数据目录。升级前停旧进程并备份完整数据，不迁移或清空书稿、账号和编辑记录。

## Linux 独立站点

在项目根目录安装 Rust stable 后执行：

~~~sh
cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features
cd app
./target/release/openbook-server password
./target/release/openbook-server serve --site-only
~~~

默认数据目录仍为 `app/data`，监听 `127.0.0.1:8787`。另一个数据目录可用 `OBL_DATA` 指定；切换版本时保持原路径。外网使用同源 HTTPS 反向代理，不直接开放公网端口。

## Docker Compose

在 `app/` 目录运行。原先 Compose 的 `library` 服务、命名卷和容器目录 `/opt/obl/data` 均保留，容器仍由非 root 用户运行；不要更换 Compose 项目名，否则默认卷名会改变。已有数据卷先停服务并备份，再重建：

~~~sh
docker compose stop library
docker compose build library
docker compose run --rm library password
docker compose up -d library
~~~

已有管理员密码时，跳过 `password`。导入书稿默认只作预检，确认后加 `--apply`。例如停服务后，把已有书稿目录只读挂载进行导入：

~~~sh
docker compose stop library
docker compose run --rm -v "/path/to/book:/tmp/book:ro" library import --path /tmp/book --edition V1
docker compose run --rm -v "/path/to/book:/tmp/book:ro" library import --path /tmp/book --edition V1 --apply
docker compose up -d library
~~~

不要用 `docker compose down -v`，也不要给同一数据卷启动多个副本。默认宿主机仅回环地址可访问；容器内部监听全部接口是容器端口转发所需。

## Linux 用户级服务（公开直读书库）

主仓仍为 `~/openbook-project`，公开直读书库单独克隆至 `~/openbook-public-library`。模板通过 `OBL_BOOKS_DIR` 显式只读该目录，并使用独立的 `OBL_DATA`（`~/.local/share/openbook-public-demo`）、关闭 AI。原私人工作区 `~/openbook-library`、个人数据与旧服务均不自动迁移。GitHub 仓库改为私有不会使已部署的副本自动停止公开：首先停掉旧公开服务，确认新目录仅含获准公开的书稿。构建完成后：

~~~sh
systemctl --user stop openbook.service
# 仅首次安装；已有公共目录时先核对 origin 和数据，再按需 git pull。
git clone https://github.com/Jangtsorngnan/openbook-public-library.git ~/openbook-public-library
mkdir -p ~/.config/systemd/user ~/.local/share/openbook-public-demo
cp deploy/openbook.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now openbook.service
~~~

模板默认回环监听。需要让局域网用户访问时，用 `systemctl --user edit openbook.service` 创建本地覆盖，将 `OPENBOOK_HOST` 设置为设备实际局域网 IP（不要提交个人网络配置）：

~~~ini
[Service]
Environment=OPENBOOK_HOST=192.168.x.x
~~~

保存后重新加载并重启服务。核验实际生效的 OBL_BOOKS_DIR、OBL_DATA 和旧覆盖文件；匿名验证首页、书架仅有公版示例、章节、私有书稿的旧 URL 不可读，清理旧对外副本及代理/CDN 缓存。外部代理仍需 HTTPS。直读书库和站内可编辑副本是独立模式。

## 低功耗 ARM 设备

在设备上确认 `uname -m`、`getconf LONG_BIT` 和 libc。64 位 ARM GNU/Linux 通常使用 `aarch64-unknown-linux-gnu`；32 位 Linux ARM 则需按实际 ABI 选择对应目标。Android/Termux 与普通 GNU/Linux 的 ABI 不同，不能混用二进制。可优先在同架构机器本地构建；例如 64 位 ARM GNU/Linux 交叉编译时（需先安装匹配 sysroot 和链接器）：

~~~sh
rustup target add aarch64-unknown-linux-gnu
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features --target aarch64-unknown-linux-gnu
~~~

生成文件位于 `app/target/aarch64-unknown-linux-gnu/release/openbook-server`。核验目标机器 glibc 兼容性后放入服务模板使用的目录，并保留同版 `app/web` 与 `app/demo`。未在目标设备实测前，不承诺 ARM 性能或兼容性。

## 验收

停服务后完整备份并试恢复数据；验证示例/站内书架、游客与管理员权限、章节、离线功能及旧账号；同一数据目录只允许单写入进程。部署失败时保留新写入，不用旧备份覆盖。
