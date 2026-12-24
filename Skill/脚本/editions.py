"""新版本以独立文件继承底本。待修段与已完成段分开记录。"""
import hashlib
import re
from pathlib import Path
from book_layout import version_dir, edition_language, versions
from book_records import read_json


def fingerprint(text):
    return hashlib.sha256(text.encode()).hexdigest()


def record(book, version):
    version_dir(book, version)
    path = book / "数据/参考/版本继承" / (version + ".json")
    if not path.resolve().is_relative_to(book.resolve()):
        raise ValueError("继承记录路径越界")
    return path



def reader_chain(book, version, info):
    """Materialize only a chain with identical Rust and native interpretation."""
    number = re.fullmatch(r"[vV]([0-9]+)", version)
    if not number or record(book, version).is_file():
        return [version]
    language = edition_language(info, version)
    current = int(number[1])
    if current > (1 << 63) - 1:
        raise ValueError("数字版次超出跨端一致的整数范围；请使用独立命名版或快照")
    older = []
    equal = []
    for name, folder in versions(book):
        match = re.fullmatch(r"[vV]([0-9]+)", name)
        if not match or edition_language(info, name) != language or name == version:
            continue
        rank = int(match[1])
        if rank == current:
            equal.append(name)
        if rank < current:
            if folder.is_symlink() or folder.resolve() != folder:
                raise ValueError("译本目录不能是链接")
            older.append((rank, name))
    # Rust recognizes ^V and Flutter recognizes ^[vV]. A lowercase numeric
    # predecessor, or equal ranks like V02/V2, may yield conflicting readers.
    # Do not silently select one: create an explicit independent snapshot first.
    if (equal or (current <= 1 and older) or len({n for n, _ in older}) != len(older) or
            (older and (version.startswith("v") or any(name.startswith("v") for _, name in older)))):
        raise ValueError("数字版次回退存在大小写或等价编号歧义；请先明确独立快照，不会擅自物化")
    if current <= 1 or version.startswith("v"):
        return [version]
    return [version] + [name for _, name in sorted(older, reverse=True)]


def reader_translation(book, chain, chapter, load=read_json):
    """Materialize one chapter with the reader's missing/blank fallback rule."""
    merged = {}
    for version in chain:
        path = version_dir(book, version) / chapter
        if path.is_file():
            values = load(path)
            if not isinstance(values, dict) or any(not isinstance(v, str) for v in values.values()):
                raise ValueError(f"{path.name} 译文应为段号到文字的映射")
            for key, value in values.items():
                if not merged.get(key, "").strip():
                    merged[key] = value
    return merged


def pending(book, version):
    path = record(book, version)
    return read_json(path)["pending"] if path.exists() else {}


def inherited(markers, bid, value):
    return bid in markers and markers[bid] == fingerprint(value)


def finish(book, version, keys):
    from library import atomic, dump
    path = record(book, version)
    if not path.exists():
        return
    info = read_json(path)
    for bid in keys:
        info["pending"].pop(bid, None)
    atomic(path, dump(info))


def inherit(book, version, base, include_equal=False):
    """新建时复制。补齐旧版时只填缺章、缺键及空值。"""
    from library import atomic, dump, config
    info = config(book)
    if edition_language(info, version) != edition_language(info, base):
        raise ValueError("不同语言译本不可继承；请从原文建立新译本")
    dest, src = version_dir(book, version), version_dir(book, base)
    path = record(book, version)
    if dest.resolve() == src.resolve() or path.exists():
        raise ValueError("底本与目标相同，或该版本已有继承记录")
    writes, markers = [], {}
    for f in sorted(src.glob("*.json")):
        target = dest/f.name
        if f.is_symlink() or target.is_symlink():
            raise ValueError("章节不能是链接")
        parent = read_json(f)
        existing = read_json(target) if target.exists() else {}
        merged = dict(existing)
        for bid, value in parent.items():
            if not isinstance(value, str):
                raise ValueError(f"{base}/{bid} 底稿格式错误")
            old = existing.get(bid, "")
            if not old.strip() or (include_equal and old == value):
                merged[bid] = value
                if value.strip():
                    markers[bid] = fingerprint(value)
        if not target.exists() or merged != existing:
            writes.append((target, f.read_bytes() if merged == parent else dump(merged)))
    if not markers and not writes:
        return
    atomic(path, dump({"base":base,"pending":markers}))
    for target, body in writes:
        atomic(target,body)


if __name__ == "__main__":
    import argparse
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("book",type=Path)
    cli.add_argument("--version",required=True)
    cli.add_argument("--base",required=True)
    args=cli.parse_args()
    inherit(args.book.resolve(), args.version, args.base)
