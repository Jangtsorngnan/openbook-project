"""Generate POC Flutter assets from the single app/web source tree."""
import hashlib
import json
import re
import shutil
from pathlib import Path

mobile = Path(__file__).resolve().parent.parent
web = mobile.parent / "app" / "web"
dest = mobile / "assets" / "web_poc"
paths = sorted(web.iterdir())
if not paths or not (web / "index.html").is_file():
    raise SystemExit("app/web missing")
files = {}
for path in paths:
    if not path.is_file() or path.is_symlink() or not re.fullmatch(
        r"[A-Za-z0-9][A-Za-z0-9._-]*\.[A-Za-z0-9]+", path.name
    ):
        raise SystemExit(f"Unsupported asset: {path.name}")
    files[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
if dest.exists():
    shutil.rmtree(dest)
dest.mkdir(parents=True)
for path in paths:
    shutil.copyfile(path, dest / path.name)
    assert hashlib.sha256((dest / path.name).read_bytes()).hexdigest() == files[path.name]
(dest / "manifest.json").write_text(
    json.dumps({"files": files}, ensure_ascii=False, indent=2) + "\n",
    encoding="utf-8",
)
print(f"Staged {len(files)} original Web resources.")
