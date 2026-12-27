# Linux 与容器部署

程序与书库数据分开管理；官网只是可重新部署的公共阅读和协作入口，关闭或迁移不影响本机阅读器、独立书库和 Git 投稿。默认构建不启用模型功能、不下载模型。不要让旧版程序或多个服务同时使用同一数据目录。升级前停旧进程并备份完整数据，不迁移或清空书稿、账号和编辑记录。

## 来源与更新

- 程序默认从 [GitHub 主仓](https://github.com/Jangtsorngnan/openbook-project) 获取：在干净的主分支工作树执行 `git pull --ff-only`（或使用对应架构的发行包），随后按下文重新构建。程序升级不更新私人书架，也不覆盖书稿。
- 公共书库入口默认按 GitHub `catalog.json` 获取目录；本机阅读器按需下载指定书籍，离线可读。用户可在来源设置另行添加其他公开 HTTPS 目录（例如 Gitee 的原始 `catalog.json` 或自建服务器），不会因此替换官方来源或自动上传私人书籍。服务器不是本地阅读的前提。
- 以下公开直读服务使用单独的公版书稿检出目录；刷新它与升级程序是不同操作。核对来源和状态后 `git -C ~/openbook-public-library pull --ff-only`，再重启服务核对书架。不要对个人书稿目录运行这条命令。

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

在 `app/` 目录运行。服务名和数据卷名均为 `library`，卷挂载到 `/opt/obl/data`，容器以非 root 用户运行。升级时保留 Compose 项目名以沿用数据卷，先停服务并备份，再重建：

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

下例在主仓根目录执行，按[服务模板](openbook.service)使用 `~/openbook-project` 存程序、`~/openbook-public-library` 存公开书稿、`~/.local/share/openbook-public-demo` 存站点数据。模板关闭 AI，只挂载指定公开书库。若使用其他路径，在启用服务前调整安装副本的 `WorkingDirectory`、`ExecStart`、`OBL_BOOKS_DIR`、`OBL_DATA` 和目录访问限制；不要把私人工作区设为公开源。

按上述示例路径完成构建后，首次安装：

~~~sh
# 已有公共目录时核对其来源和内容，跳过 clone。
git clone https://github.com/Jangtsorngnan/openbook-public-library.git ~/openbook-public-library
mkdir -p ~/.config/systemd/user ~/.local/share/openbook-public-demo
cp deploy/openbook.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now openbook.service
~~~

模板默认回环监听；旧 `OBL_BOOKS_DIR` 直读模式只允许设备自身访问。需要让局域网内的其他设备读取指定书库时，使用下述独立共享模式。直读书库和站内可编辑副本仍是独立模式。

## 局域网设备共享书库

自托管设备可以直接把选定的本地书库作为该站公共书架，手机和其他局域网设备打开站点即可读，不必上传 Git、创建副本或逐本上架。默认自动优先本站，本站失效转 GitHub 或已配置的 Gitee 公共源，Git 失效回本站；双方不可用公共为空。可在「更多」切换远程或自动来源。读者自己的私人书架仍留在其设备；完全失联时，已运行程序或可用的网页壳才可执行回退，不保证首次打开失效站点 URL 能加载网页。官网与普通本机模式不变。

~~~sh
./app/openbook-server serve --host 192.168.1.20 --port 8787 --shared-library-dir /path/to/shared-books
~~~

将 IP 和目录替换为实际值（源码构建可用 `app/target/release/openbook-server`）。共享模式只读，要求绑定明确的 RFC1918 私有 IPv4、同一 `/24` 的直接客户端及准确 Host；不支持所有接口监听或转发代理，不启用服务端管理、AI/语义检索。书目与章节直读不依赖 GitHub。仅选择确实希望同一受信任局域网读者看到的目录；确认防火墙，不将该服务经 FRP、反向代理或路由器端口转发暴露到公网。

使用 systemd 时，在本地覆盖中清除原 `OBL_BOOKS_DIR`，设置 `OBL_SHARED_LIBRARY_DIR`、`OPENBOOK_HOST`，并按实际目录配置 `ReadOnlyPaths`；若旧模板的 `InaccessiblePaths` 恰好挡住这个明确授权的共享目录，只调整必要的本地规则，保留其余私人目录隔离；不可同时设置私人书库路径或 `--site-only`。重启后用另一台局域网设备核对公共书架、章节及图片，访客私人目录不得串入站点公共书库。

<details><summary>从旧公开部署迁移</summary>

先停止旧服务并备份。仅更改远端仓库的可见性不会撤回已经部署的副本。核对 systemd 覆盖配置，确认旧地址不再提供已撤下的书稿，按需清理旧公开副本和代理缓存。

</details>

无互联网但仍连同一局域网时，本站书架和正文不依赖 Git。若书架空白，使用实际绑定 IP 和端口直接访问同站 `/api/books`：200 且 `shared_library:true` 表示共享服务可达（书目空可能为有效空目录），503 表示目录失联；404 检查同网段、监听地址和 Host，连接失败则先检查局域网与证书。私人书库仅来自访问者设备，不清除浏览器数据；若曾选远程源，可在「更多」切回自动。

### 可选 HTTPS（局域网）

需要从共享站点关联访问者设备上的私人文件夹时，可使用浏览器认可的 HTTPS。仅为实际绑定的私网 IP 签发包含该 IP SAN 的证书；证书和私钥必须成对指定，私钥保留在设备的受限目录，不提交 Git。

~~~sh
./app/openbook-server serve --host 192.168.1.20 --port 8788 --shared-library-dir /path/to/shared-books --tls-cert /path/to/server.pem --tls-key /path/to/server-key.pem
~~~

也可在服务环境中成对设置 `OBL_TLS_CERT`、`OBL_TLS_KEY`。HTTPS 仍遵守相同的只读、同网段、准确 Host/Origin 及拒绝转发请求限制。局域网 IP 一般不可申请公信 CA 证书；若使用私有 CA，由访问设备的使用者明确核对并信任证书，不要绕过浏览器提示。先用独立端口验收并保留旧 HTTP 地址，以免旧浏览器缓存、进度、草稿和私人目录授权无法访问（HTTP 与 HTTPS 属于不同来源）。支持文件夹选择的浏览器需重新授权；其他浏览器可解压书籍包后用本机阅读器打开。HTTP 与 HTTPS 并行时各用独立的数据目录。

## 低功耗 ARM 设备

在设备上确认 `uname -m`、`getconf LONG_BIT` 和 libc。64 位 ARM GNU/Linux 通常使用 `aarch64-unknown-linux-gnu`；32 位 Linux ARM 则需按实际 ABI 选择对应目标。Android/Termux 与普通 GNU/Linux 的 ABI 不同，不能混用二进制。可优先在同架构机器本地构建；例如 64 位 ARM GNU/Linux 交叉编译时（需先安装匹配 sysroot 和链接器）：

~~~sh
rustup target add aarch64-unknown-linux-gnu
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc cargo build --manifest-path app/Cargo.toml --locked --release --no-default-features --target aarch64-unknown-linux-gnu
~~~

生成文件位于 `app/target/aarch64-unknown-linux-gnu/release/openbook-server`。核验目标机器 glibc 兼容性后放入服务模板使用的目录，并保留同版 `app/web` 与 `app/demo`。未在目标设备实测前，不承诺 ARM 性能或兼容性。

## 验收

停服务后完整备份并试恢复数据；验证示例/站内书架、游客与管理员权限、章节、离线功能及旧账号；同一数据目录只允许单写入进程。部署失败时保留新写入，不用旧备份覆盖。

## 可选：同步官方公版书库到 Gitee

如果仓库提供「仓库镜像管理」，可在 Gitee 设置 Pull 镜像，选择 GitHub 上的 `openbook-public-library`，开启「自动从 GitHub 同步仓库」。镜像会同步分支、标签和提交历史，应使用专门的镜像仓库。[Gitee 镜像配置说明](https://help.gitee.com/repository/settings/sync-between-gitee-github)

GitHub 的公版书库是上游；官网、Gitee 和这项维护工具都不是阅读、独立部署或投稿的前置条件。需要国内镜像时，维护者先在 Gitee 准备一个自己有权维护的**空公共仓库**（不初始化 README），然后在主程序仓库根目录运行（Python 3.9+、Git）：

~~~sh
python3 tools/mirror_public_library.py --target https://gitee.com/OWNER/REPO.git
# 核对仓名、公版书数量和提交后，才实际快进：
python3 tools/mirror_public_library.py --target https://gitee.com/OWNER/REPO.git --apply
~~~

只同步固定官方公版仓的 `main` 及其可达历史，不同步其他分支、标签或私人书架。已撤下的文件可能仍存在于历史中；首次同步前维护者须另行审核可达历史。工具先匿名确认两仓公开，再核对当前 `main` 提交的目录、单书清单、文件路径、大小和 SHA-256，不审核旧提交或版权；校验失败、目标有独立改动或网络异常时不强推。不改官网、设备的默认订阅或缓存；如需启用镜像，在书库来源中添加经测试可访问的 Gitee 目录地址。此操作不创建仓库或定时任务。推送凭据用本机 Git 凭据管理器或部署环境提供，不要写在 URL、脚本或仓库中。断网时若推送结果不明，重新预检核对目标提交。

离线验收：`python3 -m unittest discover -s tools -p test_mirror_public_library.py`。
