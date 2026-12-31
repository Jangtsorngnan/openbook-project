"""预检并可选择把官方公版书库 main 快进到指定的 Gitee 公共镜像。"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.request import HTTPRedirectHandler, Request, build_opener

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "Skill" / "脚本"))
from book_layout import valid_version, edition_language
from book_records import unique_object
from prepare_book_pr import MIB, safe_path

SOURCE = "https://github.com/Jangtsorngnan/openbook-public-library.git"
TARGET = r"https://gitee\.com/([A-Za-z0-9][A-Za-z0-9_-]*)/([A-Za-z0-9][A-Za-z0-9_.-]*)\.git"
MAIN = "refs/heads/main"


class MirrorError(ValueError):
    """Fixed diagnostic safe to display; never carries remote output or credentials."""


def require(ok, reason):
    if not ok:
        raise MirrorError(reason)


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def require_public(api, name):
    # Anonymous metadata check: never send Git credentials or follow redirects.
    req = Request(api, headers={"User-Agent": "OpenBook-Public-Mirror"})
    with build_opener(NoRedirect).open(req, timeout=20) as resp:
        info = json.loads(resp.read(128 * 1024))
    require(info.get("private") is False and info.get("full_name", "").casefold() == name.casefold(),
            "未确认仓库公开且名称相符")


def endpoints(target):
    m = re.fullmatch(TARGET, target)
    require(m and not m[2].endswith("."), "目标必须为完整公开 Gitee HTTPS 仓库地址，不含凭据或参数")
    source_name = SOURCE.split("github.com/")[1][:-4]
    target_name = f"{m[1]}/{m[2]}"
    require_public(f"https://api.github.com/repos/{source_name}", source_name)
    require_public(f"https://gitee.com/api/v5/repos/{target_name}", target_name)
    return SOURCE, target


def git(repo, *args, protocol="https"):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_") or k == "GIT_ASKPASS"}
    env.update(GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL=protocol)
    proc = subprocess.run(["git", "-C", str(repo), "-c", "http.followRedirects=false",
                           "-c", f"core.hooksPath={os.devnull}", *args],
                          capture_output=True, env=env, timeout=600)
    # git/credential helpers can include sensitive details in error text.
    require(proc.returncode == 0, f"Git {args[0]} 失败；核对网络、读取权限、分支状态和凭据")
    return proc.stdout


def validate(repo, head):
    entries = {}
    for line in git(repo, "ls-tree", "-rlz", head).split(b"\0"):
        if not line:
            continue
        meta, raw = line.split(b"\t", 1)
        mode, kind, oid, size = meta.split()
        require(mode == b"100644" and kind == b"blob", "书库只能含普通非可执行文件")
        entries[raw.decode()] = oid.decode(), int(size)

    allowed = {"README.md", "RIGHTS.md", "LICENSE", "LICENSE.md", ".gitattributes"}
    def blob(path, limit, digest=None, size=None):
        require(path in entries, "缺失清单或书稿文件")
        oid, length = entries[path]
        require(length <= limit and (size is None or type(size) is int and size == length),
                "清单文件大小不符或超限")
        data = git(repo, "cat-file", "blob", oid)
        if digest is not None:
            require(isinstance(digest, str) and re.fullmatch(r"[a-fA-F0-9]{64}", digest)
                    and hashlib.sha256(data).hexdigest() == digest.lower(), "SHA-256 不符")
        allowed.add(path)
        return data

    def document(data):
        return json.loads(data.decode("utf-8"), object_pairs_hook=unique_object)

    catalog = document(blob("catalog.json", 4*MIB))
    books = catalog["books"]
    require(type(catalog["schema"]) is int and catalog["schema"] == 1
            and isinstance(books, list) and 0 < len(books) <= 10000, "目录版本或数量无效")
    ids, dirs = set(), set()
    for b in books:
        key, folder, loc = b["id"], b["path"], b["locator"]
        require(re.fullmatch(r"[a-zA-Z0-9_.-]{1,120}", key) and key not in {".", ".."}
                and key.casefold() not in ids and safe_path(folder) and folder.casefold() not in dirs
                and isinstance(b["title"], str) and b["title"].strip()
                and all(isinstance(v, str) and len(v.encode()) <= 480
                        for v in (b["title"], b.get("author", ""), b.get("title_original", "")))
                and isinstance(b.get("tags", []), list) and len(b.get("tags", [])) <= 80
                and all(isinstance(t, str) and len(t.encode()) <= 160 for t in b.get("tags", []))
                and isinstance(b.get("translation_languages", []), list) and len(b.get("translation_languages", [])) <= 50
                and all(isinstance(t, str) for t in b.get("translation_languages", []))
                and type(b["bytes"]) is int and 0 <= b["bytes"] <= 160*MIB
                and isinstance(loc["sha256"], str)
                and loc["kind"] == "repo-relative" and loc["manifest"] == f"{folder}/manifest.json",
                "书目、路径或定位信息无效")
        ids.add(key.casefold())
        dirs.add(folder.casefold())
        man = document(blob(loc["manifest"], MIB, loc["sha256"]))
        fs, ch = man["files"], man["chapters"]
        require(type(man["schema"]) is int and man["schema"] == 1 and man["id"] == key
                and type(man["bytes"]) is int and man["bytes"] == b["bytes"]
                and safe_path(man["edition"]) and "/" not in man["edition"]
                and isinstance(fs, list) and 0 < len(fs) <= 2500
                and isinstance(ch, list) and 0 < len(ch) <= 2500, "书目与单书清单不一致")
        paths, exact_paths, total = set(), set(), 0
        metadata = None
        for f in fs:
            p = f["path"]
            require(safe_path(p) and p.startswith("数据/") and p.casefold() not in paths,
                    "书稿路径无效或重复")
            require(type(f["bytes"]) is int and 0 <= f["bytes"] <= 32*MIB and
                    isinstance(f["sha256"], str), "文件大小或摘要无效")
            total += f["bytes"]
            require(total <= b["bytes"], "书目总大小不符")
            payload = blob(f"{folder}/{p}", 32*MIB, f["sha256"], f["bytes"])
            if p == "数据/项目.json":
                metadata = document(payload)
            exact_paths.add(p)
            paths.add(p.casefold())
        require(total == b["bytes"] and len({c.casefold() for c in ch}) == len(ch)
                and all(re.fullmatch(r"[\w-]+", c) and f"{folder}/数据/原文/{c}.json" in allowed
                        for c in ch), "章节或书目总大小不符")
        allowed.update([f"{folder}/RIGHTS.md", f"{folder}/.gitattributes"])
        # Appended translations record one separate rights notice outside the manifest.
        # Only admit a notice for an exact edition in hashed metadata and actual chapters.
        if isinstance(metadata, dict) and isinstance(metadata.get("edition_languages"), dict):
            for edition in metadata["edition_languages"]:
                notice = f"{folder}/RIGHTS/{edition}.md"
                if notice not in entries:
                    continue
                base = f"数据/译文/{edition_language(metadata, edition) or 'und'}/{edition}"
                require(valid_version(edition) and safe_path(edition) and "/" not in edition
                        and safe_path(f"RIGHTS/{edition}.md")
                        and all(f"{base}/{chapter}.json" in exact_paths for chapter in ch),
                        "版次授权说明不对应清单中的完整译本")
                raw = blob(notice, 32*1024)
                require(raw.decode("utf-8-sig").strip() and b"\x00" not in raw,
                        "版次授权说明无效")
    require(entries.keys() <= allowed, "含清单外文件，请先审核公版仓库")
    return len(books)


def sync(source, target, apply, *, protocol="https"):
    with tempfile.TemporaryDirectory() as wd:
        def g(*args):
            return git(wd, *args, protocol=protocol)
        g("init", "--bare", "--template=", "-q")
        for name, url in (("official", source), ("domestic", target)):
            g("remote", "add", name, url)
            for options in ((), ("--push",)):
                require(g("remote", "get-url", *options, "--all", name).decode().splitlines() == [url],
                        "拒绝本机 Git 改写源或目标 URL")
        g("fetch", "--no-tags", "official", f"{MAIN}:refs/check/source")
        head = g("rev-parse", "refs/check/source").decode().strip()
        count = validate(wd, head)
        refs = dict((ref, sha) for sha, ref in (line.split() for line in g("ls-remote", "--refs", "domestic").splitlines()))
        require(not refs or MAIN.encode() in refs, "目标不是空仓且没有 main，拒绝推送")
        if refs:
            g("fetch", "--no-tags", "domestic", f"{MAIN}:refs/check/target")
            old = g("rev-parse", "refs/check/target").decode().strip()
            if old == head:
                return f"已一致：{head[:12]}（{count} 本）"
            require(g("merge-base", old, head).decode().strip() == old, "目标已分叉或领先，拒绝推送")
        if apply:
            g("push", "--no-follow-tags", "--recurse-submodules=no", "domestic", f"{head}:{MAIN}")
        return f"{'已同步' if apply else '仅预检，未推送'}：{head[:12]}（{count} 本）"


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    p.add_argument("--target", required=True, help="已核对且具备维护权限的 Gitee 公共仓库 HTTPS .git 地址")
    p.add_argument("--apply", action="store_true", help="校验通过后仅快进 main")
    a = p.parse_args(argv)
    try:
        print(sync(*endpoints(a.target), a.apply))
    except (ValueError, OSError, TypeError, AttributeError, KeyError, TimeoutError, subprocess.TimeoutExpired) as exc:
        # Do not expose remote responses, URLs with private parameters or authentication details.
        print(str(exc) if isinstance(exc, MirrorError)
              else "未完成：仓库公开性、Git 访问或书库格式未通过检查。", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
