"""本地单书迁移。默认预览；--apply 只移动旧版次并补语言映射。"""
import argparse
from pathlib import Path

from book_layout import CFG, edition_folders, edition_language, normalize_language, valid_version
from library import atomic, dump, read_json


def migrate(book, apply=False):
    book = book.resolve(strict=True)
    data, config = book / "数据", book / CFG
    if (not (data / "原文").is_dir() or data.resolve() != data or
            config.resolve() != config or (book / "manifest.json").exists()):
        raise ValueError("仅迁移本地书稿目录，发布包请从源书重新生成")
    info = read_json(config)
    languages = dict(info.get("edition_languages", {}))
    moves = []
    nested = list(edition_folders(data))
    ids = {name.casefold() for name, _ in nested}
    flat = []
    for src in sorted(data.iterdir()):
        if valid_version(src.name) and src.is_dir() and any(src.glob("*.json")):
            if src.name.casefold() in ids:
                raise ValueError(f"版次 ID 重复 {src.name}")
            ids.add(src.name.casefold())
            flat.append((src.name, src))
    for name, src in nested + flat:
        if not any(src.glob("*.json")):
            continue
        lang = edition_language(info, name) or "und"
        if src.parent != data:
            lang = src.parent.name
            if name in languages and (normalize_language(languages[name]) or "und") != lang:
                raise ValueError(f"{name} 目录和项目语言不一致")
        elif src.resolve() != src or any(f.is_symlink() for f in src.iterdir()):
            raise ValueError(f"{name} 含目录链接")
        else:
            dst = data / "译文" / lang / name
            if dst.exists() or dst.resolve() != dst:
                raise ValueError(f"{name} 目标冲突或越界")
            moves.append((src, dst))
        if lang != "und":
            languages[name] = lang
    for src, dst in moves:
        print(src.name, "→", dst.relative_to(book))
    if not apply:
        return len(moves)
    completed = []
    try:
        for src, dst in moves:
            dst.parent.mkdir(parents=True, exist_ok=True)
            src.rename(dst)
            completed.append((src, dst))
        if languages and languages != info.get("edition_languages"):
            atomic(config, dump({**info, "edition_languages": languages}))
    except Exception:
        for src, dst in reversed(completed):
            dst.rename(src)
        raise
    return len(moves)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("book", type=Path)
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()
    count = migrate(args.book, args.apply)
    print("已迁移" if args.apply else "预览", count, "个版次")
