"""Only explicitly public catalog fields cross the server boundary."""

def public_discovery(meta):
    result = {}
    subjects = meta.get("public_tags")
    if isinstance(subjects, list):
        tags, seen = [], set()
        for raw in subjects[:100]:
            if not isinstance(raw, str):
                continue
            tag = " ".join(raw.split())[:40]
            key = tag.casefold()
            if tag and key not in seen:
                tags.append(tag)
                seen.add(key)
            if len(tags) == 12:
                break
        if tags:
            result["public_tags"] = tags
    raw = meta.get("public_source")
    if isinstance(raw, str):
        source = " ".join(raw.split())[:160]
        if source:
            result["public_source"] = source
    return result


def reader_metadata(meta):
    allowed = ("id", "title", "author", "edition", "editions", "start", "color",
               "count", "local", "public", "toc", "cover")
    return {**{key: meta[key] for key in allowed if key in meta}, **public_discovery(meta)}
