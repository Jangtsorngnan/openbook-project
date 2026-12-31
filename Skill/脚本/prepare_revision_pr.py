"""为审核后的单章文字改稿生成 Git 补丁；不修改原书、暂存区、HEAD 或远程仓库。"""
import argparse
import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit

from book_records import NOTE_REF, TRANSLATABLE, read_chapters, read_json, unique_object
from book_layout import versions, version_dir
from editions import reader_chain, reader_translation, record
from prepare_book_pr import MIB, digest, encode, git, restore_public_book, safe_path


def bundle_id(key, source_catalog_url):
    if source_catalog_url is None:
        return key
    # Match the public reader's exact canonical catalog URL and SHA identity.
    # Never guess/mutate the source URL or accept a transport mirror as identity.
    uri = urlsplit(source_catalog_url)
    if (not source_catalog_url.isascii() or source_catalog_url.strip() != source_catalog_url
            or uri.scheme != "https" or not uri.hostname or uri.username or uri.password
            or uri.query or uri.fragment or not uri.path.endswith("/catalog.json")
            or any(part in (".","..") for part in uri.path.split("/"))):
        raise ValueError("请填写读者所示的确切 canonical HTTPS catalog.json URL")
    return "r" + digest((digest(source_catalog_url.encode()) + ":" + key).encode())


def reviewed_changes(bundle, key, edition, chapter, source_catalog_url=None):
    if bundle.stat().st_size > 16*MIB:
        raise ValueError("改稿包超过 16 MiB")
    payload = json.loads(bundle.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_object)
    if (not isinstance(payload, dict)
            or payload.get("format") not in ("open-book-library/revisions/1", "open-book-library/revisions/2")
            or set(payload) - {"format", "book", "target", "changes", "images", "imagesUnavailable"}
            or payload.get("images", []) != [] or payload.get("imagesUnavailable", False) is not False):
        raise ValueError("仅接受已审阅的纯文字改稿包；图片或未知字段请单独处理")
    book = payload.get("book")
    if (not isinstance(book, dict) or set(book) - {"id", "edition", "title"}
            or book.get("id") != bundle_id(key, source_catalog_url) or book.get("edition") != edition
            or ("title" in book and not isinstance(book["title"], str))
            or ("target" in payload and not isinstance(payload["target"], str))):
        raise ValueError("改稿包书号或版次不匹配")
    changes = payload.get("changes")
    if not isinstance(changes, list) or not 1 <= len(changes) <= 50:
        raise ValueError("每次只能审核单章 1–50 段文字")
    seen = set()
    for row in changes:
        if (not isinstance(row, dict) or set(row) != {"chapter","id","previous","text"}
                or row["chapter"] != chapter
                or not isinstance(row["id"], str) or not 1 <= len(row["id"]) <= 256
                or any(not isinstance(row[k], str) or len(row[k]) > 100000
                       or not row[k].strip() or "\x00" in row[k] for k in ("previous","text"))
                or row["id"] in seen or row["previous"] == row["text"]):
            raise ValueError("改稿须是本章中唯一、非空、确有改变的段落；不能清空译文")
        seen.add(row["id"])
    return changes


def prepare(bundle, repo, key, edition, chapter, base_head, base_manifest, patch, confirmed, source_catalog_url=None):
    if not confirmed:
        raise ValueError("请明确确认改稿具备公开分享权利")
    repo, patch = repo.resolve(), patch.absolute()
    if (patch.exists() or patch.is_symlink() or patch.resolve().is_relative_to(repo)):
        raise ValueError("请在目标书库外指定尚不存在的补丁文件")
    if (not re.fullmatch(r"[A-Za-z0-9_.-]{1,120}", key) or key in (".","..")
            or not re.fullmatch(r"[\w-]+", edition) or not safe_path(edition)
            or not re.fullmatch(r"[\w-]+", chapter) or len(chapter) > 128
            or not safe_path(chapter+".json")
            or not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", base_head)
            or not re.fullmatch(r"[0-9a-f]{64}", base_manifest)):
        raise ValueError("书号、版次、章节或完整底本摘要无效")
    if Path(os.fsdecode(git(repo,"rev-parse","--show-toplevel")).strip()).resolve() != repo:
        raise ValueError("--repo 必须指向目标 Git 书库根目录")
    head = git(repo,"rev-parse","--verify","HEAD").decode().strip()
    if head != base_head:
        raise ValueError("目标 HEAD 已变化，请重新核对改稿和底本")
    changes = reviewed_changes(bundle, key, edition, chapter, source_catalog_url)
    catalog_entry = git(repo,"ls-tree","-z",head,"--","catalog.json").split(b"\0")
    if len(catalog_entry) != 2 or catalog_entry[1] or not re.fullmatch(
            rb"(?:100644|100755) blob [0-9a-f]+\tcatalog\.json",catalog_entry[0]):
        raise ValueError("书库目录必须为已提交普通文件")
    if int(git(repo,"cat-file","-s",head+":catalog.json")) > 4*MIB:
        raise ValueError("书库目录超过 4 MiB")
    raw = git(repo,"show",head+":catalog.json")
    catalog = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_object)
    books = catalog["books"]
    if catalog["schema"] != 1 or not isinstance(books,list) or not 1 <= len(books) <= 10000:
        raise ValueError("书库目录格式无效")
    matches = [b for b in books if b["id"].casefold() == key.casefold()]
    if len(matches) != 1 or matches[0]["id"] != key:
        raise ValueError("需指定唯一且精确的已发布书号")
    selected = matches[0]
    book_path = selected["path"]
    if (not safe_path(book_path) or any(b is not selected and b["path"].casefold() == book_path.casefold() for b in books)
            or selected["locator"]["sha256"] != base_manifest):
        raise ValueError("目标书路径或底本 manifest 已变化")

    with TemporaryDirectory() as tmp:
        stage = Path(tmp)
        git(stage,"init","-q")
        (stage/"catalog.json").write_bytes(raw)
        folder = stage/book_path
        manifest, tree = restore_public_book(repo, head, folder, selected)
        relative = (version_dir(folder, edition) / (chapter + ".json")).relative_to(folder).as_posix()
        paths = ["catalog.json", f"{book_path}/manifest.json", f"{book_path}/{relative}"]
        if chapter not in manifest["chapters"] or relative not in tree:
            raise ValueError("仅可校订已发布的本章译文，不新建章节")
        target = folder/relative
        manifest_item = [f for f in manifest["files"] if f["path"] == relative]
        if len(manifest_item) != 1:
            raise ValueError("目标译文未登记在已发布清单")
        info = read_json(folder/"数据/项目.json")
        names = [name for name,_ in versions(folder)]
        if edition not in names:
            raise ValueError("版次不属于已发布原书")
        notices = []
        chapters = read_chapters(folder, folder/"数据/原文", notices)
        if notices or list(chapters) != manifest["chapters"]:
            raise ValueError("底本原文章节未通过验证")
        rows = {row["id"]:row for row in chapters[chapter]}
        current = read_json(target)
        if not isinstance(current,dict) or any(not isinstance(v,str) for v in current.values()) or set(current)-rows.keys():
            raise ValueError("目标译文不是有效段落映射")
        # Reject edits whose numeric fallback would silently change other editions.
        marker = record(folder, edition)
        if marker.is_file() and read_json(marker).get("pending"):
            raise ValueError("目标版仍有待定稿记录，请先完成独立发布")
        chains = {name:reader_chain(folder,name,info) for name in names}
        other = {name:reader_translation(folder,chain,chapter+".json")
                 for name,chain in chains.items() if name != edition and edition in chain}
        git(stage,"add","-f","--","catalog.json",book_path)
        base = git(stage,"write-tree").decode().strip()
        for name in paths:
            if git(stage,"show",base+":"+name) != (stage/name).read_bytes():
                raise ValueError("目标数据被 Git 属性转换，不能安全生成补丁")
        for change in changes:
            bid = change["id"]
            row = rows.get(bid)
            if (not row or row["kind"] not in TRANSLATABLE
                    or current.get(bid) != change["previous"]
                    or NOTE_REF.findall(change["text"]) != NOTE_REF.findall(row["text"])):
                raise ValueError("段落不可修改、旧译已变化或注码不匹配")
            current[bid] = change["text"]
        data = encode(current)
        item = manifest_item[0]
        total = manifest["bytes"] - item["bytes"] + len(data)
        if len(data) > 32*MIB or total > 160*MIB:
            raise ValueError("改稿后文件或全书超过大小限制")
        target.write_bytes(data)
        for name,before in other.items():
            if reader_translation(folder,chains[name],chapter+".json") != before:
                raise ValueError("改稿会改变其他版次的回退译文，请先独立定稿")
        item.update(bytes=len(data),sha256=digest(data))
        manifest["bytes"] = total
        manifest_bytes = encode(manifest)
        if len(manifest_bytes) > MIB:
            raise ValueError("单书清单超过 1 MiB")
        (folder/"manifest.json").write_bytes(manifest_bytes)
        selected["bytes"] = total
        selected["locator"]["sha256"] = digest(manifest_bytes)
        catalog_bytes = encode(catalog)
        if len(catalog_bytes) > 4*MIB:
            raise ValueError("目录超过 4 MiB")
        (stage/"catalog.json").write_bytes(catalog_bytes)
        git(stage,"add","-f","--",*paths)
        for name in paths:
            if git(stage,"show",":"+name) != (stage/name).read_bytes():
                raise ValueError("Git 属性转换破坏校验")
        changed = git(stage,"diff","--cached","--name-only","-z",base).decode().split("\0")
        if {p for p in changed if p} != set(paths):
            raise ValueError("补丁范围异常")
        if git(repo,"rev-parse","--verify","HEAD").decode().strip() != head:
            raise ValueError("生成期间目标 HEAD 已变化，请重新核对")
        diff = stage/"prepared.patch"
        with diff.open("wb") as stream:
            git(stage,"diff","--cached","--binary","--full-index","--no-ext-diff","--no-textconv",base,stdout=stream)
        with diff.open("rb") as src, patch.open("xb") as out:
            try:
                shutil.copyfileobj(src,out)
            except OSError:
                out.close()
                patch.unlink()
                raise
    print(f"目标书库 @ {head}；{key} / {edition} / {chapter}；请复核三文件补丁、原 HEAD 与权利；未写入或上传书库。")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("bundle",type=Path)
    p.add_argument("--repo",type=Path,required=True)
    p.add_argument("--id",required=True)
    p.add_argument("--edition",required=True)
    p.add_argument("--chapter",required=True)
    p.add_argument("--base-head",required=True)
    p.add_argument("--base-manifest",required=True)
    p.add_argument("--patch",type=Path,required=True)
    p.add_argument("--confirm-public-rights",action="store_true")
    p.add_argument("--source-catalog-url",help="公共读者改稿包的确切 canonical catalog.json URL（非中转镜像）")
    a=p.parse_args()
    try:
        prepare(a.bundle,a.repo,a.id,a.edition,a.chapter,a.base_head,a.base_manifest,a.patch,a.confirm_public_rights,a.source_catalog_url)
    except (ValueError,TypeError,OSError,KeyError,AttributeError,subprocess.CalledProcessError) as exc:
        p.exit(2,f"未生成段落投稿补丁：{exc}\n")
