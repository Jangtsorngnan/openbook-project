"""只读预检个人改稿包。不会改变书稿、站内副本或公开状态。"""
import argparse
import base64
import json
import os
import re
import sys
from pathlib import Path

from core.chapter import validate_chapter

FORMAT = "open-book-library/revisions/"
MAX_PACKAGE = 16 * 1024 * 1024
MAX_IMAGES = 8 * 1024 * 1024
PUBLIC_IMAGE_TYPES = {"image/png", "image/jpeg", "image/gif", "image/webp"}


def unique(fields):
    result = {}
    for key, value in fields:
        if key in result:
            raise ValueError("JSON 字段重复")
        result[key] = value
    return result


def read(path, cap=None):
    with path.open("rb") as source:
        raw = source.read(cap + 1) if cap else source.read()
    if cap and len(raw) > cap:
        raise ValueError("改稿包超过 16 MiB")
    return json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique)


def bitmap_type(raw):
    if raw.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if raw.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if raw[:6] in (b"GIF87a", b"GIF89a"):
        return "image/gif"
    if raw[:4] == b"RIFF" and raw[8:12] == b"WEBP":
        return "image/webp"
    if raw.startswith(b"BM"):
        return "image/bmp"
    if raw[4:8] == b"ftyp" and raw[8:12] in {b"avif", b"avis"}:
        return "image/avif"
    return None


def field(obj, name, *, maximum=100000, empty=False):
    value = obj.get(name) if isinstance(obj, dict) else None
    if not isinstance(value, str) or len(value) > maximum or (not empty and not value):
        raise ValueError(f"改稿包字段无效：{name}")
    return value


def preflight(data, payload):
    fmt = field(payload, "format")
    if fmt not in (FORMAT + "1", FORMAT + "2"):
        raise ValueError("不支持的改稿包格式")
    book = payload.get("book")
    key, edition = field(book, "id", maximum=64), field(book, "edition", maximum=120)
    if not re.fullmatch(r"[a-z0-9-]+", key) or not re.fullmatch(r"[\w-]+", edition):
        raise ValueError("书号或译本名无效")
    folder = data.resolve() / "books" / key
    if folder.resolve() != folder or not (folder / "book.json").is_file() or (folder / "book.json").is_symlink():
        raise ValueError("找不到对应站内副本，请核对书号")
    meta = read(folder / "book.json")
    if meta.get("id") != key or meta.get("edition") != edition:
        raise ValueError("书号或底本版次不匹配；不要将改动合到另一译本")
    changes, images = payload.get("changes"), payload.get("images", []) if fmt == FORMAT + "2" else []
    if not isinstance(changes, list) or not isinstance(images, list) or not (changes or images):
        raise ValueError("改稿包需要至少一项文字或插图改动")
    if len(changes) + len(images) > 10000:
        raise ValueError("改稿包条目过多")

    chapters = {item["id"] for item in meta["toc"]}
    cached = {}
    used = set()
    result = []
    total = 0
    for is_image, items in ((False, changes), (True, images)):
        for item in items:
            cid, sid = field(item,"chapter",maximum=128), field(item,"id",maximum=256)
            if (cid, sid) in used:
                raise ValueError(f"条目重复：{cid}/{sid}")
            used.add((cid, sid))
            entry = {"chapter":cid,"id":sid,"kind":"image" if is_image else "text"}
            if is_image:
                original = field(item, "original", maximum=255, empty=True)
                data64 = field(item, "data", maximum=(MAX_IMAGES+2)//3*4)
                mime = field(item, "mime", maximum=32, empty=True).lower().replace("image/jpg", "image/jpeg")
                try:
                    raw = base64.b64decode(data64, validate=True)
                except ValueError:
                    raise ValueError(f"插图编码无效：{cid}/{sid}") from None
                total += len(raw)
                if total > MAX_IMAGES:
                    raise ValueError("替换图合计超过 8 MiB")
                actual = bitmap_type(raw)
                if not actual or (mime and actual != mime):
                    raise ValueError(f"插图类型无效：{cid}/{sid}")
                entry.update(previous=original,mime=actual,size=len(raw),compatible=actual in PUBLIC_IMAGE_TYPES)
            else:
                previous, proposed = field(item,"previous",empty=True), field(item,"text",empty=True)
                entry.update(previous=previous, proposed=proposed)

            if cid not in chapters or not re.fullmatch(r"[\w-]+", cid):
                result.append(dict(entry,status="invalid",reason="章节不存在"))
                continue
            if cid not in cached:
                source = folder/"数据"/"原文"/(cid+".json")
                translation = folder/"数据"/edition/(cid+".json")
                if source.resolve()!=source or translation.resolve()!=translation:
                    raise ValueError("站内副本章节路径异常")
                blocks = read(source)
                if isinstance(blocks, dict):
                    blocks = blocks["blocks"]
                cached[cid] = {b["id"]:b for b in blocks},read(translation) if translation.is_file() else {}
            blocks, translated = cached[cid]
            row = blocks.get(sid)
            if row is None or (is_image and row["kind"]!="figure") or (
                    not is_image and row["kind"] in ("figure","gap")):
                result.append(dict(entry,status="invalid",reason="段号不存在或不可修改"))
                continue
            if is_image:
                current = row.get("image","")
                if original != current:
                    status, reason = "conflict", "底本插图已变化"
                elif not entry["compatible"]:
                    status, reason = "preview_only", "当前站内插图不支持此格式，请先转为 PNG、JPEG、WebP 或 GIF"
                else:
                    status, reason = "review", "需人工查看替换图"
                entry.update(current=current,status=status,reason=reason)
            else:
                current = translated.get(sid,"")
                entry["current"] = current
                errors = validate_chapter([row], {sid:proposed})
                if errors:
                    entry.update(status="invalid",reason=errors[0])
                elif proposed == current:
                    entry["status"]="unchanged"
                elif previous != current:
                    entry.update(status="conflict",reason="站内译文已变化")
                else:
                    entry["status"]="ready"
            result.append(entry)
    report={"book":{"id":key,"title":meta["title"],"edition":edition},"items":result}
    if fmt == FORMAT + "2" and payload.get("imagesUnavailable") is True:
        report["warnings"]=["导出时无法读取个人插图，此包仅含文字"]
    return report


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, help="阅读器导出的改稿 JSON")
    parser.add_argument("--data", type=Path, default=Path(os.getenv("OBL_DATA", Path(__file__).resolve().parents[1]/"data")),
                        help="站内数据目录；默认使用 OBL_DATA 或 app/data")
    args=parser.parse_args()
    try:
        result=preflight(args.data, read(args.bundle, MAX_PACKAGE))
        print(json.dumps(result,ensure_ascii=False,indent=2))
    except (KeyError, OSError, ValueError, TypeError, RecursionError) as err:
        print(f"预检失败：{err}",file=sys.stderr)
        return 1
    return 2 if any(item["status"] in {"conflict","invalid"} for item in result["items"]) else 0


if __name__=="__main__":
    raise SystemExit(main())
