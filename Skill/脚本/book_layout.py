"""书、章节、版次约定。写新书只用 数据/原文 和 数据/译文/<语言>/<版本>。"""
import json
import re
from pathlib import Path

SKILL = Path(__file__).resolve().parents[1]
ROOT = SKILL.parent if SKILL.parent.name != "skills" or SKILL.parent.parent.name != ".agents" else SKILL.parents[2]


if (ROOT / "app/Cargo.toml").is_file():
    ROOT = next((p for p in (ROOT.parent/"openbook-library", ROOT.parent/"书库") if p.is_dir()), ROOT.parent/"openbook-library")


def backup_root(root):
    folder = root.parent / "备份" / "书库迁移"
    if not folder.resolve().is_relative_to(root.parent.resolve()):
        raise ValueError("备份目录指向其他位置")
    return folder

CFG = "数据/项目.json"
RECORD = "数据/参考/迁移记录.json"
RESERVED = {"译文","原文","资源","源文件","参考","工作","交付","清洗","对照","脚本","备份","术语库","索引"}


def valid_version(name):
    return (isinstance(name,str) and name not in RESERVED and not name.startswith(("_","."))
            and bool(re.fullmatch(r"[\w一-龥][- .\w一-龥]*",name)) and name[-1] not in ". ")


def source_dir(book):
    if (book/"数据/原文").is_dir():
        return book/"数据/原文"
    main = book/"原文/清洗/章节"
    old = book/"原文/章节"
    return old if not any(main.glob("*.json")) and any(old.glob("*.json")) else main


def edition_folders(data):
    root = data / "译文"
    if root.is_symlink():
        raise ValueError("译文目录不能是链接")
    parents = []
    for lang in sorted(root.glob("*")):
        if lang.is_symlink():
            raise ValueError("语言目录不能是链接")
        if lang.is_dir() and not lang.name.startswith("."):
            if lang.name != "und" and normalize_language(lang.name) != lang.name:
                raise ValueError(f"无效语言目录 {lang.name}")
            parents.append(lang)
    seen = set()
    for parent in parents:
        for path in sorted(parent.glob("*")):
            if not valid_version(path.name):
                continue
            if path.is_symlink():
                raise ValueError("版本目录不能是链接")
            if path.is_dir():
                key = path.name.casefold()
                if key in seen:
                    raise ValueError(f"版次 ID 重复 {path.name}")
                seen.add(key)
                yield path.name, path


def with_folder_languages(book, info):
    """A nested path identifies its language even without a metadata hint."""
    if not isinstance(info, dict) or not (book / "数据/译文").is_dir():
        return info
    current = info.get("edition_languages", {})
    languages = dict(current) if isinstance(current, dict) else {}
    for name, path in edition_folders(book / "数据"):
        languages[name] = path.parent.name
    return {**info, "edition_languages": languages}


def version_dir(book, version):
    if not valid_version(version):
        raise ValueError(f"无效或保留的版本名 {version!r}")
    data = book / "数据"
    folder = dict(edition_folders(data)).get(version)
    if folder is None:
        cfg = book / CFG
        info = json.loads(cfg.read_text("utf-8-sig")) if cfg.is_file() else {}
        folder = data / "译文" / (edition_language(info, version) or "und") / version
    if not folder.resolve().is_relative_to(book.resolve()):
        raise ValueError("版本目录越界")
    return folder


def versions(book):
    for name, folder in edition_folders(book / "数据"):
        if any(folder.glob("*.json")):
            yield name, folder


def normalize_language(value):
    """Keep ISO/BCP47 identifiers, not arbitrary metadata or unknown placeholders."""
    if not isinstance(value, str):
        return None
    code = value.strip().lower().replace("_", "-")
    aliases = {
        "english": "en", "英语": "en", "英文": "en", "eng": "en",
        "chinese": "zh", "中文": "zh", "汉语": "zh", "chi": "zh", "zho": "zh",
        "japanese": "ja", "日语": "ja", "日文": "ja", "jpn": "ja",
        "简体中文": "zh-hans", "zh-cn": "zh-hans", "繁体中文": "zh-hant", "zh-tw": "zh-hant",
        "french": "fr", "法语": "fr", "fra": "fr", "fre": "fr",
        "german": "de", "德语": "de", "deu": "de", "ger": "de",
        "spanish": "es", "西班牙语": "es", "spa": "es",
        "russian": "ru", "俄语": "ru", "rus": "ru",
        "korean": "ko", "韩语": "ko", "kor": "ko",
    }
    code = aliases.get(code, code)
    if code in {"auto", "unknown", "und", "mul", "zxx"}:
        return None
    return code if len(code) <= 35 and re.fullmatch(r"[a-z]{2,3}(?:-[a-z0-9]{2,8})*", code) else None


def edition_language(info, version):
    mapping = info.get("edition_languages")
    if isinstance(mapping, dict) and version in mapping:
        return normalize_language(mapping[version])
    return normalize_language(info.get("target_language"))
