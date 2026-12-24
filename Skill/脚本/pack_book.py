"""离线打包完整本地标准书稿为 ZIP；不上传、不修改源书、不包含应用个人数据。"""
import argparse
import hashlib
import json
import os
import re
import stat
import unicodedata
import zipfile
from pathlib import Path
from tempfile import TemporaryDirectory, NamedTemporaryFile

from book_layout import valid_version
from book_records import read_chapters, read_json, unique_object
from prepare_book_pr import MIB, safe_path, encode

MAX_ZIP = MAX_FILE = 32 * MIB
MAX_EXPANDED = 160 * MIB
MAX_ENTRIES = 2500  # 包括 manifest.json（与原生本机导入一致）。
MAX_MANIFEST = MIB
IMAGE_SUFFIXES = {".jpg", ".jpeg", ".png", ".webp", ".svg", ".gif", ".avif", ".bmp"}
PRIVATE_KEYS = {"apikey", "accesstoken", "refreshtoken", "token", "password", "secret",
                "clientsecret", "privatekey", "credential", "credentials", "authorization",
                "cookie", "sessiontoken", "githubtoken", "giteetoken", "passwordhash", "clientapikey"}


def path_key(value):
    return unicodedata.normalize('NFC', value).casefold()


def check_metadata(value):
    if isinstance(value, dict):
        for key, item in value.items():
            if re.sub(r"[^a-z]", "", key.casefold()) in PRIVATE_KEYS:
                raise ValueError("书内元数据疑含应用凭据字段；请在独立副本中清理后再打包")
            check_metadata(item)
    elif isinstance(value, list):
        for item in value:
            check_metadata(item)


def ordinary_dir(path):
    if not path.is_dir() or path.is_symlink():
        raise ValueError(f"需要真实目录而不是链接：{path.name}")
    return path


def chapter_files(folder):
    """所有端统一采用小写 .json；不要将其他拼法当作可读数据悄悄漏检。"""
    files = sorted(f for f in folder.iterdir() if f.suffix.lower() == ".json")
    if any(f.suffix != ".json" for f in files):
        raise ValueError(f"章节或继承记录扩展名须为小写 .json：{folder.name}")
    return files


def checked_files(book):
    data = ordinary_dir(book / "数据")
    source = ordinary_dir(data / "原文")
    paths = [data / "项目.json"]
    paths += chapter_files(source)
    editions = {}
    for directory in sorted(data.iterdir()):
        name = directory.name
        if not valid_version(name):
            continue
        if directory.is_symlink():
            raise ValueError(f"不支持链接：{name}")
        if not directory.is_dir():
            continue
        files = chapter_files(directory)
        if files:
            editions[name] = files
            paths += files
    resource = data / "资源"
    if resource.exists() or resource.is_symlink():
        ordinary_dir(resource)
        for root, dirs, files in os.walk(resource, followlinks=False):
            root = Path(root)
            if any((root / d).is_symlink() for d in dirs):
                raise ValueError("资源目录包含链接")
            for name in files:
                if Path(name).suffix.lower() in IMAGE_SUFFIXES:
                    paths.append(root / name)
    # 不递归收集工作、安装、源文件或任意参考目录。
    for rel in ("术语库.json", "进度.md", "参考/本书约定.md"):
        f = data / rel
        if f.exists() or f.is_symlink():
            paths.append(f)
    marker = data / "参考/版本继承"
    if marker.exists() or marker.is_symlink():
        ordinary_dir(marker)
        for f in chapter_files(marker):
            if f.stem in editions:
                paths.append(f)
    return paths, editions


def fingerprint(path, book):
    for parent in (path, *path.parents):
        if parent == book:
            break
        if parent.is_symlink():
            raise ValueError("书稿包含链接，不打包")
    info = path.stat()
    if not stat.S_ISREG(info.st_mode) or not path.resolve().is_relative_to(book):
        raise ValueError("仅允许书内普通文件")
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def copy_one(path, folder, book, expected):
    rel = path.relative_to(book)
    out = folder / rel
    out.parent.mkdir(parents=True, exist_ok=True)
    h = hashlib.sha256()
    total = 0
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    with os.fdopen(os.open(path, flags), "rb") as src, out.open("xb") as dst:
        while chunk := src.read(256 * 1024):
            total += len(chunk)
            if total > expected[2] or total > MAX_FILE:
                raise ValueError(f"打包时文件变化或超限：{rel.as_posix()}")
            h.update(chunk)
            dst.write(chunk)
    if total != expected[2] or fingerprint(path, book) != expected:
        raise ValueError(f"打包期间书稿有变动：{rel.as_posix()}")
    return {"path": rel.as_posix(), "bytes": total, "sha256": h.hexdigest()}


def validate_book(folder, edition_names, files):
    # Python JSON 默认接受 NaN/Infinity，但 Rust/Dart 不接受，避免生成客户端无法打开的包。
    def invalid_constant(_):
        raise ValueError("书稿 JSON 含非标准数值")
    for entry in files:
        rel = entry["path"]
        if rel.endswith(".json"):
            json.loads((folder / rel).read_text(encoding="utf-8-sig"),
                       parse_constant=invalid_constant, object_pairs_hook=unique_object)
    meta = read_json(folder / "数据/项目.json")
    if not isinstance(meta, dict) or not isinstance(meta.get("title"), str) or not meta["title"].strip():
        raise ValueError("需要有效的书目项目.json（至少填写书名）")
    check_metadata(meta)
    term_path = folder / "数据/术语库.json"
    if term_path.exists():
        check_metadata(read_json(term_path))
    notices = []
    chapters = read_chapters(folder, folder / "数据/原文", notices)
    known = {entry["path"] for entry in files}
    if notices or not chapters or any(
        not re.fullmatch(r"[\w-]+", name) or len(name) > 128 or
        not any(row["kind"] != "gap" and (row.get("text", "").strip() or row["kind"] == "figure")
                for row in rows)
        for name, rows in chapters.items()
    ):
        raise ValueError("原文章节未通过阅读验证：" + "；".join(notices[:3]))
    if len({path_key(name) for name in chapters}) != len(chapters):
        raise ValueError("原文章节存在大小写冲突")
    for rows in chapters.values():
        for row in rows:
            if asset := row.get("asset"):
                if not isinstance(asset, str) or asset not in known:
                    raise ValueError("原文章节引用不受支持或未打包的资源")
    for name in edition_names:
        version = folder / "数据" / name
        for path in version.glob("*.json"):
            values = read_json(path)
            if (path.stem not in chapters or not isinstance(values, dict)
                    or not all(isinstance(v, str) for v in values.values())
                    or values.keys() - {b["id"] for b in chapters[path.stem]}):
                raise ValueError(f"译文与对应原文格式不符：{name}/{path.name}")
        marker = folder / "数据/参考/版本继承" / (name + ".json")
        if marker.exists() and not isinstance(read_json(marker), dict):
            raise ValueError(f"版本继承记录格式无效：{name}")
    requested = meta.get("edition")
    if isinstance(requested, str) and requested in edition_names:
        default = requested
    else:
        numeric = [(int(match[1]), name) for name in edition_names
                   if (match := re.fullmatch(r"[vV](\d+)", name))]
        default = max(numeric)[1] if numeric else min(edition_names, default="V1")
    return list(chapters), default


def package_id(book):
    manifest = book / "manifest.json"
    if manifest.exists() or manifest.is_symlink():
        if manifest.is_symlink() or not manifest.is_file() or manifest.stat().st_size > MAX_MANIFEST:
            raise ValueError("原有书稿清单不安全或超过限制")
        old = read_json(manifest)
        key = old.get("id") if isinstance(old, dict) else None
        if isinstance(key, str) and re.fullmatch(r"[A-Za-z0-9_.-]{1,120}", key) and key not in (".", ".."):
            return key
    return "local-" + hashlib.sha256(book.name.encode()).hexdigest()[:32]


def pack(book, out):
    book, out = book.resolve(), out.absolute()
    wrapper = book.name
    if (not safe_path(wrapper) or wrapper != wrapper.strip()
            or re.fullmatch(r"r[a-f0-9]{64}", wrapper, re.I)):
        raise ValueError("书目录名不适合直接离线导入，请先在独立副本中使用普通书名")
    if (not out.name.lower().endswith(".zip") or out.exists() or out.is_symlink()
            or out.resolve().is_relative_to(book) or not out.parent.is_dir()):
        raise ValueError("请指定书目录之外尚不存在的 ZIP 文件（输出目录须已存在）")
    paths, editions = checked_files(book)
    if len(paths) + 1 > MAX_ENTRIES:
        raise ValueError("ZIP 文件数超过 2500（包含清单）")
    seen, spellings, snapshots, total = set(), {}, {}, 0
    for path in paths:
        rel = path.relative_to(book).as_posix()
        if not safe_path(wrapper + "/" + rel) or path_key(rel) in seen:
            raise ValueError("ZIP 含重复或跨平台不兼容路径")
        seen.add(path_key(rel))
        parts = rel.split("/")
        for i in range(1, len(parts) + 1):
            prefix = "/".join(parts[:i])
            if spellings.setdefault(path_key(prefix), prefix) != prefix:
                raise ValueError("ZIP 路径存在大小写不一致的目录")
        info = fingerprint(path, book)
        if info[2] > MAX_FILE:
            raise ValueError(f"单文件超过 32 MiB：{rel}")
        total += info[2]
        if total > MAX_EXPANDED:
            raise ValueError("书文件展开总量超过 160 MiB")
        snapshots[path] = info
    if any(any("/".join(name.split("/")[:i]) in seen for i in range(1,len(name.split("/")))) for name in seen):
        raise ValueError("ZIP 文件名与目录冲突")
    key = package_id(book)
    with TemporaryDirectory() as tmp:
        stage = Path(tmp) / wrapper
        entries = [copy_one(path, stage, book, snapshots[path]) for path in sorted(paths)]
        if any(fingerprint(p, book) != info for p, info in snapshots.items()) or set(checked_files(book)[0]) != set(paths):
            raise ValueError("打包期间原书文件集合或内容发生变化，请完成保存后重试")
        chapters, default = validate_book(stage, editions, entries)
        payload = encode({"schema":1, "id":key, "edition":default, "chapters":chapters,
                          "bytes":total, "files":entries})
        if len(payload) > MAX_MANIFEST or total + len(payload) > MAX_EXPANDED:
            raise ValueError("清单超过 1 MiB 或 ZIP 展开总量超过 160 MiB")
        with NamedTemporaryFile(dir=out.parent, prefix=".openbook-", suffix=".tmp", delete=False) as tmpout:
            temp = Path(tmpout.name)
        try:
            with zipfile.ZipFile(temp, "w", compression=zipfile.ZIP_DEFLATED,
                                 compresslevel=6, allowZip64=False) as archive:
                for entry in entries:
                    rel = entry["path"]
                    # Ignore source filesystem timestamps (including pre-1980) and preserve bytes.
                    info = zipfile.ZipInfo(wrapper + "/" + rel)
                    info.compress_type = zipfile.ZIP_DEFLATED
                    with archive.open(info, "w") as dst:
                        with (stage / rel).open("rb") as src:
                            while chunk := src.read(256 * 1024):
                                dst.write(chunk)
                archive.writestr(wrapper + "/manifest.json", payload)
            if temp.stat().st_size > MAX_ZIP:
                raise ValueError("压缩后超过原生本机导入的 32 MiB 限额")
            with zipfile.ZipFile(temp) as archive:
                if archive.read(wrapper + "/manifest.json") != payload:
                    raise ValueError("ZIP 清单校验失败")
                for entry in entries:
                    h = hashlib.sha256()
                    with archive.open(wrapper + "/" + entry["path"]) as source:
                        while chunk := source.read(256 * 1024):
                            h.update(chunk)  # 读到 EOF 时 zipfile 同时校验 CRC。
                    if h.hexdigest() != entry["sha256"]:
                        raise ValueError("ZIP 成员与清单不符")
            if os.name == "nt":
                temp.rename(out)
            else:
                os.link(temp, out)
        finally:
            temp.unlink(missing_ok=True)
    print(f"已打包本地书：{wrapper}；{len(chapters)} 章，{len(editions)} 个译本，{len(entries)} 个文件")
    print("此 ZIP 含本地书稿资料；未上传、未修改原书，不是个人阅读数据或整机备份。")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("book", type=Path)
    cli.add_argument("--out", type=Path, required=True)
    args = cli.parse_args()
    try:
        pack(args.book, args.out)
    except (ValueError, OSError, TypeError, KeyError, zipfile.BadZipFile, zipfile.LargeZipFile) as exc:
        cli.exit(2, f"未生成 ZIP：{exc}\n")

