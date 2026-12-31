"""基于目标书库的 Git HEAD 生成新书或已有书的完整新译本补丁。只写本地，不暂存、提交或联网。"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from book_records import read_chapters, read_json, unique_object, NOTE_REF, TRANSLATABLE
from book_layout import normalize_language, edition_language, versions, version_dir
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


def entry(folder, key, edition, book_path=None):
    book_path = book_path or key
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
    languages = []
    for version, directory in versions(folder):
        language = edition_language(meta, version)
        if language and language not in languages and any(
            any(row["kind"] in TRANSLATABLE and isinstance(values.get(row["id"]), str)
                and values[row["id"]].strip() for row in chapters[f.stem])
            for f in directory.glob("*.json") if f.stem in chapters
            for values in [read_json(f)] if isinstance(values, dict)
        ):
            languages.append(language)
    result = dict(id=key, path=book_path, title=meta["title"], author=meta["author"], edition=edition,
                  tags=meta["public_tags"], bytes=total, chapter_count=len(chapters),
                  translation_languages=languages,
                  locator=dict(kind="repo-relative", manifest=f"{book_path}/manifest.json",
                               sha256=hashlib.sha256(manifest).hexdigest()))
    result.update({k: meta[k] for k in ("source_language", "target_language", "edition_languages") if k in meta})
    if summary := catalog_description(meta):
        result["description"] = summary
    return result


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def committed_blob(repo, head, path, limit):
    spec = head + ":" + path
    size = int(git(repo, "cat-file", "-s", spec))
    if size > limit:
        raise ValueError("已发布文件超出大小限制：" + path)
    raw = git(repo, "show", spec)
    if len(raw) != size:
        raise ValueError("读取 Git 文件长度不符：" + path)
    return raw


def restore_public_book(repo, head, folder, book):
    """从确切 HEAD 还原受清单约束的原书，不读目标的未提交工作区。"""
    path, locator = book["path"], book["locator"]
    if not safe_path(path) or locator["kind"] != "repo-relative" or locator["manifest"] != f"{path}/manifest.json":
        raise ValueError("已登记的书路径或清单无效")
    tree, folded = {}, set()
    for item in git(repo, "ls-tree", "-r", "-z", head, "--", path).split(b"\0"):
        if not item:
            continue
        header, full = item.split(b"\t", 1)
        mode, kind, _ = header.decode().split()
        name = full.decode().removeprefix(path + "/")
        if mode not in ("100644", "100755") or kind != "blob" or not safe_path(name):
            # 已有 Git 属性文件是普通文件，路径白名单的点号例外。
            if not (mode in ("100644", "100755") and kind == "blob" and name == ".gitattributes"):
                raise ValueError("目标书含不受支持的 Git 路径：" + name)
        if name.casefold() in folded:
            raise ValueError("目标书含大小写冲突路径")
        folded.add(name.casefold())
        tree[name] = full.decode()
    raw = committed_blob(repo, head, locator["manifest"], MIB)
    if "manifest.json" not in tree or digest(raw) != locator["sha256"]:
        raise ValueError("已发布清单与目录校验不符")
    manifest = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_object)
    files = manifest["files"]
    if (manifest["schema"] != 1 or manifest["id"] != book["id"]
            or manifest["bytes"] != book["bytes"] or not isinstance(files, list)
            or not 0 < len(files) <= 2500):
        raise ValueError("已发布清单结构与目录不符")
    total, seen = 0, set()
    for item in files:
        name = item["path"]
        if (not safe_path(name) or not name.startswith("数据/") or name not in tree
                or name.casefold() in seen or type(item["bytes"]) is not int
                or not 0 <= item["bytes"] <= 32*MIB):
            raise ValueError("已发布清单含无效或重复文件")
        seen.add(name.casefold())
        total += item["bytes"]
        if total > 160*MIB:
            raise ValueError("已发布书超出大小限制")
        body = committed_blob(repo, head, tree[name], 32*MIB)
        if len(body) != item["bytes"] or digest(body) != item["sha256"]:
            raise ValueError("已发布文件校验不符：" + name)
        dest = folder / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(body)
    if total != manifest["bytes"] or {n.casefold() for n in tree if n.startswith("数据/")} != seen:
        raise ValueError("已发布书文件集合或总大小与清单不符")
    (folder / "manifest.json").write_bytes(raw)
    if ".gitattributes" in tree:
        (folder / ".gitattributes").write_bytes(committed_blob(repo, head, tree[".gitattributes"], 32*1024))
    return manifest, tree


def append_edition(folder, draft, edition, notice, tree, default):
    """只复制审查过的新译文，不从新投稿复制或覆盖旧版任何底本、资源或书目字段。"""
    old_data, new_data = folder / "数据", draft / "数据"
    old_meta, new_meta = read_json(old_data / "项目.json"), read_json(new_data / "项目.json")
    previous_versions = [name for name, _ in versions(folder)]
    previous = {name.casefold() for name in previous_versions}
    existing = old_meta.get("edition_languages", {})
    old_details = old_meta.get("edition_metadata", {})
    if not isinstance(existing, dict) or not isinstance(old_details, dict):
        raise ValueError("现有译本元数据格式无效")
    marker = old_data / "参考" / "版本继承" / (edition + ".json")
    rights_name = f"RIGHTS/{edition}.md"
    if (not safe_path(edition) or edition.casefold() in previous
            or any(edition.casefold() == k.casefold() for k in (*existing, *old_details))
            or any(n.casefold() in ("rights", rights_name.casefold())
                   or (n.startswith("数据/译文/") and n.split("/")[3:4] == [edition])
                   or n.casefold() == marker.relative_to(folder).as_posix().casefold()
                   for n in tree)):
        raise ValueError("译本或版次授权路径已存在；不得覆盖")
    language = edition_language(new_meta, edition)
    if not language:
        raise ValueError("补充完整新译本必须填写目标语言")
    # 向旧数字版之前插入同语版会改变其缺段回退链，违反旧版不变承诺。
    if number := re.fullmatch(r"[vV]([0-9]+)", edition):
        if any((n := re.fullmatch(r"[vV]([0-9]+)", old)) and int(n[1]) >= int(number[1])
               and edition_language(old_meta, old) == language for old in previous_versions):
            raise ValueError("新数字译本须晚于已有同语数字版，或使用独立命名版")
    old_source = normalize_language(old_meta.get("source_language"))
    new_source = normalize_language(new_meta.get("source_language"))
    if old_source and new_source != old_source:
        raise ValueError("新译本原文语言与目标原书不符")
    old_notices, new_notices = [], []
    old = read_chapters(folder, old_data / "原文", old_notices)
    new = read_chapters(draft, new_data / "原文", new_notices)
    if old_notices or new_notices or list(old) != list(new):
        raise ValueError("新译本必须完整对应现有原文章节")
    for chapter, rows in old.items():
        # 忽略定位页码、JSON 排版及私有字段；正文、顺序、段号、结构、原图必须一致。
        signature = lambda b: tuple(b.get(k) for k in ("id", "kind", "text", "level", "asset"))
        if [signature(b) for b in rows] != [signature(b) for b in new[chapter]]:
            raise ValueError("新译本原文和现有底本不符：" + chapter)
        for row in rows:
            if asset := row.get("asset"):
                if not safe_path(asset) or (folder / asset).read_bytes() != (draft / asset).read_bytes():
                    raise ValueError("新译本图片与原书不符：" + asset)
        translation = read_json(version_dir(draft, edition) / (chapter + ".json"))
        needed = {b["id"]: b["text"] for b in rows if b["kind"] in TRANSLATABLE}
        if (not isinstance(translation, dict) or any(
                not isinstance(translation.get(bid), str) or not translation[bid].strip()
                or NOTE_REF.findall(translation[bid]) != NOTE_REF.findall(body)
                for bid, body in needed.items()
        )):
            raise ValueError("完整译本含未译或注码不匹配段落：" + chapter)
    # 完整译本是独立快照，之后清空某段不得从旧译本回退。
    shutil.copytree(version_dir(draft, edition), old_data / "译文" / language / edition)
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.write_bytes(encode({"base": "source", "pending": {}}))
    old_meta["edition_languages"] = dict(existing, **{edition: language})
    # 旧书无显式默认版时，读者按最新数字版选择；追加前固定原清单默认版。
    if not old_meta.get("edition"):
        old_meta["edition"] = default
    if edition in new_meta.get("edition_metadata", {}):
        old_meta["edition_metadata"] = dict(old_details, **{edition: new_meta["edition_metadata"][edition]})
    (old_data / "项目.json").write_bytes(encode(old_meta))
    path = folder / rights_name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes((notice + "\n").encode())


def prepare(book, repo, key, edition, rights, patch, append=False):

    repo, book, patch = repo.resolve(), book.resolve(), patch.absolute()
    if append:
        if not re.fullmatch(r"[A-Za-z0-9_.-]{1,120}", key) or key in (".", ".."):
            raise ValueError("请使用已登记的确切书目 ID")
    elif not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", key) or not safe_path(key):
        raise ValueError("请使用 1–64 位小写 ASCII 字母、数字、连字符或下划线作为新书 ID")
    if patch.exists() or any(patch.resolve().is_relative_to(p) for p in (book, repo)):
        raise ValueError("请在工作稿和目标书库之外选择一个尚不存在的补丁文件")
    if Path(os.fsdecode(git(repo,"rev-parse","--show-toplevel")).strip()).resolve() != repo:
        raise ValueError("--repo 必须指向目标 Git 书库根目录")
    head = git(repo, "rev-parse", "--verify", "HEAD").decode().strip()
    top = [s.casefold() for s in git(repo, "ls-tree","-z","--name-only",head).decode().split("\0") if s]
    if not append and (key in top or (repo / key).exists()):
        raise ValueError("书目录名称已占用；本命令只准备新增书目，不覆盖任何已有条目")
    if int(git(repo, "cat-file", "-s", head+":catalog.json")) > 4*MIB:
        raise ValueError("书库目录超过 4 MiB")
    raw = git(repo, "show", head+":catalog.json")
    catalog = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_object)
    books = catalog["books"]
    if catalog["schema"] != 1 or not isinstance(books, list) or len(books) > 10000 or (not append and len(books) == 10000):
        raise ValueError("目标不是可追加的 schema 1 书库目录")
    if not append and any(b["id"].casefold() == key or b["path"].split("/")[0].casefold() == key for b in books):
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
        if append:
            matches = [b for b in books if b["id"].casefold() == key.casefold()]
            if len(matches) != 1 or matches[0]["id"] != key:
                raise ValueError("追加译本须指定唯一已登记的确切书目 ID")
            selected = matches[0]
            book_path = selected["path"]
            if not safe_path(book_path) or any(b is not selected and b["path"].casefold() == book_path.casefold() for b in books):
                raise ValueError("目标书路径无效或重复")
            folder = stage / book_path
            manifest, tree = restore_public_book(repo, head, folder, selected)
            git(stage, "add", "-f", "--", "catalog.json", book_path)
            base = git(stage, "write-tree").decode().strip()
            for name in ("catalog.json", f"{book_path}/manifest.json", f"{book_path}/数据/项目.json"):
                if git(stage, "show", base + ":" + name) != (stage / name).read_bytes():
                    raise ValueError("目标数据被 Git 属性转换，不能安全生成补丁：" + name)
            with TemporaryDirectory() as payload_dir:
                draft = Path(payload_dir) / "new-edition"
                export(book, edition, draft)
                append_edition(folder, draft, edition, notice, tree, manifest["edition"])
            refreshed = entry(folder, key, manifest["edition"], book_path)
            if read_json(folder / "manifest.json")["chapters"] != manifest["chapters"]:
                raise ValueError("旧章节次序与新清单不一致")
            # 已有语种保持展示顺序；只追加实际可读的目标语言。
            languages = refreshed["translation_languages"]
            refreshed["translation_languages"] = list(dict.fromkeys(
                [v for v in selected.get("translation_languages", []) if v in languages] + languages))
            for k in ("bytes", "translation_languages", "edition_languages", "locator"):
                selected[k] = refreshed[k]
        else:
            git(stage, "add", "-f", "--", "catalog.json")
            base = git(stage,"write-tree").decode().strip()
            folder = stage / key
            export(book, edition, folder)
            books.append(entry(folder, key, edition))
            book_path = key
        payload = encode(catalog)
        if len(payload) > 4*MIB:
            raise ValueError("追加后的目录超过 4 MiB")
        cat.write_bytes(payload)
        # The manifest hashes raw bytes; do not rewrite reviewed files on Windows checkouts.
        if not append:
            (folder / ".gitattributes").write_bytes(b"* -text\n")
            (folder / "RIGHTS.md").write_bytes((notice+"\n").encode())
            git(stage, "add", "-f", "--", "catalog.json", book_path)
        else:
            # 原已发布文件不重新暂存；只更新清单、元数据及明确追加的版次。
            git(stage, "add", "-f", "--", "catalog.json", f"{book_path}/manifest.json",
                f"{book_path}/数据/项目.json", version_dir(folder, edition).relative_to(stage).as_posix(),
                f"{book_path}/数据/参考/版本继承/{edition}.json", f"{book_path}/RIGHTS/{edition}.md")
        if append:
            # 校验 Git 索引里即将提交的字节与清单声明一致，而非只查工作区。
            for name in ("catalog.json", f"{book_path}/manifest.json", f"{book_path}/数据/项目.json",
                         f"{book_path}/数据/参考/版本继承/{edition}.json",
                         *[f.relative_to(stage).as_posix() for f in version_dir(folder, edition).glob("*.json")]):
                if git(stage, "show", ":" + name) != (stage / name).read_bytes():
                    raise ValueError("Git 属性转换将破坏清单校验：" + name)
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
    print(f"目标书库：{repo.name} @ {head}；{key} / {edition}；投稿补丁：{patch.name}")
    print("应用补丁前核对目标投稿分支 HEAD 与上述完整提交一致；不一致须重新生成补丁。未暂存、未提交、未联网。")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("book", type=Path, help="本地工作稿所在的书目录")
    p.add_argument("--repo", type=Path, required=True, help="含已提交 catalog.json 的目标书库工作区")
    p.add_argument("--id", required=True, help="新书 ID；追加译本时为已登记书目的确切 ID")
    p.add_argument("--edition", required=True)
    p.add_argument("--append-edition", action="store_true", help="给已有确切书目 ID 追加完整的新译本，不覆盖")
    p.add_argument("--rights", required=True, type=Path, help="将随投稿公开的来源及授权说明（UTF-8）")
    p.add_argument("--patch", required=True, type=Path, help="工作区外未使用的补丁路径")
    a = p.parse_args()
    try:
        prepare(a.book, a.repo, a.id, a.edition, a.rights, a.patch, a.append_edition)
    except (ValueError, TypeError, OSError, KeyError, AttributeError, subprocess.CalledProcessError) as exc:
        p.exit(2, f"未生成投稿补丁：{exc}\n")
