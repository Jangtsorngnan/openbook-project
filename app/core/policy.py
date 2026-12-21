"""A3 · 书籍和译本的权限判断（纯函数，不接账号或网页）。"""

__all__ = ["allowed"]

_ROLES = frozenset({"guest", "member", "editor", "admin"})
_ACTIONS = frozenset({"read", "suggest", "edit", "publish", "grant"})


def _valid_id(value):
    """编号不能为空；字符串编号去空白后必须非空。"""
    if isinstance(value, str):
        return bool(value.strip())
    if value is None:
        return False
    try:
        hash(value)
    except TypeError:
        return False
    return True


def allowed(role, action, book_id, edition_id, published, grants) -> bool:
    """按角色判断对某书某译本的某个动作是否允许。

    published 仅表示所请求的这个版本已公开；grants 是获授权的
    (book_id, edition_id) 元组集合，必须精确匹配，不能跨书或跨译本。
    """
    if not isinstance(role, str) or role not in _ROLES:
        return False
    if not isinstance(action, str) or action not in _ACTIONS:
        return False
    if not _valid_id(book_id) or not _valid_id(edition_id):
        return False

    try:
        granted = (book_id, edition_id) in grants
    except TypeError:
        return False

    if role == "admin":
        return True

    # 只有管理员能发布、授权
    if action in ("publish", "grant"):
        return False

    # editor 对明确获授的书/译本可读写（含草稿），精确匹配
    if role == "editor" and granted:
        return action in ("read", "suggest", "edit")

    # 公开内容：guest 只读，member/editor 可提建议
    if published:
        if action == "read":
            return True
        if action == "suggest":
            return role in ("member", "editor")

    return False
