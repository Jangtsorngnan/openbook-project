"""Independent Rust HTTP contract tests using synthetic data only.

Run from the project root:
    python app/tests/contract.py --rust-bin app/target/debug/openbook-server
    python app/tests/contract.py --rust-bin ... --direct
"""
import argparse
import base64
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
import http.client
import json
import ipaddress
import os
from pathlib import Path
import socket
import shutil
import subprocess
import tempfile
import time
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[2]
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGNkaGBgYGBgYmBgYGBgAAAGKgCE5tEtPAAAAABJRU5ErkJggg==")
IMAGE = hashlib.sha256(PNG).hexdigest()[:32] + ".png"
SECRET = "synthetic-private-value"
PASSWORD = "synthetic-admin-pass-1"


def write_json(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, ensure_ascii=False), encoding="utf-8")


def site_fixture(root):
    data = root / "site"
    books = data / "books"
    for key, public in (("public-book", True), ("private-book", False)):
        book = books / key
        metadata = {
            "id": key, "title": "中文書📚 / Écriture", "author": "仮名", "edition": "V2",
            "public": public, "start": "C001", "color": 2, "count": 2,
            "toc": [{"id": "C001", "title": "序章", "order": 1},
                    {"id": "第二章", "title": "第二章", "order": 2}],
            "public_tags": [" 哲学 ", "AI", "ai", "  中文  研究 ", False],
            "public_source": " 公共 來源 ", "private_tags": [SECRET], "import_digest": SECRET,
        }
        if not public:
            metadata["title"] = SECRET
        write_json(book / "book.json", metadata)
        write_json(book / "数据/原文/C001.json", [
            {"id": "a", "kind": "heading", "text": "I — début", "level": 1},
            {"id": "b", "kind": "paragraph", "text": "汉字 & emoji 😺 / café [^1]"},
            {"id": "c", "kind": "figure", "text": "", "image": IMAGE},
            {"id": "d", "kind": "gap"},
        ])
        write_json(book / "数据/译文/zh/V2/C001.json", {"a": "第一章", "b": "譯文🐲 [^1]"})
        write_json(book / "数据/原文/第二章.json",
                   [{"id": "e", "kind": "paragraph", "text": "No translation."}])
        resources = book / "数据/资源"
        resources.mkdir(parents=True)
        (resources / "封面.png").write_bytes(PNG)
        (resources / IMAGE).write_bytes(PNG)
    write_json(books / ".hidden/book.json", {"id": ".hidden", "title": SECRET})
    return data


def account_fixture(data):
    salt = bytes(range(16))
    digest = hashlib.scrypt(PASSWORD.encode(), salt=salt, n=2**15, r=8, p=3,
                            maxmem=80*1024*1024).hex()
    write_json(data / "account.json", {"salt": salt.hex(), "hash": digest})


def direct_fixture(root):
    books = root / "direct"
    book = books / "中文書 café"
    base = book / "数据"
    key = "b123456789abc"
    write_json(base / "项目.json", {
        "reader_id": key, "title": "双语书", "author": "作者", "edition": "V2",
        "public_tags": [" 哲学 ", "AI", "ai"], "public_source": " 公共 来源 ",
        "private_tags": [SECRET], "source_language":"en", "target_language":"zh",
        "edition_languages":{"V3":"ja","EMPTY":"fr","MISSING":"ko"},
    })
    rows = {"order": 2, "blocks": [
        {"id": "a", "kind": "heading", "text": "I", "level": 1},
        {"id": "b", "kind": "heading", "text": "Part One", "level": 2},
        {"id": "c", "kind": "heading", "text": "1 Chapter", "level": 1},
        {"id": "d", "kind": "paragraph", "text": "original D"},
        {"id": "picture", "kind": "figure", "asset": "数据/资源/direct.png"},
    ]}
    write_json(base / "原文/C002.json", rows)
    write_json(base / "译文/zh/V1/C002.json", {"a": "一", "c": "旧章名", "d": "旧译🌿"})
    write_json(base / "译文/zh/V2/C002.json", {"c": "新章名", "d": ""})
    write_json(base / "原文/C001.json", {"order": 1, "blocks": [
        {"id": "intro", "kind": "paragraph", "text": "Preface"}]})
    write_json(base / "译文/zh/V1/C001.json", {"intro": "前言"})
    write_json(base / "译文/zh/V2/C001.json", {})
    write_json(base / "译文/ja/V3/C002.json", {"d":"日本語"})
    write_json(base / "译文/fr/EMPTY/C001.json", {"intro":" "})
    mono=books/"source-only"/"数据"
    write_json(mono / "项目.json", {"reader_id":"b999999999999","title":"Original only","source_language":"fr","target_language":"zh"})
    write_json(mono / "原文/C001.json", [{"id":"a","kind":"paragraph","text":"Bonjour"}])
    resources = base / "资源"
    resources.mkdir(parents=True)
    (resources / "封面.png").write_bytes(PNG)
    picture = resources / "direct.png"
    picture.write_bytes(PNG)
    canonical = str(picture.resolve())
    if os.name == "nt" and not canonical.startswith("\\\\?\\"):
        # Rust canonicalizes Windows file paths into the extended namespace.
        # Python's pathlib returns the shorter spelling for the same file.
        canonical = ("\\\\?\\UNC\\" + canonical[2:]
                     if canonical.startswith("\\\\") else "\\\\?\\" + canonical)
    image_name = hashlib.sha256(canonical.encode()).hexdigest()[:32] + ".png"
    return books, key, image_name


@dataclass(frozen=True)
class Case:
    name: str
    path: str
    status: int
    mime: str = ""
    check: object = None


def expect_secret_free(value):
    assert SECRET not in repr(value), "private data leaked"


def site_shelf(value):
    assert value["direct_view"] is False
    assert value["ai_available"] is False
    expect_secret_free(value)
    assert value["admin"] is False
    assert len(value["books"]) == 1
    book = value["books"][0]
    assert book["id"] == "public-book"
    assert book["public_tags"] == ["哲学", "AI", "中文 研究"]
    assert book["public_source"] == "公共 來源"


def site_detail(value):
    expect_secret_free(value)
    assert value["title"] == "中文書📚 / Écriture"
    assert value["toc"][1]["id"] == "第二章"
    assert value["public_tags"] == ["哲学", "AI", "中文 研究"]


def site_chapter(value):
    assert value[1]["text"] == "汉字 & emoji 😺 / café [^1]"
    assert value[1]["translated"] == "譯文🐲 [^1]"
    assert value[2]["image"] == IMAGE
    assert value[3]["translated"] == ""


def direct_shelf(value):
    assert value["direct_view"] is True
    expect_secret_free(value)
    assert value["admin"] is False
    assert len(value["books"]) == 2
    book = next(b for b in value["books"] if b["id"]=="b123456789abc")
    assert book["edition"] == "V2"
    assert book["editions"] == ["V3", "V2", "V1", "EMPTY"]
    assert book["translation_languages"] == ["ja","zh"]
    assert book["source_language"] == "en"
    assert book["edition_languages"] == {"V1":"zh","V2":"zh","V3":"ja","EMPTY":"fr"}
    mono = next(b for b in value["books"] if b["id"]=="b999999999999")
    assert mono["source_language"] == "fr" and mono["translation_languages"] == [] and mono["edition_languages"] == {}
    assert book["public_tags"] == ["哲学", "AI"]


def direct_detail(value):
    expect_secret_free(value)
    assert [x["id"] for x in value["toc"]] == ["C001", "C002"]
    assert value["toc"][1]["title"] == "新章名"


def static_cases():
    return [
        Case("home", "/", 200, "text/html"),
        Case("offline worker", "/offline-worker.js", 200, "text/javascript"),
        Case("app JS", "/web/app.js", 200, "text/javascript"),
        Case("reader JS", "/web/reader.js", 200, "text/javascript"),
        Case("CSS", "/web/style.css", 200, "text/css"),
        Case("icon", "/web/icon.svg", 200, "image/svg+xml"),
        Case("missing static", "/web/missing-resource.js", 404),
        Case("static traversal", "/web/%2e%2e/Cargo.toml", 404),
        Case("encoded static traversal", "/web/%2E%2E%2FCargo.toml", 404),
    ]


def site_cases():
    prefix = "/api/book/public-book"
    private = "/api/book/private-book"
    return static_cases() + [
        Case("shelf", "/api/books", 200, "application/json", site_shelf),
        Case("book", prefix, 200, "application/json", site_detail),
        Case("chapter", prefix + "/chapter/C001", 200, "application/json", site_chapter),
        Case("unicode chapter / missing translation", prefix + "/chapter/" + quote("第二章"),
             200, "application/json", lambda value: value[0]["translated"] == ""),
        Case("cover", prefix + "/cover", 200, "image/png"),
        Case("figure", prefix + "/image/" + IMAGE, 200, "image/png"),
        Case("missing book", "/api/book/missing", 404),
        Case("missing chapter", prefix + "/chapter/missing", 404),
        Case("missing image", prefix + "/image/" + "f"*32 + ".png", 404),
        Case("private book", private, 404),
        Case("private chapter", private + "/chapter/C001", 404),
        Case("private cover", private + "/cover", 404),
        Case("private image", private + "/image/" + IMAGE, 404),
        Case("encoded book traversal", "/api/book/%2E%2E%2Fprivate-book", 404),
        Case("encoded chapter traversal", prefix + "/chapter/%2e%2e%2fbook.json", 404),
        Case("encoded image traversal", prefix + "/image/%2e%2e%2fbook.json", 404),
    ]


def direct_cases(key, image_name):
    prefix = "/api/book/" + key
    return [
        Case("direct shelf", "/api/books", 200, "application/json", direct_shelf),
        Case("direct book", prefix, 200, "application/json", direct_detail),
        Case("direct edition switch", prefix + "?edition=V1", 200, "application/json",
             lambda value: value["edition"] == "V1" and value["toc"][1]["title"] == "旧章名"),
        Case("direct source only", "/api/book/b999999999999/chapter/C001", 200, "application/json",
             lambda value: value[0]["text"]=="Bonjour" and value[0]["translated"]==""),
        Case("direct Japanese edition", prefix + "/chapter/C002?edition=V3", 200, "application/json",
             lambda value: value[3]["translated"]=="日本語" and value[2]["translated"]==""),
        Case("direct invalid edition", prefix + "?edition=missing", 400),
        Case("direct chapter", prefix + "/chapter/C002", 200, "application/json",
             lambda value: value[2]["translated"] == "新章名" and value[3]["translated"] == "" and value[4]["image"] == image_name),
        Case("direct cover", prefix + "/cover", 200, "image/png"),
        Case("direct figure", prefix + "/image/" + image_name, 200, "image/png"),
        Case("direct missing book", "/api/book/nonexistent", 404),
        Case("direct missing chapter", prefix + "/chapter/missing", 404),
    ]


def request(port, path, method="GET", body=None, headers=None, host="127.0.0.1"):
    conn = http.client.HTTPConnection(host, port, timeout=5)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        return response.status, dict((k.lower(), v) for k,v in response.getheaders()), response.read()
    finally:
        conn.close()


def unused_port(host="127.0.0.1"):
    with socket.socket() as sock:
        sock.bind((host, 0))
        return sock.getsockname()[1]


@contextmanager
def server(root, data, binary, direct=None, site_only_flag=True, workspace=None,
           host="127.0.0.1", shared=None, shared_env=False, ai=False, wan_proxy_offline=False):
    port = unused_port(host)
    env = {k: v for k,v in os.environ.items() if not k.startswith("OBL_")}
    env["OBL_DATA"] = str(data)
    env["OBL_WEB_DIR"] = str(ROOT / "app/web")
    if wan_proxy_offline:
        # Emulate unavailable outbound HTTP(S) transport, not a disabled
        # network interface: direct RFC1918 requests to this process must
        # keep working while its configured upstream proxy is unreachable.
        dead_proxy = "http://127.0.0.1:" + str(unused_port())
        for name in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
            env[name] = dead_proxy
        env["NO_PROXY"] = env["no_proxy"] = ""
    if ai:
        env["OBL_ENABLE_AI"] = "1"
    if direct:
        env["OBL_BOOKS_DIR"] = str(direct)
    command = [str(binary), "serve", "--host", host, "--port", str(port)]
    if shared:
        if shared_env:
            env["OBL_SHARED_LIBRARY_DIR"] = str(shared)
        else:
            command += ["--shared-library-dir", str(shared)]
    elif workspace:
        command += ["--library-dir", str(workspace)]
    elif not direct and site_only_flag:
        command += ["--site-only"]
    name = "rust" + ("-direct" if direct else "-site") + ".log"
    with (root / name).open("w+") as log:
        proc = subprocess.Popen(command, cwd=ROOT / "app", env=env,
                                stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(100):
                if proc.poll() is not None:
                    log.seek(0)
                    raise RuntimeError(log.read())
                try:
                    if request(port, "/", host=host)[0] == 200:
                        break
                except OSError:
                    pass
                time.sleep(.05)
            else:
                log.seek(0)
                raise RuntimeError("server did not start: " + log.read())
            yield port
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def decode(mime, body):
    return json.loads(body) if mime == "application/json" else body


def mime_type(headers):
    mime = headers.get("content-type", "").split(";")[0].lower()
    return "text/javascript" if mime == "application/javascript" else mime


def execute(port, cases, host="127.0.0.1"):
    for case in cases:
        status, headers, body = request(port, case.path, host=host)
        assert status == case.status, f"{case.name}: expected {case.status}, got {status} {body[:300]}"
        if case.path == "/offline-worker.js":
            assert headers.get("content-type", "").split(";")[0] == "text/javascript", "service worker must preserve exact media type"
        if case.mime:
            assert mime_type(headers) == case.mime, f"{case.name}: bad Content-Type {headers}"
        expect_secret_free(body)
        if status == 200:
            assert headers.get("cache-control") == "no-store", f"{case.name}: cache policy"
            assert headers.get("x-content-type-options") == "nosniff", f"{case.name}: nosniff"
            assert headers.get("referrer-policy") == "no-referrer", f"{case.name}: referrer policy"
            assert headers.get("content-security-policy"), f"{case.name}: missing CSP"
        if status == 200:
            if case.path == "/":
                assert body == (ROOT / "app/web/index.html").read_bytes()
            elif case.path == "/offline-worker.js":
                assert body == (ROOT / "app/web/offline-worker.js").read_bytes()
            elif case.path.startswith("/web/"):
                assert body == (ROOT / "app" / case.path.lstrip("/")).read_bytes()
            elif case.mime == "image/png":
                assert body == PNG
        value = decode(case.mime, body)
        if case.check:
            assert case.check(value) is not False, f"{case.name}: explicit check failed"
        print("  PASS", case.name)


def snapshot(path):
    """Compare all disposable fixture files, including link targets and new files."""
    return {
        obj.relative_to(path).as_posix():
            ("link", os.readlink(obj)) if obj.is_symlink() else
            ("file", hashlib.sha256(obj.read_bytes()).hexdigest()) if obj.is_file() else
            ("dir", "")
        for obj in path.rglob("*")
        if obj.relative_to(path).as_posix() != ".openbook-server.lock"
    }


def rust_security(port, data, direct, read_only):
    """Security invariants for the reader service."""
    root = direct or data
    if not direct:
        outside = data.parent / "outside"
        outside.mkdir(exist_ok=True)
        (outside / "secret.png").write_bytes(SECRET.encode())
        write_json(outside / "book.json", {"id": "linked-book", "title": SECRET, "public": True})
        (data / "books/linked-book").symlink_to(outside, target_is_directory=True)
        resources = data / "books/public-book/数据/资源"
        malicious_image = "f" * 32 + ".png"
        (resources / malicious_image).symlink_to(outside / "secret.png")
        paths = [
            "/api/book/linked-book",
            "/api/book/public-book/image/" + malicious_image,
            "/api/book/public-book/chapter/%00",
            "/api/book/public-book/chapter/%252e%252e%252fbook.json",
            "/web/%252e%252e%252fCargo.toml",
            "/api/offline/book/private-book",
        ]
        for path in paths:
            status, _, body = request(port, path)
            assert status in (400, 403, 404, 405, 501), (path, status)
            expect_secret_free(body)
            print("  PASS Rust-only denial", path)
        _, _, body = request(port, "/api/books")
        assert b"linked-book" not in body
        expect_secret_free(body)
        print("  PASS Rust-only symlink excluded from shelf")
    prefix = "/api/book/" + ("b123456789abc" if direct else "public-book")
    requests = [
        ("POST", "/api/login", {"password": "not-a-real-password"}),
        ("POST", "/api/logout", {}),
        ("PUT", prefix, {"public": False}),
        ("PATCH", prefix + "/chapter/" + ("C002" if direct else "C001"),
         {"id": "a", "previous": "", "text": "UNSUPPORTED-WRITE"}),
        ("PATCH", prefix + "/chapter/C001/contributions",
         {"edition": "V2", "selected": [{"id": "a", "previous": "", "text": "UNSUPPORTED-WRITE"}]}),
        ("PATCH", prefix + "/chapter/C001/contributions/undo",
         {"edition": "V2", "transaction": "1" * 32}),
        ("DELETE", prefix, {}),
    ]
    before = snapshot(data)
    direct_before = snapshot(root) if direct else None
    for method, path, payload in requests:
        status, _, _ = request(port, path, method, json.dumps(payload),
                               {"Content-Type": "application/json", "X-OBL": "1"})
        if path == "/api/logout" and not read_only:
            # Logout is safe and idempotent for an unauthenticated caller.
            allowed = (200, 400, 401, 403, 404, 405, 501)
        else:
            allowed = (400, 401, 403, 404, 405, 501)
        assert status in allowed, (method, path, status)
        print("  PASS Rust-only guest write/no-op", method, path)
    assert snapshot(data) == before, "unsupported write mutated site data"
    if direct:
        assert snapshot(root) == direct_before, "unsupported write mutated direct data"
    print("  PASS Rust-only write immutability")


def check_auth_offline(port):
    """Verify admin authentication and offline manifest contracts."""
    # Old account.json must work; credentials are synthetic and never printed.
    h = {"Content-Type": "application/json", "X-OBL": "1"}
    login = "/api/login"
    body = json.dumps({"password": PASSWORD})
    status, headers, _ = request(port, login, "POST", body, h)
    assert status == 200, "existing account hash must authenticate"
    cookie = headers["set-cookie"]
    assert "httponly" in cookie.lower() and "samesite=strict" in cookie.lower()
    auth = {"Cookie": cookie.split(";", 1)[0]}
    status, _, body = request(port, "/api/books", headers=auth)
    value = json.loads(body)
    assert status == 200 and value["admin"] is True
    assert {x["id"] for x in value["books"]} == {"public-book", "private-book"}
    status, _, _ = request(port, "/api/book/private-book", headers=auth)
    assert status == 200
    # Even administrators cannot turn a private book into a downloadable cache.
    status, _, _ = request(port, "/api/offline/book/private-book", headers=auth)
    assert status == 404
    status, _, _ = request(port, "/api/logout", "POST", "{}", h | auth)
    assert status == 200
    status, _, _ = request(port, "/api/book/private-book", headers=auth)
    assert status == 404, "logout must revoke session"
    status, _, _ = request(port, login, "POST", json.dumps({"password": "wrong"}), h)
    assert status == 401
    status, _, _ = request(port, login, "POST", json.dumps({"password": PASSWORD}), {})
    assert status == 403, "missing X-OBL guard"
    print("  PASS auth compatibility and guest visibility")
    # Independent wire/hash validation: the JS service worker uses raw bytes.
    status, _, body = request(port, "/api/offline/book/public-book")
    assert status == 200
    manifest = json.loads(body)
    assert manifest["book"]["id"] == "public-book" and manifest["book"]["public"] is True
    assert len(manifest["revision"]) == 64
    expect_secret_free(manifest)
    expected_paths = {"/api/book/public-book", "/api/book/public-book/chapter/C001",
                      "/api/book/public-book/chapter/" + quote("第二章"),
                      "/api/book/public-book/cover", "/api/book/public-book/image/" + IMAGE}
    assert set(manifest["files"]) == expected_paths
    for path, info in manifest["files"].items():
        status, _, payload = request(port, path)
        assert status == 200
        assert info["bytes"] == len(payload), f"offline length mismatch: {path}"
        assert info["sha256"] == hashlib.sha256(payload).hexdigest(), f"offline hash mismatch: {path}"
    print("  PASS offline manifest matches response bytes")


def lan_interface():
    """Choose an actual RFC1918 bind address without external network traffic."""
    candidates = []
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            # UDP connect only chooses the local route; no packet is transmitted.
            sock.connect(("192.0.2.1", 9))
            candidates.append(sock.getsockname()[0])
    except OSError:
        pass
    try:
        candidates.extend(result[4][0] for result in socket.getaddrinfo(
            socket.gethostname(), None, socket.AF_INET, socket.SOCK_STREAM))
    except OSError:
        pass
    private = tuple(ipaddress.ip_network(net) for net in
                    ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))
    for address in candidates:
        if not any(ipaddress.ip_address(address) in net for net in private):
            continue
        try:
            unused_port(address)
            return address
        except OSError:
            pass
    return None


def check_shared_startup(root, binary, books):
    """Invalid/conflicting configurations fail before binding or touching site data."""
    blank = root / "invalid-shared-site"
    env = {k: v for k,v in os.environ.items() if not k.startswith("OBL_")}
    env.update(OBL_DATA=str(blank), OBL_WEB_DIR=str(ROOT / "app/web"))
    share = ["--shared-library-dir", str(books)]
    private_host = lan_interface() or "192.168.253.253"
    cases = [
        ("wildcard", "0.0.0.0", share, {}),
        ("loopback", "127.0.0.1", share, {}),
        ("public", "8.8.8.8", share, {}),
        ("missing shared directory", private_host,
         ["--shared-library-dir", str(root / "missing-shared")], {}),
        ("site-only conflict", private_host, share + ["--site-only"], {}),
        ("personal library conflict", private_host,
         share + ["--library-dir", str(books)], {}),
        ("existing direct mode conflict", private_host, share, {"OBL_BOOKS_DIR": str(books)}),
    ]
    for label, host, flags, extra_env in cases:
        args = [str(binary), "serve", "--host", host, "--port", str(unused_port()), *flags]
        result = subprocess.run(args, cwd=ROOT/"app", env=env | extra_env, capture_output=True,
                                text=True, encoding="utf-8", errors="replace", timeout=12)
        assert result.returncode != 0 and not blank.exists(), (label, result.stdout, result.stderr)
        print("  PASS shared startup rejection:", label)


def browser_shared_resilience(runtime, chromium, origin, github_id, expect):
    """Real LAN HTTP, two viewport sizes; only WAN and OS picker are isolated."""
    key="b123456789abc"
    # Start with a genuinely blocked upgrade on the disposable context's IDB
    # database. Keep the LAN server and all of its real endpoints reachable.
    browser=runtime.chromium.launch(executable_path=chromium,headless=True,args=["--no-proxy-server"])
    try:
        for width in (390,1440):
            context=browser.new_context(viewport={"width":width,"height":844},service_workers="block")
            try:
                holder=context.new_page()
                holder.goto(origin+"/web/icon.svg",wait_until="domcontentloaded")
                holder.evaluate("""async()=>{
                    const req=indexedDB.open('openbook-private-library',1);
                    window.__contractHeldDB=await new Promise((resolve,reject)=>{
                        req.onsuccess=()=>resolve(req.result);req.onerror=()=>reject(req.error);
                    });
                    window.__contractHeldDB.onversionchange=()=>{};
                    localStorage.setItem('obl.publicSource','auto');
                    localStorage.setItem('obl.shelf','catalog');
                }""")
                page=context.new_page()
                remote=[];pending=[]
                def block_wan(route):
                    address=route.request.url
                    if not address.startswith(origin+"/") or address.startswith(origin+"/api/public-"):
                        remote.append(address)
                        pending.append(route)  # leave genuine browser fetch pending, not fabricated catalog
                        return
                    route.continue_()
                page.route("**/*",block_wan)
                card=page.locator("#grid").get_by_role("heading",name="双语书",exact=True)
                def read_lan():
                    expect(card).to_be_visible(timeout=5000)
                    card.click(timeout=5000)
                    expect(page.locator("#content")).to_contain_text("Preface",timeout=5000)
                def shelf(name,mode):
                    page.locator('#shelves [data-shelf="'+mode+'"]').click()
                    expect(page.locator("#shelfName")).to_have_text(name,timeout=5000)
                page.goto(origin+"/",wait_until="domcontentloaded")
                assert page.evaluate("!window.isSecureContext")
                read_lan()
                assert not remote, ("automatic shared source contacted WAN",remote)
                page.locator("#btn-library").click()
                shelf("私人书架","local")
                expect(page.locator("#sourceAvailability")).to_contain_text("本机私人书库暂不可用",timeout=6500)
                assert not remote, ("private shelf contacted WAN",remote)
                # A stored explicit subscription must remain dormant on private startup.
                page.evaluate("(id)=>{localStorage.setItem('obl.publicSource',id);localStorage.setItem('obl.shelf','local')}",github_id)
                page.reload(wait_until="domcontentloaded")
                expect(page.locator("#shelfName")).to_have_text("私人书架",timeout=5000)
                expect(page.locator("#sourceAvailability")).to_contain_text("本机私人书库暂不可用",timeout=6500)
                assert not remote,"saved subscription probed on private startup"
                # Explicit saved Git source: its pending WAN probe must not
                # block real LAN chapter navigation, even while IDB is blocked.
                shelf("公共书架","catalog")
                expect(card).to_be_visible(timeout=5000)
                expect(page.locator("#sourceAvailability")).to_contain_text("当前显示本站书库",timeout=5000)
                # Ensure a real request was in flight, and then enter LAN book.
                deadline=time.monotonic()+5
                while not remote and time.monotonic()<deadline:
                    page.wait_for_timeout(50)
                assert remote, "explicit saved source was never probed"
                read_lan()
                assert page.locator("#content").is_visible()
                page.locator("#btn-library").click()
                # Release only blocked WAN, leaving actual LAN transport intact.
                for route in pending:
                    try:route.abort()
                    except Exception:pass  # navigation can already cancel a probe
                pending.clear()
                expect(card).to_be_visible(timeout=5000)
                expect(page.locator("#sourceAvailability")).to_contain_text("订阅源暂不可用",timeout=15000)
                holder.evaluate("window.__contractHeldDB.close()")
                print(f"  PASS LAN-first catalog/read with blocked IDB and pending/rejected WAN at {width}")
            finally:
                context.close()
    finally:
        browser.close()
    # Keep the actual LAN origin. Test-only Chromium secure-context override
    # permits real IndexedDB + OPFS handles, without a real disk picker.
    browser=runtime.chromium.launch(executable_path=chromium,headless=True,args=[
        "--no-proxy-server","--unsafely-treat-insecure-origin-as-secure="+origin])
    try:
        for width in (390,1440):
            context=browser.new_context(viewport={"width":width,"height":844},service_workers="block")
            try:
                page=context.new_page()
                page.add_init_script("""(() => {
                    const proto=FileSystemHandle.prototype;
                    Object.defineProperty(proto,'queryPermission',{configurable:true,value:async()=> 'granted'});
                    Object.defineProperty(proto,'requestPermission',{configurable:true,value:async()=> 'granted'});
                    window.showDirectoryPicker=async()=> (await navigator.storage.getDirectory())
                        .getDirectoryHandle('removed-volume-fixture',{create:true});
                })()""")
                remote=[];site_reads=[]
                def isolated(route):
                    address=route.request.url
                    if not address.startswith(origin+"/") or address.startswith(origin+"/api/public-"):
                        remote.append(address);return route.abort()
                    if address.startswith(origin+"/api/book/"+key) and "/cover" not in address:
                        site_reads.append(address)
                    route.continue_()
                page.route("**/*",isolated)
                page.goto(origin+"/",wait_until="domcontentloaded")
                assert page.evaluate("window.isSecureContext && !!crypto.subtle")
                card=page.locator("#grid").get_by_role("heading",name="双语书",exact=True)
                expect(card).to_be_visible(timeout=5000)
                awaitable=page.evaluate("""async id=>{
                    const {openBrowserLibrary}=await import('/web/browser-library.js?v=8');
                    const lib=await openBrowserLibrary();
                    const bytes=x=>new TextEncoder().encode(JSON.stringify(x));
                    const files=new Map([
                        ['数据/项目.json',bytes({reader_id:id,title:'双语书',author:'合成私人副本',edition:'V2',source_language:'en',target_language:'zh',start:'C001'})],
                        ['数据/原文/C001.json',bytes([{id:'intro',kind:'paragraph',text:'PRIVATE_OLD_SOURCE'}])],
                        ['数据/译文/zh/V2/C001.json',bytes({intro:'PRIVATE_OLD_TRANSLATION'})],
                        ['数据/原文/C002.json',bytes([{id:'d',kind:'paragraph',text:'PRIVATE_OLD_SOURCE'}])],
                        ['数据/译文/zh/V2/C002.json',bytes({d:'PRIVATE_OLD_TRANSLATION'})]
                    ]);
                    const saved=await lib.saveBook({id,files});
                    lib.close();
                    localStorage.setItem('obl.publicSource','auto');
                    localStorage.setItem('obl.shelf','catalog');
                    return {id:saved.id,storage:saved.storage||'idb',local:saved.local};
                }""",key)
                assert awaitable=={"id":key,"storage":"idb","local":True},awaitable
                page.reload(wait_until="domcontentloaded")
                expect(card).to_be_visible(timeout=5000)
                def shelf(name,mode):
                    page.locator('#shelves [data-shelf="'+mode+'"]').click()
                    expect(page.locator("#shelfName")).to_have_text(name,timeout=5000)
                link=page.locator(f'#grid .card[data-book-id="{key}"] .book-link')
                def visible_chapter(origin_kind):
                    page.wait_for_function("(kind)=>location.hash.endsWith('/~'+kind)",arg=origin_kind,timeout=5000)
                    chapter=page.evaluate("location.hash.split('/')[3]")
                    assert chapter in ("C001","C002"),chapter
                    expected=("PRIVATE_OLD_TRANSLATION" if origin_kind=="private" else
                             "Preface" if chapter=="C001" else "新章名")
                    expect(page.locator("#content")).to_contain_text(expected,timeout=6500)
                    if origin_kind=="public":
                        expect(page.locator("#content")).not_to_contain_text("PRIVATE_OLD_TRANSLATION")
                    return chapter
                def cross_chapter(kind):
                    prior=visible_chapter(kind)
                    target="C002" if prior=="C001" else "C001"
                    page.locator("#chapter-nav ."+("next" if prior=="C001" else "prev")).click()
                    page.wait_for_function("(p)=>location.hash.includes('/'+p[0]+'/~'+p[1])",arg=[target,kind],timeout=5000)
                    assert visible_chapter(kind)==target
                def open_public():
                    shelf("公共书架","catalog")
                    expect(card).to_have_count(1)
                    assert link.get_attribute("href").endswith("/~public")
                    site_reads.clear()
                    link.click()
                    visible_chapter("public")
                    assert any("/chapter/" in u for u in site_reads), "public book did not use real LAN chapter endpoint"
                def open_private():
                    shelf("私人书架","local")
                    expect(card).to_have_count(1,timeout=6500)
                    assert link.get_attribute("href").endswith("/~private")
                    site_reads.clear()
                    link.click()
                    visible_chapter("private")
                    assert not site_reads, ("private book wrongly fetched LAN same ID",site_reads)
                open_public();cross_chapter("public");page.locator("#btn-library").click()
                open_private();cross_chapter("private")
                page.reload(wait_until="domcontentloaded")
                visible_chapter("private")
                assert not site_reads,"private deep link reloaded public book"
                page.locator("#btn-library").click()
                open_public();page.locator("#btn-library").click()
                shelf("私人书架","local")
                # Associate actual disposable folder, then remove it while the
                # saved browser handle still claims granted permission.
                if not page.locator("#advancedSearch").evaluate("(node)=>node.open"):
                    page.locator("#advancedSearch > summary").click()
                page.locator("#sourcesButton").click()
                page.locator("#directoryChoose").click()
                expect(page.locator("#directoryStatus")).to_have_text("已授权",timeout=10000)
                page.locator("#closeSources").click()
                expect(card).to_have_count(0,timeout=10000) # readable chosen folder is authoritative
                page.evaluate("""async()=>{
                    const root=await navigator.storage.getDirectory();
                    await root.removeEntry('removed-volume-fixture',{recursive:true});
                }""")
                page.reload(wait_until="domcontentloaded")
                expect(page.locator("#shelfName")).to_have_text("私人书架",timeout=5000)
                expect(page.locator("#sourceAvailability")).to_contain_text("已关联目录暂不可读",timeout=7000)
                open_private();page.locator("#btn-library").click()
                open_public()
                page.goto(origin+"/#/read/"+key+"/C001",wait_until="domcontentloaded")
                assert visible_chapter("public")=="C001","legacy direct link no longer opens public book"
                assert not remote, ("automatic or private source contacted WAN",remote)
                print(f"  PASS same-ID actual LAN/IDB reads and removed directory cache at {width}")
            finally:
                context.close()
    finally:
        browser.close()


def browser_shared_shelf(host, port):
    """Actual insecure LAN Chromium and controlled Git fixture, no external traffic."""
    chromium = (os.getenv("OPENBOOK_CHROMIUM") or shutil.which("google-chrome") or shutil.which("chromium")
                or shutil.which("chromium-browser"))
    try:
        from playwright.sync_api import sync_playwright, expect
    except ImportError:
        print("SKIP LAN browser: Playwright unavailable (covered on Linux x64 CI)")
        return
    if not chromium:
        print("SKIP LAN browser: system Chromium unavailable (covered on Linux x64 CI)")
        return
    from runpy import run_path
    from urllib.parse import unquote, urlsplit
    git_fixture = run_path(str(ROOT/"app/tests/public-source-browser.py"))["fixture"]("远端样本")
    official = "https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/"
    gitee_api = "https://gitee.com/api/v5/repos/bywms233_admin/openbook-public-library/contents/"
    github_id = hashlib.sha256((official + "catalog.json").encode()).hexdigest()
    gitee_id = hashlib.sha256(b"https://gitee.com/bywms233_admin/openbook-public-library/raw/main/catalog.json").hexdigest()
    origin = f"http://{host}:{port}"
    with sync_playwright() as runtime:
        browser_shared_resilience(runtime,chromium,origin,github_id,expect)
        browser = runtime.chromium.launch(executable_path=chromium, headless=True,
                                          args=["--no-proxy-server"])
        try:
            page = browser.new_page(viewport={"width":390,"height":844}, service_workers="block")
            remote_attempts = []
            available = False
            gitee_available = False
            corrupt = False
            site_mode = "live"
            empty_site = {**json.loads(request(port, "/api/books", host=host)[2]),"books":[]}
            def network(route):
                url = route.request.url
                if url == origin+"/api/books" and site_mode != "live":
                    if site_mode == "empty": return route.fulfill(json=empty_site)
                    return route.fulfill(status=503,json={"detail":"测试：本站暂不可用"})
                if url.startswith(origin+"/api/public-"):
                    remote_attempts.append(url)
                    return route.abort()
                if not url.startswith(origin + "/"):
                    remote_attempts.append(url)
                    if gitee_available and url.startswith(gitee_api):
                        body = git_fixture.get(unquote(urlsplit(url[len(gitee_api):]).path))
                        return route.fulfill(status=200 if body is not None else 404,
                                             headers={"Access-Control-Allow-Origin":"*"},
                                             json={"type":"file","encoding":"base64","size":len(body),
                                                   "content":base64.b64encode(body).decode()} if body else {})
                    if available and url.startswith(official):
                        path = unquote(urlsplit(url[len(official):]).path)
                        body = (json.dumps({"schema":1,"revision":"test","sources":[]}).encode()
                                if path=="sources.json" else git_fixture.get(path))
                        if corrupt and path.endswith("译文/zh/V1/C001.json"):
                            body = b"{}"
                        return route.fulfill(status=200 if body is not None else 404,
                                             headers={"Content-Type":"application/json",
                                                      "Access-Control-Allow-Origin":"*"},body=body or b"")
                    return route.abort()
                route.continue_()
            page.route("**/*", network)
            page.goto(origin + "/", wait_until="domcontentloaded")
            assert page.evaluate("window.isSecureContext === false && !crypto.subtle")
            grid = page.locator("#grid")
            selector = page.locator("#publicSourcePicker")
            def public():
                page.locator('#shelves [data-shelf="catalog"]').click()
                expect(page.locator("#shelfName")).to_have_text("公共书架")
            def private():
                page.locator('#shelves [data-shelf="local"]').click()
                expect(page.locator("#shelfName")).to_have_text("私人书架")
            def title(name):
                return grid.get_by_role("heading", name=name, exact=True)
            def shared_books():
                expect(page.locator("#shelfName")).to_have_text("公共书架", timeout=20000)
                expect(title("双语书")).to_be_visible(timeout=20000)
                expect(title("Original only")).to_be_visible()
                expect(title("双语书")).to_have_count(1)
                expect(title("Original only")).to_have_count(1)
                expect(grid.locator(".card")).to_have_count(2)
            def show_selector():
                if not page.locator("#advancedSearch").evaluate("(node) => node.open"):
                    page.locator("#advancedSearch > summary").click()
                expect(selector.locator('option[value="local-shared"]')).to_have_count(1)
            shared_books()
            expect(page.locator("#account")).to_be_hidden()
            expect(page.locator(".search-semantic")).to_be_hidden()
            assert not remote_attempts, remote_attempts
            private()
            expect(title("双语书")).to_have_count(0)
            public()
            shared_books()
            assert not remote_attempts, remote_attempts

            # An unavailable explicit mirror keeps its selection; the live site can still be read.
            show_selector()
            expect(selector).to_have_value("local-shared")
            expect(selector.locator("option")).to_have_text(["自动（本站优先）", "订阅：官方 GitHub", "订阅：官方 Gitee"])
            selector.select_option(gitee_id)
            page.wait_for_url(origin+"/public-read?shared=1&source="+gitee_id,timeout=20000)
            shared_books()
            expect(selector).to_have_value(gitee_id)
            expect(page.locator("#sourceAvailability")).to_be_visible()
            assert any(url.startswith(gitee_api) for url in remote_attempts), remote_attempts
            assert official+"catalog.json" not in remote_attempts, remote_attempts
            private()
            remote_attempts.clear()
            page.reload(wait_until="domcontentloaded")
            expect(page.locator("#shelfName")).to_have_text("私人书架")
            assert not remote_attempts, remote_attempts
            public()
            shared_books()
            show_selector()
            selector.select_option("local-shared")
            page.wait_for_url(origin+"/",timeout=20000)
            shared_books()

            gitee_available = True
            remote_attempts.clear()
            show_selector()
            selector.select_option(gitee_id)
            expect(title("远端样本")).to_be_visible(timeout=20000)
            assert official+"catalog.json" not in remote_attempts, remote_attempts
            title("远端样本").click()
            expect(page.locator("#content")).to_contain_text("远端样本译文",timeout=20000)
            page.locator("#btn-library").click()
            expect(title("远端样本")).to_be_visible(timeout=20000)
            show_selector()
            expect(selector).to_have_value(gitee_id)

            # Explicit healthy Git remains selectable; use the actual return control.
            available = True
            show_selector()
            selector.select_option(github_id)
            page.wait_for_url(origin+"/public-read?shared=1&source="+github_id,timeout=20000)
            expect(title("远端样本")).to_be_visible(timeout=20000)
            show_selector()
            preferred = selector.input_value()
            assert preferred == github_id
            page.goto(origin+"/", wait_until="domcontentloaded")
            page.wait_for_url(origin+"/",timeout=5000)
            expect(title("远端样本")).to_be_visible(timeout=20000)
            page.reload(wait_until="domcontentloaded")
            expect(title("远端样本")).to_be_visible(timeout=20000)
            show_selector()
            expect(selector).to_have_value(preferred)
            selector.select_option("local-shared")
            page.wait_for_url(origin+"/",timeout=20000)
            shared_books()
            page.goto(origin+"/public-read?shared=1&source="+"f"*64,wait_until="domcontentloaded")
            shared_books()
            show_selector()
            expect(selector.locator("option:checked")).to_have_text("已选订阅源（暂不可用）")
            selector.select_option("local-shared")
            page.wait_for_url(origin+"/",timeout=20000)
            shared_books()
            gitee_available = False

            # Inject site responses at the browser boundary so open Windows file
            # handles cannot change the test, and the real fixture stays intact.
            try:
                site_mode = "empty"
                remote_attempts.clear()
                page.reload(wait_until="domcontentloaded")
                expect(page.locator("#shelfName")).to_have_text("公共书架")
                expect(page.locator("#empty")).to_have_text("暂无图书",timeout=20000)
                expect(grid.locator(".card")).to_have_count(0)
                assert not remote_attempts, remote_attempts
                site_mode = "unavailable"
                page.reload(wait_until="domcontentloaded")
                expect(title("远端样本")).to_be_visible(timeout=20000)
                expect(title("双语书")).to_have_count(0)
                site_mode = "live"
                title("远端样本").click()
                expect(page.locator("#content")).to_contain_text("远端样本译文",timeout=20000)
                site_mode = "unavailable"

                # Fresh reload avoids an already validated open-book cache.
                corrupt = True
                page.goto(origin+"/?contract=corrupt",wait_until="domcontentloaded")
                expect(title("远端样本")).to_be_visible(timeout=20000)
                title("远端样本").click()
                expect(page.locator("#notice")).to_contain_text("校验",timeout=20000)
                corrupt = False
                page.goto(origin+"/",wait_until="domcontentloaded")
                expect(title("远端样本")).to_be_visible(timeout=20000)
                grid.get_by_role("button",name="远端样本 · 获取").click()
                expect(page.locator("#notice")).to_contain_text("请先在私人书架选择本地书库文件夹",timeout=20000)
                private()
                expect(title("远端样本")).to_have_count(0)
                available = False
                page.reload(wait_until="domcontentloaded")
                # The shelf preference persists across reloads; deliberately switch.
                expect(page.locator("#shelfName")).to_have_text("私人书架",timeout=20000)
                public()
                expect(page.locator("#empty")).to_have_text("公共目录暂不可用，可继续使用私人书架。",timeout=20000)
                expect(grid.locator(".card")).to_have_count(0)
                private()
                expect(title("远端样本")).to_have_count(0)

                # Keep the real insecure LAN checks above. For the authorized
                # download, use a separate test-only secure browser context and
                # a real, disposable OPFS directory handle (no OS picker).
                page.close()
                browser.close()
                browser = runtime.chromium.launch(executable_path=chromium, headless=True,
                    args=["--no-proxy-server", "--unsafely-treat-insecure-origin-as-secure="+origin])
                page = browser.new_page(viewport={"width":390,"height":844}, service_workers="block")
                page.add_init_script("""(() => {
                    const proto = FileSystemHandle.prototype;
                    Object.defineProperty(proto, 'queryPermission', {configurable:true,value:async()=> 'granted'});
                    Object.defineProperty(proto, 'requestPermission', {configurable:true,value:async()=> 'granted'});
                    window.showDirectoryPicker = async()=> (await navigator.storage.getDirectory())
                        .getDirectoryHandle('contract-private',{create:true});
                })()""")
                available = True
                page.route("**/*", network)
                page.goto(origin+"/", wait_until="domcontentloaded")
                assert page.evaluate("window.isSecureContext && !!crypto.subtle")
                grid = page.locator("#grid")
                selector = page.locator("#publicSourcePicker")
                expect(title("远端样本")).to_be_visible(timeout=20000)
                private()
                expect(title("远端样本")).to_have_count(0)
                # Private import lives inside the collapsed More menu.
                if not page.locator("#advancedSearch").evaluate("(node) => node.open"):
                    page.locator("#advancedSearch > summary").click()
                expect(page.locator("#sourcesButton")).to_be_visible()
                page.locator("#sourcesButton").click()
                expect(page.locator("#directoryStatus")).to_have_text("尚未选择文件夹")
                page.locator("#directoryChoose").click()
                expect(page.locator("#directoryStatus")).to_have_text("已授权",timeout=20000)
                page.locator("#closeSources").click()
                public()
                expect(title("远端样本")).to_be_visible(timeout=20000)
                grid.get_by_role("button",name="远端样本 · 获取").click()
                expect(page.locator("#notice")).to_contain_text("已保存",timeout=20000)
                assert page.evaluate("""async()=>{
                    const root = await (await navigator.storage.getDirectory()).getDirectoryHandle('contract-private');
                    const books = [];
                    for await (const [name, child] of root.entries()){
                        if(child.kind !== 'directory' || !name.startsWith('openbook-')) continue;
                        const manifest = JSON.parse(await (await (await child.getFileHandle('manifest.json')).getFile()).text());
                        const original = await (await child.getDirectoryHandle('数据')).getDirectoryHandle('原文');
                        const chapter = JSON.parse(await (await (await original.getFileHandle('C001.json')).getFile()).text());
                        books.push(manifest.chapters.includes('C001') && Array.isArray(chapter) && chapter.length > 0);
                    }
                    return books.length === 1 && books[0];
                }"""), "download did not land in the selected folder"
                private()

                # With both sources unreachable the old public catalog is not
                # displayed, but the exact downloaded private copy still reads.
                available = False
                remote_attempts.clear()
                page.reload(wait_until="domcontentloaded")
                expect(page.locator("#shelfName")).to_have_text("私人书架",timeout=20000)
                expect(title("远端样本")).to_be_visible(timeout=20000)
                assert not remote_attempts, remote_attempts
                public()
                expect(page.locator("#shelfName")).to_have_text("公共书架")
                expect(page.locator("#empty")).to_have_text("公共目录暂不可用，可继续使用私人书架。",timeout=20000)
                expect(grid.locator(".card")).to_have_count(0)
                private()
                expect(title("远端样本")).to_be_visible(timeout=20000)
                title("远端样本").click()
                expect(page.locator("#content")).to_contain_text("远端样本译文",timeout=20000)
            finally:
                site_mode = "live"
            remote_attempts.clear()
            page.goto(origin + "/", wait_until="domcontentloaded")
            expect(page.locator("#shelfName")).to_have_text("私人书架",timeout=20000)
            public()
            shared_books()
            assert not remote_attempts, remote_attempts
            private()
            expect(title("远端样本")).to_be_visible(timeout=20000)
            page.close()
        finally:
            browser.close()
    print("  PASS Chromium LAN shared/Git automatic fallback, valid empty, SHA validation, private copy and recovery")


def check_lan_share(root, data, binary, books, key, image):
    """The explicitly mounted shelf is read-only, never the visitor's private shelf."""
    check_shared_startup(root, binary, books)
    host = lan_interface()
    if not host:
        print("SKIP LAN transport: no bindable RFC1918 IPv4 interface on runner")
        return
    outside = root / "not-mapped"
    write_json(outside / "数据/项目.json", {
        "reader_id": "b888888888888", "title": SECRET,
    })
    write_json(outside / "数据/原文/C001.json", [
        {"id": "a", "kind": "paragraph", "text": SECRET},
    ])
    (books / "symlink-outside").symlink_to(outside, target_is_directory=True)
    before, site_before = snapshot(books), snapshot(data)
    prefix = "/api/book/" + key
    denied_paths = [prefix, prefix + "/chapter/C002", prefix + "/cover",
                    prefix + "/image/" + image]
    with server(root, data, binary, direct=books, host=host) as port:
        status, _, body = request(port, "/api/books", host=host)
        assert status == 200 and json.loads(body)["books"] == [], body
        for path in denied_paths:
            assert request(port, path, host=host)[0] == 404, path
    print("  PASS existing direct mode does not expose private books through LAN")

    with server(root, data, binary, host=host, shared=books) as port:
        execute(port, direct_cases(key, image), host=host)
        def call(path, method="GET", payload=None, headers=None):
            return request(port, path, method,
                           json.dumps(payload) if payload is not None else None,
                           headers, host)
        status, _, payload = call("/api/books")
        shelf = json.loads(payload)
        assert status == 200 and shelf["personal_local"] is False and shelf["shared_library"] is True
        assert shelf["admin"] is False
        assert shelf["library_downloads"] is False
        assert {b["id"] for b in shelf["books"]} == {key, "b999999999999"}
        assert all(b["public"] is True and b["local"] is False for b in shelf["books"])
        assert SECRET.encode() not in payload
        search = "/api/search?mode=exact&field=title&q=" + quote("双语书")
        status, _, payload = call(search)
        assert status == 200 and key in payload.decode(), payload
        assert call("/api/book/b888888888888")[0] == 404
        assert call("/api/book/private-book")[0] == 404
        assert call("/api/offline/book/" + key)[0] == 404
        status, _, payload = call("/api/search/status")
        assert status == 200 and json.loads(payload) == {"enabled":False,"ready":False,"indexing":False,"readonly":True}
        assert call("/api/search?mode=semantic&q=book")[0] == 403

        # A caller-supplied proxy or mismatched Host/Origin must not grant
        # access to even metadata, covers or images.
        for blocked in [
            {"Host": "localhost:" + str(port)},
            {"Host": host + ":" + str(port + 1)},
            {"Host": "openbook.invalid:" + str(port)},
            {"Forwarded": "for=127.0.0.1"},
            {"X-Forwarded-For": "127.0.0.1"},
            {"X-Forwarded-Host": host},
            {"X-Forwarded-Proto": "https"},
            {"X-Forwarded-Port": str(port)},
            {"X-Real-IP": "127.0.0.1"},
            {"Sec-Fetch-Site": "cross-site"},
            {"Sec-Fetch-Site": "same-site"},
            {"Origin": "http://other.invalid"},
        ]:
            status, _, payload = call("/api/books", headers=blocked)
            assert status == 404 and SECRET.encode() not in payload, (blocked, status, payload)
            for path in denied_paths:
                assert call(path, headers=blocked)[0] == 404, (blocked, path)
            status, _, payload = call(search, headers=blocked)
            assert status == 404 and SECRET.encode() not in payload, (blocked, status, payload)
        same_origin = {"Origin": f"http://{host}:{port}", "Sec-Fetch-Site": "same-origin"}
        assert call(prefix, headers=same_origin)[0] == 200
        writes = [
            ("PUT", prefix, {"public":False}),
            ("PATCH", prefix + "/chapter/C002", {"id":"d", "previous":"", "text":"MUTATE"}),
            ("PATCH", prefix + "/chapter/C002/contributions", {
                "edition":"V2", "selected":[{"id":"d", "previous":"", "text":"MUTATE"}]}),
            ("PATCH", prefix + "/chapter/C002/contributions/undo", {
                "edition":"V2", "transaction":"1"*32}),
        ]
        headers = {"Content-Type":"application/json", "X-OBL":"1", **same_origin}
        for method, path, obj in writes:
            assert call(path, method, obj, headers)[0] == 403, (method, path)
        assert call("/api/login", "POST", {"password": PASSWORD}, headers)[0] == 403
        assert call("/api/ai/chat", "POST", {}, headers)[0] == 403
        assert call("/api/public-sources/manage")[0] == 403
        assert call("/api/ai/download/" + "0"*32)[0] == 403
        browser_shared_shelf(host, port)
    with server(root, data, binary, host=host, shared=books, shared_env=True,
                wan_proxy_offline=True) as port:
        # The server's real RFC1918 socket remains reachable, despite an
        # unavailable outbound proxy. Static assets and LAN books must not
        # depend on a public registry or upstream provider.
        def get(path, headers=None):
            return request(port, path, headers=headers, host=host)
        expected = {key, "b999999999999"}
        status, _, payload = get("/api/books")
        shelf = json.loads(payload)
        assert status == 200 and shelf["shared_library"] is True
        assert not shelf["personal_local"] and not shelf["library_downloads"]
        assert {b["id"] for b in shelf["books"]} == expected
        assert all(b["public"] is True and b["local"] is False for b in shelf["books"])
        for path, mime in [("/", "text/html"), ("/web/app.js", "text/javascript"),
                           ("/web/style.css", "text/css")]:
            status, headers, body = get(path)
            assert status == 200 and mime_type(headers) == mime and body, path
            assert get(path, {"Host":"localhost:"+str(port)})[0] == 404
        assert get("/api/books", {"Host":"localhost:"+str(port)})[0] == 404
        assert get(prefix + "/chapter/C002")[0] == 200
        print("  PASS LAN HTTP shell, assets, shelf and reader with unavailable WAN proxy")

        # Move only the disposable fixture, not any user's directory. An
        # unavailable root must differ from a valid empty shelf, with no
        # cached-public substitution. Restore the exact original path.
        displaced = books.with_name(books.name + "-contract-disconnected")
        books.rename(displaced)
        try:
            status, _, payload = get("/api/books")
            assert status == 503 and "暂不可用" in json.loads(payload)["detail"]
            assert get("/")[0] == 200 and get("/web/app.js")[0] == 200
            assert get("/api/books", {"Host":"localhost:"+str(port)})[0] == 404
            books.mkdir()
            status, _, payload = get("/api/books")
            shelf = json.loads(payload)
            assert status == 200 and shelf["shared_library"] is True and shelf["books"] == []
            assert get(prefix)[0] == 404
        finally:
            if books.exists():
                books.rmdir()
            displaced.rename(books)
        status, _, payload = get("/api/books")
        assert status == 200 and {b["id"] for b in json.loads(payload)["books"]} == expected
        assert get(prefix + "/chapter/C002")[0] == 200
        print("  PASS LAN live root disappearance (503), empty shared root (200), restore without restart")
    assert snapshot(books) == before, "LAN share unexpectedly modified book files"
    assert snapshot(data) == site_before, "LAN share unexpectedly modified site data"
    print("  PASS LAN shelf/read/search, origin and proxy denials, private isolation, read-only snapshots")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rust-bin", type=Path, required=True)
    parser.add_argument("--direct", action="store_true")
    parser.add_argument("--without-site-only-flag", action="store_true",
                        help="for servers that infer site mode from OBL_DATA")
    parser.add_argument("--read-only", action="store_true",
                        help="all mutating routes must be unsupported")
    parser.add_argument("--auth-offline", action="store_true",
                        help="opt in to full authentication and public offline manifest tests")
    args = parser.parse_args()
    binary = args.rust_bin.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="openbook-contract-") as tmp:
        root = Path(tmp)
        dataset = site_fixture(root)
        if args.auth_offline:
            account_fixture(dataset)
        configurations = [(dataset, None, site_cases())]
        if args.direct:
            book_root, key, image_name = direct_fixture(root)
            configurations.append((dataset, book_root, direct_cases(key, image_name)))
        for data, direct, cases in configurations:
            print("Rust:", "direct" if direct else "site")
            before = snapshot(data)
            direct_before = snapshot(direct) if direct else None
            with server(root, data, binary, direct, not args.without_site_only_flag) as port:
                execute(port, cases)
                assert snapshot(data) == before, "ordinary read/startup unexpectedly mutated fixture data"
                if direct:
                    assert snapshot(direct) == direct_before, "ordinary read/startup unexpectedly mutated direct data"
                print("  PASS Rust startup/read immutability")
                if args.auth_offline and not direct:
                    check_auth_offline(port)
                rust_security(port, data, direct, args.read_only)
        if args.direct:
            check_lan_share(root, dataset, binary, book_root, key, image_name)
    print("Contract checks completed.")


if __name__ == "__main__":
    main()
