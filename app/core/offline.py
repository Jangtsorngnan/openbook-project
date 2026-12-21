"""Build a versioned download manifest for one published, imported book."""

import hashlib
import re
from pathlib import Path
from urllib.parse import quote

from fastapi import HTTPException
from fastapi.responses import JSONResponse

from core.discovery import public_discovery, reader_metadata

# Offline storage is optional and device-local. Limit memory and disk per book.
MAX_FILE = 32 * 1024 * 1024
MAX_BOOK = 160 * 1024 * 1024
MAX_FILES = 2500
_IMAGE_NAME = re.compile(r"[a-f0-9]{32}\.(?:png|jpe?g|webp|gif)")


def book_manifest(folder, meta, chapters, cover):
    files = {}
    total = 0
    key = meta["id"]
    prefix = "/api/book/" + quote(key, safe="")

    def add(path, value):
        nonlocal total
        if path in files:
            return
        if isinstance(value, Path):
            if value.is_symlink() or not value.is_file():
                raise HTTPException(409, "书中图片暂不可用")
            if value.stat().st_size > MAX_FILE:
                raise HTTPException(413, "图片超过离线保存大小限制")
            body = value.read_bytes()
        else:
            body = JSONResponse(value).body
        size = len(body)
        total += size
        if size > MAX_FILE or total > MAX_BOOK or len(files) >= MAX_FILES:
            raise HTTPException(413, "此书超过离线保存大小限制")
        files[path] = {"sha256": hashlib.sha256(body).hexdigest(), "bytes": size}

    cover_path = cover(folder)
    add(prefix, reader_metadata(meta))
    for entry in meta["toc"]:
        cid = entry["id"]
        rows, _, translation = chapters(folder, meta, cid)
        add(prefix + "/chapter/" + quote(cid, safe=""),
            [dict(row, translated=translation.get(row["id"], "")) for row in rows])
        for row in rows:
            if row.get("kind") == "figure" and _IMAGE_NAME.fullmatch(row.get("image", "")):
                name = row["image"]
                add(prefix + "/image/" + name, folder / "数据/资源" / name)
    if cover_path:
        add(prefix + "/cover", cover_path)
    revision = hashlib.sha256(JSONResponse(sorted(files.items())).body).hexdigest()
    shelf = {key: meta[key] for key in ("id", "title", "author", "edition", "public", "start", "color", "count")}
    return {"revision": revision, "book": dict(shelf, cover=bool(cover_path), **public_discovery(meta)), "files": files}
