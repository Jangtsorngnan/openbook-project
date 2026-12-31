"""离线解包 OpenBook 私人单书 ZIP 到书库：完整预检，只新增，不改原稿。"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct
from tempfile import TemporaryDirectory
import unicodedata
import zipfile

from book_layout import valid_version, versions, normalize_language
from book_records import read_json, unique_object
from prepare_book_pr import safe_path

MIB = 1024 * 1024
MAX_ENTRIES = 2500
MAX_ZIP = MAX_FILE = 32 * MIB
MAX_TOTAL = 160 * MIB
MAX_MANIFEST = MIB
IMAGE_EXT = {".jpg", ".jpeg", ".png", ".webp", ".svg", ".gif", ".avif", ".bmp"}
HEX = re.compile(r"[0-9a-f]{64}")
CHAPTER = re.compile(r"[\w-]+")
ID = re.compile(r"[A-Za-z0-9_.-]{1,120}")


def folded(name):
    return unicodedata.normalize("NFC", name).casefold()


def valid_folder(name):
    return (safe_path(name) and "/" not in name and name.strip() == name
            and not re.fullmatch(r"r[a-f0-9]{64}", name, re.I))


def permitted(path):
    parts = path.split("/")
    if path in {"数据/项目.json", "数据/术语库.json", "数据/进度.md", "数据/参考/本书约定.md"}:
        return True
    if len(parts) >= 3 and parts[:2] == ["数据", "资源"]:
        return Path(parts[-1]).suffix.lower() in IMAGE_EXT
    if len(parts) == 4 and parts[:3] == ["数据", "参考", "版本继承"]:
        return parts[-1].endswith(".json") and valid_version(parts[-1][:-5])
    source = len(parts) == 3 and parts[:2] == ["数据", "原文"]
    translation = (len(parts) == 5 and parts[:2] == ["数据", "译文"]
                   and (parts[2] == "und" or normalize_language(parts[2]) == parts[2])
                   and valid_version(parts[3]))
    return ((source or translation) and parts[-1].endswith(".json")
            and bool(CHAPTER.fullmatch(parts[-1][:-5])))


def preflight_end(stream, size):
    """Bound central-directory parsing before constructing ZipFile."""
    if not 0 < size <= MAX_ZIP:
        raise ValueError("ZIP 大小超限")
    span = min(size, 65557)
    stream.seek(size-span)
    tail = stream.read(span)
    offset = tail.rfind(b"PK\x05\x06")
    if offset < 0 or len(tail) - offset < 22:
        raise ValueError("ZIP 缺少有效目录记录")
    _, disk, start_disk, here, count, central_size, start, comment = struct.unpack_from("<4s4H2LH", tail, offset)
    if (disk or start_disk or here != count or not 1 <= count <= MAX_ENTRIES
            or central_size > 2*MIB or start + central_size != size-span+offset
            or offset + 22 + comment != len(tail)):
        raise ValueError("ZIP 目录异常或超限；不支持分卷/ZIP64")
    stream.seek(0)
    return count


def inspect_package(z, expected_count):
    infos = z.infolist()
    if len(infos) != expected_count or len(infos) > MAX_ENTRIES:
        raise ValueError("ZIP 条目数不一致")
    names, wrappers, spellings, total = {}, set(), {}, 0
    for info in infos:
        name = info.filename
        mode = stat.S_IFMT(info.external_attr >> 16)
        if (name != info.orig_filename or not safe_path(name)
                or info.is_dir() or mode not in (0, stat.S_IFREG)
                or info.flag_bits & 1 or info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)):
            raise ValueError("ZIP 含不安全路径、链接或非普通文件")
        wrapper, sep, rel = name.partition("/")
        if not sep or not valid_folder(wrapper):
            raise ValueError("须为单书原目录包裹的标准 ZIP")
        wrappers.add(wrapper)
        if folded(name) in names:
            raise ValueError("ZIP 含重复路径")
        names[folded(name)] = info
        parts = name.split("/")
        for i in range(1, len(parts)+1):
            prefix = "/".join(parts[:i])
            if spellings.setdefault(folded(prefix), prefix) != prefix:
                raise ValueError("ZIP 目录路径大小写或 Unicode 规范冲突")
        total += info.file_size
        if not 0 <= info.file_size <= MAX_FILE or total > MAX_TOTAL:
            raise ValueError("ZIP 展开体积超限")
        if rel != "manifest.json" and not permitted(rel):
            raise ValueError("ZIP 含非便携书稿数据：" + rel)
    if any(any(folded("/".join(info.filename.split("/")[:i])) in names
               for i in range(1, len(info.filename.split("/")))) for info in infos):
        raise ValueError("ZIP 文件名与目录冲突")
    if len(wrappers) != 1:
        raise ValueError("一个 ZIP 只允许一本书")
    wrapper = next(iter(wrappers))
    manifest_path = wrapper + "/manifest.json"
    mf = names.get(folded(manifest_path))
    if mf is None or mf.filename != manifest_path or mf.file_size > MAX_MANIFEST:
        raise ValueError("缺少 manifest.json 或清单大小超限")
    with z.open(mf) as f:
        raw = f.read(MAX_MANIFEST+1)
        if len(raw) != mf.file_size or len(raw) > MAX_MANIFEST or f.read(1):
            raise ValueError("清单大小与声明不符")
    manifest = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_object)
    if not isinstance(manifest, dict) or type(manifest.get("schema")) is not int or manifest["schema"] != 1:
        raise ValueError("不支持的便携书稿清单")
    key, edition, chapters, files = (manifest.get(k) for k in ("id", "edition", "chapters", "files"))
    if (not isinstance(key, str) or not ID.fullmatch(key) or key in (".", "..")
            or not valid_version(edition) or not isinstance(chapters, list) or not chapters
            or any(not isinstance(c, str) or not CHAPTER.fullmatch(c) for c in chapters)
            or len({folded(c) for c in chapters}) != len(chapters)
            or not isinstance(files, list) or len(files) != len(infos)-1
            or type(manifest.get("bytes")) is not int or manifest["bytes"] != total-mf.file_size):
        raise ValueError("书目清单字段或字节数异常")
    entries = []
    seen = {folded(manifest_path)}
    for row in files:
        if not isinstance(row, dict):
            raise ValueError("清单文件条目异常")
        rel, size, digest = (row.get(k) for k in ("path", "bytes", "sha256"))
        if (not isinstance(rel, str) or not permitted(rel) or not safe_path(wrapper+"/"+rel)
                or type(size) is not int or not 0 <= size <= MAX_FILE
                or not isinstance(digest, str) or not HEX.fullmatch(digest)):
            raise ValueError("清单文件路径、字节或校验值异常")
        full = wrapper + "/" + rel
        n = folded(full)
        info = names.get(n)
        if n in seen or info is None or info.filename != full or info.file_size != size:
            raise ValueError("清单与 ZIP 文件不一致：" + rel)
        seen.add(n)
        entries.append((info, rel, digest))
    if len(seen) != len(names):
        raise ValueError("ZIP 含无清单文件")
    return wrapper, raw, manifest, entries


def validate_book(folder, manifest):
    # Pack and unpack share the exact same structural and credential checks.
    from pack_book import validate_book as validate_portable_book
    data = folder / "数据"
    actual = dict(versions(folder))
    chapters, default = validate_portable_book(folder, actual, manifest["files"])
    if chapters != manifest["chapters"] or default != manifest["edition"]:
        raise ValueError("原文章节或默认译本与清单不一致")
    markers = data / "参考" / "版本继承"
    if markers.is_dir() and any(f.stem not in actual for f in markers.glob("*.json")):
        raise ValueError("继承记录没有对应译本")
    return read_json(data / "项目.json")


def reader_identity(folder, meta=None):
    if meta is None:
        meta = read_json(folder / "数据" / "项目.json")
    key = meta.get("reader_id") if isinstance(meta, dict) else None
    return key if isinstance(key, str) and re.fullmatch(r"b[0-9a-f]{12}", key) else (
        "b" + hashlib.sha1(folder.name.encode("utf-8")).hexdigest()[:12])


def reject_collision(root, wrapper, manifest, meta):
    key = reader_identity(root / wrapper, meta)
    for existing in root.iterdir():
        if folded(existing.name) == folded(wrapper):
            raise ValueError("同名书目录已存在，绝不覆盖")
        if existing.is_symlink() or not existing.is_dir() or existing.name.startswith("."):
            continue
        p = existing / "数据" / "项目.json"
        if p.is_file() and reader_identity(existing) == key:
            raise ValueError("书稿身份已存在，绝不覆盖")
        m = existing / "manifest.json"
        if m.is_file():
            prior = read_json(m)
            if isinstance(prior, dict) and prior.get("id") == manifest["id"]:
                raise ValueError("清单书目 ID 已存在，绝不覆盖")


def unpack(archive, root):
    archive, root = Path(archive), Path(root)
    if archive.is_symlink() or not archive.is_file() or not 0 < archive.stat().st_size <= MAX_ZIP:
        raise ValueError("请选择不超过 32 MiB 的普通 ZIP 文件")
    if root.is_symlink() or not root.is_dir():
        raise ValueError("请选择已存在的本地书库目录")
    root = root.resolve()
    with TemporaryDirectory(prefix=".openbook-stage-", dir=root) as td:
        stage = Path(td)
        with archive.open("rb") as stream:
            count = preflight_end(stream, os.fstat(stream.fileno()).st_size)
            with zipfile.ZipFile(stream, allowZip64=False) as z:
                wrapper, raw, manifest, entries = inspect_package(z, count)
                folder = stage / wrapper
                folder.mkdir()
                (folder / "manifest.json").write_bytes(raw)
                for info, rel, digest in entries:
                    target = folder / rel
                    target.parent.mkdir(parents=True, exist_ok=True)
                    size = 0
                    sha = hashlib.sha256()
                    with z.open(info) as src, target.open("xb") as dst:
                        while chunk := src.read(64 * 1024):
                            size += len(chunk)
                            if size > info.file_size or size > MAX_FILE:
                                raise ValueError("实际解压体积超限")
                            sha.update(chunk)
                            dst.write(chunk)
                    if size != info.file_size or sha.hexdigest() != digest:
                        raise ValueError("字节数或 SHA-256 校验失败：" + rel)
        meta = validate_book(folder, manifest)
        lock = root / ".openbook-unpack.lock"
        try:
            lock.mkdir()
        except FileExistsError as exc:
            raise ValueError("书库正在导入。若上次异常退出，请确认无导入进程后移除空锁目录。") from exc
        try:
            reject_collision(root, wrapper, manifest, meta)
            target = root / wrapper
            # Reserve target atomically. Until the single 数据-tree rename,
            # it is not a readable book. Never replace an existing directory.
            target.mkdir()
            created_manifest = False
            try:
                with (target / "manifest.json").open("xb") as dst:
                    created_manifest = True
                    dst.write(raw)
                if os.path.lexists(target / "数据"):
                    raise ValueError("目标数据目录在写入前被占用")
                (folder / "数据").rename(target / "数据")
            except Exception:
                if created_manifest:
                    (target / "manifest.json").unlink()
                try:
                    target.rmdir()
                except OSError:
                    pass
                raise
            return target
        finally:
            lock.rmdir()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("archive", type=Path)
    p.add_argument("--root", type=Path, required=True, help="已存在的私人书库目录")
    args = p.parse_args()
    try:
        print(f"已导入私人书库：{unpack(args.archive, args.root)}")
    except (ValueError, OSError, KeyError, TypeError, zipfile.BadZipFile, RuntimeError) as exc:
        p.error(str(exc))
