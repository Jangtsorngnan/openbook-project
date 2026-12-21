"""本地书库管理入口。"""
import argparse
import getpass
import hashlib
import json
import os
import re
import sys
import time
import urllib.request
import webbrowser
from pathlib import Path

from core.release import VERSION


def configure():
    from app import set_password

    pwd = getpass.getpass("管理员新密码（12 至 200 个字符，输入时不显示） ")
    if pwd != getpass.getpass("再输入一次 "):
        raise ValueError("两次密码不一致")
    set_password(pwd)
    print("管理员密码已设置。打开书架，点右上角管理员登录。")


def add():
    from app import BOOKS, import_book, project_info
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
    report = import_book(source, secrets.token_hex(8), title, author, version, start=info.get("start") or "",
                         color=len(list(BOOKS.glob("*/book.json"))))
    print(title, report["count"], "章")
    for warning in report["warnings"]:
        print(warning)
    print("已导入独立副本。登录管理员后可以上架。")


def batch(manifest, apply=False):
    """逐项校验/导入，单项错误不阻断后续书目。"""
    from app import import_book, project_info

    manifest = Path(manifest).expanduser().resolve()
    entries = json.loads(manifest.read_text("utf-8-sig"))
    if not isinstance(entries,list) or not entries:
        raise ValueError("批量清单必须是非空 JSON 数组")
    items = []
    allowed_fields = {"book_id", "path", "edition", "title", "author", "start", "chapters"}
    for n, entry in enumerate(entries,1):
        try:
            if not isinstance(entry,dict) or set(entry)-allowed_fields:
                raise ValueError("书目应为对象，且只能填写清单支持的字段")
            work_id, raw, edition = (entry.get(k) for k in ("book_id","path","edition"))
            if not isinstance(work_id,str) or not re.fullmatch(r"[a-z0-9-]{1,40}",work_id):
                raise ValueError("book_id 应为 1–40 位小写字母、数字或短横线")
            if not isinstance(raw,str) or not raw.strip() or not isinstance(edition,str) or not edition:
                raise ValueError("请填写 path 和 edition")
            if any(field in entry and not isinstance(entry[field],str) for field in ("title","author","start")):
                raise ValueError("title、author、start 必须是字符串")
            chapters = entry.get("chapters",[])
            if not isinstance(chapters,list) or any(not isinstance(c,str) or not re.fullmatch(r"[\w-]+",c) for c in chapters):
                raise ValueError('chapters 应为章节编号数组，例如 ["C001","C002"]')
            source = (manifest.parent / Path(raw).expanduser()).resolve()
            info = project_info(source)
            title = entry.get("title") or str(info.get("title") or source.name)
            author = entry.get("author", str(info.get("author") or ""))
            start = entry.get("start") or str(info.get("start") or "")
            suffix = hashlib.sha256(edition.encode("utf8")).hexdigest()[:20]
            key = f"{work_id}-{suffix}"
            report = import_book(source,key,title,author,edition,start=start,color=n-1,
                                 dry_run=not apply,work_id=work_id,expected_chapters=chapters)
        except (ValueError,OSError) as err:
            report = dict(status="failed",error=str(err))
        items.append(dict(row=n,**report))
    print(json.dumps(dict(mode="apply" if apply else "preview",items=items),indent=2,ensure_ascii=False))
    return any(item["status"]=="failed" for item in items)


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
    from app import ROOT, BOOKS, DIRECT, import_book

    workspace=(ROOT.parent.parent if ROOT.name=="app" else ROOT.parent)/"书库"
    if args.site_only and DIRECT:
        raise ValueError("站内模式与 OBL_BOOKS_DIR 不能同时使用")
    if not args.site_only and not DIRECT and args.host in {"127.0.0.1","::1","localhost"}:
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
    parser.add_argument("--version", action="version", version=f"OpenBook Project {VERSION}")
    parser.add_argument("cmd",choices=["serve","password","import","batch"],nargs="?",default="serve")
    parser.add_argument("--host",default="127.0.0.1")
    parser.add_argument("--port",type=int,default=8787)
    parser.add_argument("--open",action="store_true")
    parser.add_argument("--site-only",action="store_true",help="仅站内副本，不加载旁边的本机工作稿")
    parser.add_argument("--manifest",help="batch 使用的书目清单 JSON")
    parser.add_argument("--apply",action="store_true",help="batch 写入草稿；默认只做预检")
    args=parser.parse_args()
    try:
        if args.cmd=="password":
            configure()
        elif args.cmd=="import":
            add()
        elif args.cmd=="batch":
            if not args.manifest:
                parser.error("batch 需要 --manifest")
            sys.exit(2 if batch(args.manifest,args.apply) else 0)
        else:
            serve(args)
    except (ValueError, OSError) as err:
        sys.exit(str(err))
