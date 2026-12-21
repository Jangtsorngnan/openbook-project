"""A1 · 章节结构校验。只判断结构，不评估译文内容质量。"""

import re

__all__ = ["validate_chapter"]

_TRANSLATABLE = frozenset({
    "heading", "paragraph", "quote", "list", "table", "caption", "note",
})
_EXEMPT = frozenset({"figure", "gap"})
_ALLOWED = _TRANSLATABLE | _EXEMPT
_FOOTNOTE = re.compile(r"\[\^([^\]]*)\]")


def _footnotes(text):
    """按出现顺序抽出 [^注号] 的注号。"""
    if not isinstance(text, str):
        return []
    return _FOOTNOTE.findall(text)


def _blocks_of(source, errors):
    """取出块数组；形状不对时记录错误并返回 None。"""
    if isinstance(source, list):
        return source
    if isinstance(source, dict):
        if "blocks" not in source:
            errors.append("原文：缺少 blocks 数组")
            return None
        blocks = source["blocks"]
        if isinstance(blocks, list):
            return blocks
        errors.append("原文：blocks 必须是数组")
        return None
    errors.append("原文：应为块数组或含 blocks 数组的对象")
    return None


def validate_chapter(source, translation, *, footnote_warnings=None):
    """校验章节结构与译文段号/注码结构。

    source 为已解析 JSON（块数组或含 blocks 数组的对象），
    translation 为段号到字符串的映射。返回错误列表，空列表表示通过。
    导入旧稿可另行接收 footnote_warnings，其他校验规则不变。
    """
    errors = []
    blocks = _blocks_of(source, errors)
    if blocks is None:
        return errors

    seen = {}       # 段号 -> 块序号
    originals = {}  # 段号 -> 原文注号列表

    for i, block in enumerate(blocks):
        if not isinstance(block, dict):
            errors.append(f"第 {i + 1} 块：块必须是对象")
            continue

        block_id = block.get("id")
        kind = block.get("kind")
        valid_id = isinstance(block_id, str) and bool(block_id)
        label = f"段 {block_id}（第 {i + 1} 块）" if valid_id else f"第 {i + 1} 块"

        if not valid_id:
            errors.append(f"{label}：id 必须是非空字符串")
        elif block_id in seen:
            errors.append(f"{label}：段号重复，首次出现于第 {seen[block_id] + 1} 块")
        else:
            seen[block_id] = i
            originals[block_id] = _footnotes(block.get("text"))

        if not isinstance(kind, str) or not kind:
            errors.append(f"{label}：kind 必须是非空字符串")
        elif kind not in _ALLOWED:
            errors.append(f"{label}：未知类型 {kind!r}")
        elif kind in _TRANSLATABLE:
            text = block.get("text")
            if not isinstance(text, str) or not text:
                errors.append(f"{label}：{kind} 缺少非空字符串 text")

    if not isinstance(translation, dict):
        errors.append("译文：应为段号到字符串的映射")
        return errors

    notes = errors if footnote_warnings is None else footnote_warnings
    for seg, value in translation.items():
        if seg not in seen:
            errors.append(f"段 {seg}：译文中出现未知段号")
            continue
        if not isinstance(value, str):
            errors.append(f"段 {seg}：译文必须是字符串")
            continue
        if not value:
            continue

        expected = originals[seg]
        actual = _footnotes(value)
        if len(expected) != len(actual):
            notes.append(
                f"段 {seg}：注码数量不一致（原文 {len(expected)} 个，译文 {len(actual)} 个）"
            )
        elif expected != actual:
            notes.append(
                f"段 {seg}：注码顺序或内容不一致（原文 {expected}，译文 {actual}）"
            )

    return errors
