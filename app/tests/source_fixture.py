"""Two synthetic schema-1 sources for native and Web reader integration tests.

    python app/tests/source_fixture.py --export /tmp/books-v1
    python app/tests/source_fixture.py --export /tmp/books-v2 --revision 2 --fault file-hash
    python app/tests/source_fixture.py --serve 8766  # logs every request; Ctrl+C to stop

A/catalog.json and B/catalog.json each advertise the same book ID, title and
folder. Its source/translation text differs between the two sources. Only A's
selected book changes with --revision/--fault. The second book must not be
downloaded when selecting the first. For HTTPS-only clients, serve the export
through a test transport or mock HTTPS client; do not relax production checks.
"""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
from urllib.parse import unquote, urlsplit


def encode(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode()


def digest(blob):
    return hashlib.sha256(blob).hexdigest()


FAULTS = (
    "none", "manifest-hash", "file-hash", "file-size", "empty-path",
    "missing-file", "empty-original", "invalid-heading-level", "uppercase-original",
)
SHARED = "同一本书"
OTHER = "未选择的书"


def build_sources(revision=1, fault="none"):
    if fault not in FAULTS:
        raise ValueError(fault)
    routes = {}
    for source in ("A", "B"):
        entries = []
        for book_id, folder in (("shared", SHARED), ("untouched", OTHER)):
            selected = (source, book_id) == ("A", "shared")
            marker = f"{source}/{book_id}/r{revision if selected else 1}"
            meta = {"title": folder, "author": "Fixture", "public_source": source,
                    "source_language": "en", "target_language": "zh", "edition": "V1",
                    "edition_languages": {"V1": "zh", "JA": "ja"}}
            block = "C001-B0001"
            data = {"数据/项目.json": encode(meta),
                    "数据/原文/C001.json": encode([{"id": block, "kind": "paragraph", "text": f"Original {marker}"}]),
                    "数据/译文/zh/V1/C001.json": encode({block: f"中译 {marker}"}),
                    "数据/译文/ja/JA/C001.json": encode({block: f"日本語 {marker}"})}
            if selected and fault == "empty-original":
                data["数据/原文/C001.json"] = encode([None])
            if selected and fault == "invalid-heading-level":
                data["数据/原文/C001.json"] = encode([
                    {"id": block, "kind": "heading", "level": "not a number", "text": "Invalid heading"}
                ])
            if selected and fault == "uppercase-original":
                data["数据/原文/C001.JSON"] = data.pop("数据/原文/C001.json")
            files = [{"path": path, "bytes": len(blob), "sha256": digest(blob)} for path, blob in data.items()]
            entry = files[-1]
            if selected:
                if fault == "file-size":
                    entry["bytes"] += 1
                elif fault == "empty-path":
                    entry["path"] = ""
                elif fault == "file-hash":
                    # Corrupt only the served bytes; keep the length unchanged.
                    data[entry["path"]] = data[entry["path"]][:-1] + b"!"
                elif fault == "missing-file":
                    del data[entry["path"]]
            size = sum(f["bytes"] for f in files)
            manifest = encode({"schema": 1, "id": book_id, "edition": "V1", "chapters": ["C001"],
                               "bytes": size, "files": files, "edition_languages": meta["edition_languages"]})
            locator = {"kind": "repo-relative", "manifest": f"{folder}/manifest.json", "sha256": digest(manifest)}
            entries.append({"id": book_id, "path": folder, "title": folder, "source_language": "en",
                            "target_language": "zh", "edition": "V1", "edition_languages": meta["edition_languages"],
                            "translation_languages": ["zh", "ja"], "author": "Fixture", "chapter_count": 1,
                            "bytes": size, "locator": locator})
            routes[f"{source}/{folder}/manifest.json"] = manifest + (b" " if selected and fault == "manifest-hash" else b"")
            routes.update({f"{source}/{folder}/{path}": blob for path, blob in data.items()})
        routes[f"{source}/catalog.json"] = encode({"schema": 1, "books": entries})
    return routes


def serve(routes, port):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            key = unquote(urlsplit(self.path).path).lstrip("/")
            content = routes.get(key)
            if content is None:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(content)))
            self.end_headers()
            self.wfile.write(content)

    with ThreadingHTTPServer(("127.0.0.1", port), Handler) as server:
        print(f"Listening on http://127.0.0.1:{server.server_port} (A/catalog.json, B/catalog.json)", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--export", type=Path, help="write to a new directory for mocked HTTPS transports")
    mode.add_argument("--serve", type=int, metavar="PORT", help="serve read-only routes on loopback")
    parser.add_argument("--revision", type=int, default=1)
    parser.add_argument("--fault", choices=FAULTS, default="none")
    args = parser.parse_args()
    routes = build_sources(args.revision, args.fault)
    if args.export is None:
        serve(routes, args.serve)
    else:
        args.export.mkdir(parents=True, exist_ok=False)
        for route, blob in routes.items():
            path = args.export / route
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(blob)
