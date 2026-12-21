"""生成单章校订事务。调用方持有单进程写锁并负责原子替换。"""
import hashlib
import json

from core.chapter import validate_chapter


class ReviewError(ValueError):
    def __init__(self, message, *, stale=False):
        super().__init__(message)
        self.stale = stale


def revision(translated):
    wire = json.dumps(translated, ensure_ascii=True, separators=(",", ":"), sort_keys=True)
    return hashlib.sha256(wire.encode("ascii")).hexdigest()


def plan(rows, translated, selected):
    blocks = {row["id"]: row for row in rows}
    updated = dict(translated)
    seen = set()
    for item in selected:
        sid, previous, proposed = item["id"], item["previous"], item["text"]
        row = blocks.get(sid)
        if sid in seen or row is None or row["kind"] in ("figure","gap"):
            raise ReviewError("选中条目重复或不可修改：" + sid)
        seen.add(sid)
        current = translated.get(sid,"")
        if current != previous:
            raise ReviewError("站内译文已变化，请重新核对：" + sid, stale=True)
        errors = validate_chapter([row], {sid:proposed})
        if errors:
            raise ReviewError(errors[0])
        if proposed != current:
            updated[sid] = proposed
    if updated == translated:
        raise ReviewError("没有实际改动")
    return updated
