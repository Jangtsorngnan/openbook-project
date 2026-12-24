"""基于目标书库的 Git HEAD 生成一份新书投稿补丁。只写本地，不暂存、提交或联网。"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from book_records import read_chapters, read_json, unique_object
from publish_book import export
from book_metadata import catalog_description

MIB = 1024 * 1024


def git(repo, *args, stdout=subprocess.PIPE):
    # Use the named checkout, never an enclosing process's index/worktree.
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
               GIT_ATTR_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0")
    return subprocess.run(["git", "-C", str(repo), "-c", "core.autocrlf=false", *args],
                          env=env, check=True, stdout=stdout).stdout


def safe_path(name):
    parts = name.split("/")
    return len(name.encode()) <= 600 and len(parts) <= 12 and all(
        p and not p.startswith(".") and not p.endswith((".", " ")) and len(p.encode()) <= 180
        and not any(ord(c) < 32 or ord(c) == 127 or c in '<>:"\\|?*%#' for c in p)
        and not re.fullmatch(r"CON|PRN|AUX|NUL|(?:COM|LPT)[1-9¹²³]", p.split(".")[0].rstrip(), re.I)
        for p in parts)


def encode(obj):
    return (json.dumps(obj, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode()


def entry(folder, key, edition):
    data = folder / "数据"
    notices = []
    chapters = read_chapters(folder, data / "原文", notices)
    if notices or any(not re.fullmatch(r"[\w-]+", c)
                      or not any(row.get("text", "").strip() or row["kind"] == "figure" for row in rows if row["kind"] != "gap")
                      for c, rows in chapters.items()):
        raise ValueError("章节未通过阅读检查：" + "；".join(notices[:4]))
    files, paths, total = [], set(), 0
    for f in sorted(p for p in data.rglob("*") if p.is_file()):
        rel = f.relative_to(folder).as_posix()
        size = f.stat().st_size
        if not safe_path(rel) or rel.casefold() in paths:
            raise ValueError("重复或不兼容的文件路径：" + rel)
        if size > 32*MIB or total + size > 160*MIB or len(files) >= 2500:
            raise ValueError("超出公开书库文件大小或数量限制")
        paths.add(rel.casefold())
        total += size
        files.append(dict(path=rel, bytes=size, sha256=hashlib.sha256(f.read_bytes()).hexdigest()))
    manifest = encode(dict(schema=1, id=key, edition=edition, chapters=list(chapters), bytes=total, files=files))
    if len(manifest) > MIB:
        raise ValueError("单书清单超过 1 MiB")
    (folder / "manifest.json").write_bytes(manifest)
    meta = read_json(data / "项目.json")
    if (any(len(meta[k].encode()) > 480 for k in ("title","author")) or len(meta["public_tags"]) > 80
            or any(len(t.encode()) > 160 for t in meta["public_tags"])):
        raise ValueError("书名、作者或标签超出公开目录长度限制")
    result = dict(id=key, path=key, title=meta["title"], author=meta["author"], edition=edition,
                  tags=meta["public_tags"], bytes=total, chapter_count=len(chapters),
                  translation_languages=[meta["target_language"]] if meta.get("target_language") else [],
                  locator=dict(kind="repo-relative", manifest=f"{key}/manifest.json",
                               sha256=hashlib.sha256(manifest).hexdigest()))
    result.update({k: meta[k] for k in ("source_language", "target_language", "edition_languages") if k in meta})
    if summary := catalog_description(meta):
        result["description"] = summary
    return result


def prepare(book, repo, key, edition, rights, patch):
    repo, book, patch = repo.resolve(), book.resolve(), patch.absolute()
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", key) or not safe_path(key):
        raise ValueError("请使用 1–64 位小写 ASCII 字母、数字、连字符或下划线作为新书 ID")
    if patch.exists() or any(patch.resolve().is_relative_to(p) for p in (book, repo)):
        raise ValueError("请在工作稿和目标书库之外选择一个尚不存在的补丁文件")
    if Path(os.fsdecode(git(repo,"rev-parse","--show-toplevel")).strip()).resolve() != repo:
        raise ValueError("--repo 必须指向目标 Git 书库根目录")
    head = git(repo, "rev-parse", "--verify", "HEAD").decode().strip()
    top = [s.casefold() for s in git(repo, "ls-tree","-z","--name-only",head).decode().split("\0") if s]
    if key in top or (repo / key).exists():
        raise ValueError("书目录名称已占用；本命令只准备新增书目，不覆盖任何已有条目")
    if int(git(repo, "cat-file", "-s", head+":catalog.json")) > 4*MIB:
        raise ValueError("书库目录超过 4 MiB")
    raw = git(repo, "show", head+":catalog.json")
    catalog = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_object)
    books = catalog["books"]
    if catalog["schema"] != 1 or not isinstance(books, list) or len(books) >= 10000:
        raise ValueError("目标不是可追加的 schema 1 书库目录")
    if any(b["id"].casefold() == key or b["path"].split("/")[0].casefold() == key for b in books):
        raise ValueError("书目 ID 或书路径已在目录登记")
    if rights.stat().st_size > 32*1024:
        raise ValueError("来源与授权说明应不超过 32 KiB")
    notice = rights.read_text(encoding="utf-8-sig").strip()
    if not notice or "\x00" in notice:
        raise ValueError("需提供准备公开的来源和权利说明")
    with TemporaryDirectory() as tmp:
        stage = Path(tmp)
        git(stage, "init", "-q")
        cat = stage / "catalog.json"
        cat.write_bytes(raw)
        git(stage, "add", "-f", "--", "catalog.json")
        base = git(stage,"write-tree").decode().strip()
        folder = stage / key
        export(book, edition, folder)
        books.append(entry(folder, key, edition))
        payload = encode(catalog)
        if len(payload) > 4*MIB:
            raise ValueError("追加后的目录超过 4 MiB")
        cat.write_bytes(payload)
        # The manifest hashes raw bytes; do not rewrite reviewed files on Windows checkouts.
        (folder / ".gitattributes").write_bytes(b"* -text\n")
        (folder / "RIGHTS.md").write_bytes((notice+"\n").encode())
        git(stage, "add", "-f", "--", "catalog.json", key)
        diff = stage / "prepared.patch"
        with diff.open("wb") as stream:
            git(stage, "diff", "--cached", "--binary", "--full-index", "--no-ext-diff", "--no-textconv", base, stdout=stream)
        with diff.open("rb") as src, patch.open("xb") as dst:
            try:
                shutil.copyfileobj(src, dst)
            except OSError:
                dst.close()
                patch.unlink()
                raise
    print(f"目标书库：{repo.name} @ {head[:12]}；新书：{key}；投稿补丁：{patch.name}")
    print("请在这个书库的投稿分支预览并应用补丁；未暂存、未提交、未联网。")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("book", type=Path, help="本地工作稿所在的书目录")
    p.add_argument("--repo", type=Path, required=True, help="含已提交 catalog.json 的目标书库工作区")
    p.add_argument("--id", required=True, help="在目标库尚未使用的稳定新书 ID")
    p.add_argument("--edition", required=True)
    p.add_argument("--rights", required=True, type=Path, help="将随投稿公开的来源及授权说明（UTF-8）")
    p.add_argument("--patch", required=True, type=Path, help="工作区外未使用的补丁路径")
    a = p.parse_args()
    try:
        prepare(a.book, a.repo, a.id, a.edition, a.rights, a.patch)
    except (ValueError, TypeError, OSError, KeyError, AttributeError, subprocess.CalledProcessError) as exc:
        p.exit(2, f"未生成投稿补丁：{exc}\n")
