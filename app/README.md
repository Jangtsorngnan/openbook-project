# OpenBook Project · 开放书库

把标准章节 JSON 放到独立站点。游客免登录阅读上架书籍，手机默认纯读，电脑默认对照，管理员用一个密码管理上下架、按段修改译文。程序自带原创短文《山谷来信》。本机导入的书、密码和编辑记录保存在 data 目录，不随发布包传播。

## Windows 快速使用

安装 Python 3.11 或以上版本，解压后双击「启动.bat」。缺少依赖时会在本目录建立 .venv 并安装。打开 http://127.0.0.1:8787/ 即可阅读。

若旁边有「书库」工作区，本机启动后默认显示「本机」。书名下切换版本，进入工作台后也能在设置里选底本。原文和译文从项目目录读取，个人修改留在当前浏览器。进入「站内」可看已导入的副本。选择对外监听地址时不会自动加载本机书稿。

1. 双击「设置管理员.bat」，两次输入同一密码，至少 12 个字符。输入时屏幕不回显。重设后旧登录失效。
2. 在书架点「管理员登录」。无需注册。未设密码时只能保留个人改稿，无法更新站内译本。
3. 双击「导入书籍.bat」，给出书目录、译本、正标题和作者。导入的副本默认下架。上架后所有能访问站点的人都可以读取该书原文、所选译本及相关图片。
4. 「工作台」可直接改现译。「段」复制双语整段，「选」复制选文。点「复制」可附上原文或译文。「现、原、底」切换本段，最右边是只读参照区。个人改稿保存在当前浏览器。「···」可导出文字修改，管理员确认「更新站内译文」后写入站内副本。
5. 点现译中的插图，右边展开原图。粘贴图片或拖入图片文件替换，右键点替换图恢复原图。替换仅保存在当前浏览器的个人稿里。书库备份请保留整个 data 目录。

## 从仓库部署

在项目目录执行以下命令。Windows 上可用 python 代替 python3。

~~~sh
python3 -m venv .venv
. .venv/bin/activate
python -m pip install -r requirements.txt
python library.py password
python library.py import
python library.py serve
~~~

也可用 Docker Compose。首次启动自动建立数据卷，未导入书籍时展示示例。

~~~sh
docker compose up -d --build
docker compose exec library python library.py password
~~~

容器内导入时先将单书资料复制到容器内的临时目录，再执行导入命令。

~~~sh
docker compose cp ./demo library:/tmp/example
docker compose exec library python library.py import
~~~

输入路径 /tmp/example，译本 V1。默认只监听主机回环地址。外网部署请用同源 HTTPS 反向代理，关闭公网直连应用端口，确认授权范围后再上架。会话有效期 12 小时，重启服务后重新登录。只运行一个进程。GitHub 负责程序分发，带权限的编辑服务需要 Python 运行环境。


## 本地部署与局域网访问

主程序与书库放到用户目录下，分别命名为 openbook-project 和 openbook-library。在主程序根目录运行以下命令。部署前按设备热点地址调整服务文件，连接热点的设备均能阅读。

~~~sh
python3 -m venv venv
venv/bin/pip install -r app/requirements.txt
mkdir -p ~/.config/systemd/user
cp deploy/openbook.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now openbook.service
~~~

书稿变更用 Git 管理，浏览器里的个人修改仍需导出。 [书籍格式](FORMAT.md) · [Skill](../Skill/SKILL.md)

