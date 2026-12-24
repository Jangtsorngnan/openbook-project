"""导出一本标准书到新目录。只写本地，不联网。"""
import argparse
import json
import shutil
from pathlib import Path, PureWindowsPath
from tempfile import TemporaryDirectory

from book_layout import version_dir, normalize_language, edition_language
from book_records import asset_for, read_json
from book_metadata import public_book_metadata

BLOCK_FIELDS = set("""id kind text level location asset page pages page_range note_id
    footnote_anchors related_notes part inline decorative gap_before wide_gap
    bbox who post cuts cutFallback diagram""".split())


def write(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def export(book, edition, out):
    book, out = book.resolve(), out.absolute()
    data = book / "数据"
    version = version_dir(book, edition)
    if out.exists() or out.resolve().is_relative_to(book):
        raise ValueError("请在书目录外指定不存在的输出目录")
    if not (data / "原文").is_dir() or not version.is_dir():
        raise ValueError("未找到原文或指定译本")

    def load(path):
        if path.resolve() != path:
            raise ValueError(f"请使用书内实际文件：{path}")
        return read_json(path)

    info = load(data / "项目.json")
    meta = {k: info[k].strip() for k in ("title", "author", "public_source")
            if isinstance(info.get(k), str) and info[k].strip()}
    if not {"title", "author"} <= meta.keys():
        raise ValueError("请填写书名和作者")
    tags = info.get("public_tags")
    if not isinstance(tags, list) or not all(isinstance(t, str) and 0 < len(t.strip()) <= 40 for t in tags):
        raise ValueError("public_tags 应为短词数组，每项 1–40 字")
    unique = {t.strip().casefold() for t in tags}
    if not 10 <= len(unique) <= 100 or len(unique) != len(tags):
        raise ValueError("请提供 10–100 个不重复的公开标签，建议 15 个以上")
    meta["public_tags"] = [t.strip() for t in tags]
    source = normalize_language(info.get("source_language"))
    language = edition_language(info, edition)
    if source:
        meta["source_language"] = source
    images = set()
    chapters = sorted((data / "原文").glob("*.json"))
    translated = 0
    readable = False
    out.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=out.parent) as tmp:
        dst = Path(tmp) / "book" / "数据"
        for path in chapters:
            record = load(path)
            rows = record if isinstance(record, list) else record["blocks"]
            for b in rows:
                if b.get("asset") or b.get("kind") == "figure":
                    img = asset_for(book, b)
                    if img.suffix.lower() not in {".jpg", ".jpeg", ".png", ".webp", ".svg", ".gif", ".avif", ".bmp"}:
                        raise ValueError(f"无法识别图片格式 {img.name}")
                    images.add(img)
                    b["asset"] = img.relative_to(book).as_posix()
                if b.get("texts") and not b.get("text") and b.get("kind") not in ("figure", "gap"):
                    raise ValueError(f"{path.name} {b['id']} 请先将原文确定为 text")
                for key in b.keys() - BLOCK_FIELDS:
                    b.pop(key, None)
                if isinstance(b.get("location"), str) and (Path(b["location"]).anchor or PureWindowsPath(b["location"]).anchor):
                    b.pop("location")
            if isinstance(record, dict):
                record = {k: record[k] for k in ("code", "title", "order", "part", "volume", "section", "page_range", "blocks") if k in record}
            write(dst / "原文" / path.name, record)
            target = version / path.name
            if target.is_file():
                values = load(target)
                if not isinstance(values, dict) or not all(isinstance(v, str) for v in values.values()):
                    raise ValueError(f"{target.name} 译文应为段号到文字的映射")
                if values.keys() - {b["id"] for b in rows}:
                    raise ValueError(f"{target.name} 存在与原文不符的译文段号")
                write(dst / edition / path.name, values)
                translated += 1
                readable |= any(b.get("kind") not in ("figure","gap") and values.get(b["id"], "").strip() for b in rows)
        if not translated:
            raise ValueError("没有同名译文章节")
        if readable and language:
            meta["target_language"] = language
            meta["edition_languages"] = {edition: language}
        meta.update(public_book_metadata(info, edition))
        write(dst / "项目.json", meta)
        for ext in ("svg", "jpg", "png", "webp", "jpeg"):
            cover = data / "资源" / ("封面." + ext)
            if cover.is_file():
                images.add(asset_for(book, {"id": "封面", "asset": cover.relative_to(book).as_posix()}))
                break
        for img in images:
            dest = dst.parent / img.relative_to(book)
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(img, dest)
        dst.parent.rename(out)
    print(f"{meta['title']} · 原文 {len(chapters)} 章 · {edition} {translated} 章 · 图片 {len(images)} 张 · 标签 {len(tags)} 个")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("book", type=Path)
    parser.add_argument("--edition", required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        export(args.book, args.edition, args.out)
    except (ValueError, OSError, KeyError, TypeError) as exc:
        parser.error(str(exc))
