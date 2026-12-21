"""本地书库管理入口。"""
import argparse
import getpass
import os
import sys
import time
import urllib.request
import webbrowser

from app import ROOT, BOOKS, DATA, DIRECT, import_book, set_password


def configure():
    pwd = getpass.getpass("管理员新密码（12 至 200 个字符，输入时不显示） ")
    if pwd != getpass.getpass("再输入一次 "):
        raise ValueError("两次密码不一致")
    set_password(pwd)
    print("管理员密码已设置。打开书架，点右上角管理员登录。")


def add():
    from pathlib import Path
    from app import project_info
    import secrets
    source = Path(input("书籍文件夹路径 ").strip().strip('"')).expanduser()
    if not (source/"数据/原文").is_dir():
        raise ValueError("找不到 数据/原文")
    versions = sorted(x.name for x in (source/"数据").iterdir() if x.is_dir() and x.name not in
                      {"原文","资源","源文件","参考","_工作"} and any(x.glob("*.json")))
    print("译本", " / ".join(versions))
    version = input("只导入一个版本，请输入版本名 ").strip()
    if version not in versions:
        raise ValueError("版本无效")
    info = project_info(source)
    title = str(info.get("title") or source.name)
    author = str(info.get("author") or "")
    title = input(f"正标题 [{title}] ").strip() or title
    author = input(f"作者 [{author}] ").strip() or author
    import_book(source, secrets.token_hex(8), title, author, version, start=info.get("start") or "",
                color=len(list(BOOKS.glob("*/book.json"))))
    print("已导入独立副本。登录管理员后可以上架。")


def running(url):
    # 只探测静态首页，不扫描整座书库。
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with client.open(url, timeout=2) as response:
            page = response.read(2048).decode('utf8', errors='ignore')
            return any(f'<title>{name}</title>' in page for name in ('OpenBook Project','开放书库'))
    except OSError:
        return False


def open_shelf(url):
    print("书架地址", url, flush=True)
    try:
        if webbrowser.open_new_tab(url):
            return True
    except (webbrowser.Error, OSError):
        pass
    print("无法自动打开浏览器，请复制上方地址到浏览器。", flush=True)
    return False


def serve(args):
    import uvicorn
    import app as site
    workspace=(ROOT.parent.parent if ROOT.name=="app" else ROOT.parent)/"书库"
    if not DIRECT and args.host in {"127.0.0.1","::1","localhost"}:
        for candidate in (workspace.parent/"openbook-library",workspace,ROOT):
            if (candidate/"Skill/SKILL.md").is_file() or (candidate != ROOT and candidate.is_dir() and any(candidate.glob("*/数据/原文"))):
                site.WORKSPACE=candidate.resolve()
                break
    if not DIRECT and not any(BOOKS.glob("*/book.json")):
        import_book(ROOT/"demo", "sample", "山谷来信", "开放书库", "V1", public=True)
    host = "[::1]" if args.host in {"::", "::1"} else "127.0.0.1"
    url = f"http://{host}:{args.port}/"
    if args.open and running(url):
        print("开放书库已在运行，正在打开书架。", flush=True)
        if not open_shelf(url):
            sys.exit(1)
        if sys.stdin.isatty():
            print("若页面没有出现，请复制上方地址。此窗口将在 10 秒后自动关闭。", flush=True)
            time.sleep(10)
        return

    class LibraryServer(uvicorn.Server):
        async def startup(self, sockets=None):
            await super().startup(sockets=sockets)
            if self.started and args.open:
                print("开放书库已启动。关闭此窗口或按 Ctrl+C 停止服务。", flush=True)
                open_shelf(url)

    config = uvicorn.Config(site.app, proxy_headers=site.WORKSPACE is None,
                            host=args.host, port=args.port, workers=1, access_log=False)
    server = LibraryServer(config)
    server.run()
    if not server.started:
        sys.exit("开放书库启动失败，请查看上方错误。")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("cmd",choices=["serve","password","import"],nargs="?",default="serve")
    parser.add_argument("--host",default="127.0.0.1")
    parser.add_argument("--port",type=int,default=8787)
    parser.add_argument("--open",action="store_true")
    args=parser.parse_args()
    try:
        if args.cmd=="password":
            configure()
        elif args.cmd=="import":
            add()
        else:
            serve(args)
    except (ValueError, OSError) as err:
        sys.exit(str(err))
