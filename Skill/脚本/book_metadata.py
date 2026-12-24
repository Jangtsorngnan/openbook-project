"""可公开的书目字段。无值不猜测，不继承其他译本的版本信息。"""
import re
from urllib.parse import urlsplit

from book_layout import normalize_language

MAX_DESCRIPTION = 2000
MAX_CATALOG_DESCRIPTION = 280


def text(value, limit):
    if not isinstance(value, str):
        return None
    value = value.strip()
    if not 0 < len(value) <= limit or any(ord(c) < 32 and c not in "\t\n\r" or ord(c) == 127 for c in value):
        return None
    return value


def isbn(value):
    if not isinstance(value, str):
        return None
    number = re.sub(r"[\s-]+", "", value).upper()
    if re.fullmatch(r"[0-9]{9}[0-9X]", number):
        digits = [int(d) if d != "X" else 10 for d in number]
        if sum(d * (10-i) for i, d in enumerate(digits)) % 11 == 0:
            return number
    elif re.fullmatch(r"97[89][0-9]{10}", number):
        if sum(int(d) * (1 if i % 2 == 0 else 3) for i, d in enumerate(number)) % 10 == 0:
            return number
    return None


def public_url(value):
    value = text(value, 2048)
    if not value or any(c.isspace() or c == "\\" for c in value) or "?" in value:
        return None
    try:
        url = urlsplit(value)
        host = (url.hostname or "").rstrip(".").encode("idna").decode("ascii").lower()
        if (url.scheme not in ("http", "https") or url.username is not None or url.password is not None
                or url.port not in (None, 80, 443) or not re.fullmatch(r"(?:[a-z0-9-]+\.)+[a-z][a-z0-9-]*", host)
                or host.endswith((".local", ".localhost", ".lan", ".internal", ".home.arpa", ".invalid", ".onion"))):
            return None
    except (ValueError, UnicodeError):
        return None
    return value


def record(value, fields):
    if not isinstance(value, dict):
        return {}
    out = {}
    for field in fields:
        raw = value.get(field)
        if field == "isbn":
            clean = isbn(raw)
        elif field == "year":
            clean = raw if type(raw) is int and 1 <= raw <= 9999 else None
        elif field == "source_url":
            clean = public_url(raw)
        elif field == "language":
            clean = normalize_language(raw)
        else:
            clean = text(raw, MAX_DESCRIPTION if field in ("description", "coverage") else 300)
        if clean is not None:
            out[field] = clean
    return out


SOURCE_FIELDS = ("title", "editor", "publisher", "year", "pages", "source_url", "isbn", "description")
EDITION_FIELDS = ("title", "translator", "description", "coverage", "year", "isbn")
REFERENCE_FIELDS = ("title", "author", "editor", "translator", "publisher", "year", "pages", "isbn", "source_url", "description", "language")


def public_book_metadata(info, edition):
    """只投影明确公开字段；单版不携带其他译本的元数据。"""
    result = {}
    description = text(info.get("description"), MAX_DESCRIPTION)
    if description:
        result["description"] = description
    source = record(info.get("source_edition"), SOURCE_FIELDS)
    if source:
        result["source_edition"] = source
    editions = info.get("edition_metadata")
    if isinstance(editions, dict):
        selected = record(editions.get(edition), EDITION_FIELDS)
        if selected:
            result["edition_metadata"] = {edition: selected}
    references = info.get("reference_editions")
    if isinstance(references, list):
        cleaned = [record(r, REFERENCE_FIELDS) for r in references[:20]]
        cleaned = [r for r in cleaned if r]
        if cleaned:
            result["reference_editions"] = cleaned
    return result


def catalog_description(info):
    description = text(info.get("description"), MAX_DESCRIPTION)
    return " ".join(description.split())[:MAX_CATALOG_DESCRIPTION] if description else None
