"""Independent LAN TLS contracts. Uses disposable fixtures, no OS certificate changes.

    python app/tests/contract_tls.py --rust-bin app/target/debug/openbook-server

OpenSSL is used only for generating ephemeral certificates. Python's SSL context
trusts only the synthetic root. Optional Chromium coverage uses a disposable
Linux NSS store and a fresh browser; no TLS validation overrides.
"""
import argparse
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
from urllib.parse import quote

from contract import (
    ROOT, PASSWORD, SECRET, direct_fixture, site_fixture, snapshot,
    lan_interface, unused_port, direct_cases, mime_type, decode,
)

def openssl_command():
    path = shutil.which("openssl")
    if path:
        return path
    if os.name == "nt":
        git = shutil.which("git")
        if git:
            candidate = Path(git).resolve().parent.parent / "usr/bin/openssl.exe"
            if candidate.is_file():
                return str(candidate)
    raise RuntimeError("TLS tests require OpenSSL (on Windows, Git for Windows includes it)")


def certificates(root, address):
    """One private test CA, two leaf identities, and no edits to system trust."""
    tls = root / "tls"
    tls.mkdir()
    exe = openssl_command()

    def run(*args):
        result = subprocess.run(
            [exe, *args], cwd=tls, capture_output=True, timeout=30
        )
        assert result.returncode == 0, result.stderr.decode(errors="replace")

    run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-sha256",
        "-keyout", "root.key", "-out", "root.pem", "-days", "2",
        "-subj", "/CN=OpenBook disposable test CA",
        "-addext", "basicConstraints=critical,CA:TRUE,pathlen:0",
        "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    def leaf(name, ip, serial):
        run("req", "-new", "-newkey", "rsa:2048", "-nodes", "-sha256",
            "-keyout", name + ".key", "-out", name + ".csr",
            "-subj", "/CN=OpenBook disposable endpoint")
        ext = name + ".ext"
        (tls / ext).write_text(
            "basicConstraints=critical,CA:FALSE\n"
            "keyUsage=critical,digitalSignature,keyEncipherment\n"
            "extendedKeyUsage=serverAuth\n"
            f"subjectAltName=IP:{ip}\n",
            encoding="ascii")
        run("x509", "-req", "-in", name + ".csr",
            "-CA", "root.pem", "-CAkey", "root.key", "-set_serial", str(serial),
            "-out", name + ".pem", "-days", "2", "-sha256", "-extfile", ext)
    leaf("server", address, 1)
    wrong = "192.168.253.253" if address != "192.168.253.253" else "192.168.253.254"
    leaf("wrong", wrong, 2)
    (tls / "bad.pem").write_text("not a certificate or key", encoding="ascii")
    return tls


def isolated_env(data):
    env = {key: value for key, value in os.environ.items()
           if not key.upper().startswith("OBL_")}
    env.update(OBL_DATA=str(data), OBL_WEB_DIR=str(ROOT / "app/web"))
    return env


def request(host, port, context, path, method="GET", body=None, headers=None):
    conn = http.client.HTTPSConnection(host, port, context=context, timeout=5)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        return response.status, {k.lower(): v for k, v in response.getheaders()}, response.read()
    finally:
        conn.close()


@contextmanager
def tls_server(root, binary, data, books, host, tls, context, use_env=False):
    port = unused_port(host)
    args = [str(binary), "serve", "--host", host, "--port", str(port),
            "--shared-library-dir", str(books)]
    env = isolated_env(data)
    cert, key = str(tls / "server.pem"), str(tls / "server.key")
    if use_env:
        env.update(OBL_TLS_CERT=cert, OBL_TLS_KEY=key)
    else:
        args += ["--tls-cert", cert, "--tls-key", key]
    log_path = root / ("tls-env.log" if use_env else "tls-cli.log")
    with log_path.open("w+", encoding="utf-8") as log:
        proc = subprocess.Popen(args, cwd=ROOT / "app", env=env, stdout=log,
                                stderr=subprocess.STDOUT)
        try:
            for _ in range(160):
                if proc.poll() is not None:
                    log.seek(0)
                    raise RuntimeError("TLS server exited: " + log.read())
                try:
                    if request(host, port, context, "/")[0] == 200:
                        break
                except OSError:
                    pass
                time.sleep(.05)
            else:
                log.seek(0)
                raise RuntimeError("TLS server did not start: " + log.read())
            yield port
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def check_invalid_startup(root, binary, host, books, tls):
    good = ["--tls-cert", str(tls / "server.pem"),
            "--tls-key", str(tls / "server.key")]
    share = ["--shared-library-dir", str(books)]
    cases = [
        ("missing key", share + good[:2], {}),
        ("missing cert", share + good[2:], {}),
        ("environment missing key", share, {"OBL_TLS_CERT": str(tls / "server.pem")}),
        ("environment missing cert", share, {"OBL_TLS_KEY": str(tls / "server.key")}),
        ("missing cert file", share + ["--tls-cert", str(tls / "missing.pem"), *good[2:]], {}),
        ("invalid certificate", share + ["--tls-cert", str(tls / "bad.pem"), *good[2:]], {}),
        ("invalid private key", share + [*good[:2], "--tls-key", str(tls / "bad.pem")], {}),
        ("nonmatching certificate/key", share + [*good[:2], "--tls-key", str(tls / "wrong.key")], {}),
        ("wrong SAN", share + ["--tls-cert", str(tls / "wrong.pem"),
                                "--tls-key", str(tls / "wrong.key")], {}),
        ("TLS outside shared mode", ["--site-only", *good], {}),
    ]
    before = snapshot(books)
    for i, (label, options, extra_env) in enumerate(cases):
        data = root / f"invalid-tls-site-{i}"
        env = isolated_env(data) | extra_env
        args = [str(binary), "serve", "--host", host, "--port",
                str(unused_port(host)), *options]
        result = subprocess.run(args, cwd=ROOT / "app", env=env,
                                capture_output=True, timeout=12)
        assert result.returncode != 0 and not data.exists(), (
            label, result.returncode, data.exists(),
            result.stdout.decode(errors="replace"),
            result.stderr.decode(errors="replace"))
        print("  PASS TLS startup rejects before creating data:", label)
    assert snapshot(books) == before, "invalid configurations mutated book files"


def check_client_tls(host, port, tls, context):
    # Trust scope is this Python object only. A separate empty trust store cannot
    # authenticate the test leaf, proving there was no silent OS trust requirement.
    untrusted = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    try:
        request(host, port, untrusted, "/")
    except ssl.SSLCertVerificationError:
        pass
    else:
        raise AssertionError("untrusted context accepted the disposable certificate")
    # Actual negotiation: offering HTTP/1.1 and HTTP/2 cannot select HTTP/2.
    with context.wrap_socket(socket.create_connection((host, port), timeout=5),
                             server_hostname=host) as conn:
        assert conn.selected_alpn_protocol() in (None, "http/1.1")
        cert = conn.getpeercert()
        assert ("IP Address", host) in cert["subjectAltName"], cert
    plain = http.client.HTTPConnection(host, port, timeout=3)
    try:
        try:
            plain.request("GET", "/api/books")
            response = plain.getresponse()
        except (OSError, http.client.HTTPException):
            pass
        else:
            raise AssertionError(f"TLS endpoint accepted plaintext HTTP status={response.status}")
    finally:
        plain.close()
    print("  PASS trusted IP SAN, rejects untrusted certificate and plaintext, no HTTP/2")


def check_tls_contract(host, port, context, books, key, image):
    prefix = "/api/book/" + key
    origin = f"https://{host}:{port}"
    def call(path, method="GET", payload=None, headers=None):
        return request(host, port, context, path, method,
                       json.dumps(payload) if payload is not None else None, headers)

    for case in direct_cases(key, image):
        status, headers, body = call(case.path)
        assert status == case.status, (case.name, status, body[:300])
        assert SECRET.encode() not in body
        if case.mime:
            assert mime_type(headers) == case.mime, (case.name, headers)
        if status == 200:
            assert headers["cache-control"] == "no-store", (case.name, headers)
            assert headers["x-content-type-options"] == "nosniff", (case.name, headers)
        if case.check is not None:
            assert case.check(decode(case.mime, body)) is not False, case.name
        print("  PASS HTTPS", case.name)
    value = json.loads(call("/api/books")[2])
    assert value["shared_library"] is True and value["admin"] is False
    assert value["personal_local"] is False and value["library_downloads"] is False
    assert all(book["public"] is True and book["local"] is False for book in value["books"])
    assert {book["id"] for book in value["books"]} == {key, "b999999999999"}
    search = "/api/search?mode=exact&field=title&q=" + quote("双语书")
    same = {"Host": f"{host}:{port}", "Origin": origin, "Sec-Fetch-Site": "same-origin"}
    assert call(prefix, headers=same)[0] == 200
    assert call("/api/book/private-book")[0] == 404
    assert call("/api/offline/book/" + key)[0] == 404
    assert call("/api/search?mode=semantic&q=book")[0] == 403
    assert call(search, headers=same)[0] == 200
    targets = ["/api/books", prefix, prefix + "/chapter/C002", prefix + "/cover",
               prefix + "/image/" + image, search]
    for blocked in [
        {"Host": "localhost:" + str(port)},
        {"Host": host + ":" + str(port + 1)},
        {"Host": host},
        {"Host": "openbook.invalid:" + str(port)},
        {"Forwarded": "for=127.0.0.1"},
        {"X-Forwarded-For": host},
        {"X-Forwarded-Host": host},
        {"X-Forwarded-Proto": "https"},
        {"X-Forwarded-Port": str(port)},
        {"X-Real-IP": host},
        {"Sec-Fetch-Site": "cross-site"},
        {"Sec-Fetch-Site": "same-site"},
        {"Origin": f"http://{host}:{port}"},
        {"Origin": f"https://{host}:{port+1}"},
        {"Origin": "https://other.invalid"},
        {"Origin": origin + "/"},
        {"Origin": origin + "/path"},
        {"Origin": "null"},
    ]:
        for target in targets:
            status, _, body = call(target, headers=blocked)
            assert status == 404 and SECRET.encode() not in body, (
                blocked, target, status, body[:200])
    write_headers = {"Content-Type": "application/json", "X-OBL": "1", **same}
    writes = [
        ("PUT", prefix, {"public": False}),
        ("PATCH", prefix + "/chapter/C002", {"id": "d", "previous": "", "text": "MUTATE"}),
        ("PATCH", prefix + "/chapter/C002/contributions",
         {"edition": "V2", "selected": [{"id": "d", "previous": "", "text": "MUTATE"}]}),
        ("PATCH", prefix + "/chapter/C002/contributions/undo",
         {"edition": "V2", "transaction": "1"*32}),
        ("POST", "/api/login", {"password": PASSWORD}),
        ("POST", "/api/ai/chat", {}),
    ]
    for method, path, payload in writes:
        assert call(path, method, payload, write_headers)[0] == 403, (method, path)
    print("  PASS HTTPS exact origin/Host, no proxy headers, private isolation and write denial")


def browser_unavailable(reason):
    if os.environ.get("OPENBOOK_REQUIRE_TLS_BROWSER") == "1":
        raise AssertionError("Required Chromium TLS secure-context test unavailable: " + reason)
    print("SKIP Chromium TLS secure-context:", reason)


def optional_browser(root, host, port, tls):
    """No --ignore-certificate-errors and no changes to the actual NSS store."""
    if sys.platform != "linux":
        browser_unavailable("isolated NSS harness is Linux-only; requires actual client trust test")
        return
    certutil = shutil.which("certutil")
    chromium = (shutil.which("google-chrome") or shutil.which("chromium")
                or shutil.which("chromium-browser"))
    try:
        from playwright.sync_api import sync_playwright, expect
    except ImportError:
        browser_unavailable("Playwright unavailable")
        return
    if not certutil or not chromium:
        browser_unavailable("requires NSS certutil and system Chromium")
        return
    home = root / "chromium-home"
    # Chromium versions before/after the NSS path migration are both covered.
    # See Chromium docs/linux/cert_management.md.
    for db in (home / ".pki/nssdb", home / ".local/share/pki/nssdb"):
        db.mkdir(parents=True)
        subprocess.run([certutil, "-N", "-d", "sql:" + str(db), "--empty-password"],
                       check=True, timeout=15)
        subprocess.run([certutil, "-A", "-d", "sql:" + str(db), "-n", "openbook-test",
                        "-t", "C,,", "-i", str(tls / "root.pem")], check=True, timeout=15)
    origin = f"https://{host}:{port}"
    env = os.environ.copy()
    env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / "config"),
               XDG_CACHE_HOME=str(home / "cache"), XDG_DATA_HOME=str(home / ".local/share"))
    with sync_playwright() as runtime:
        browser = runtime.chromium.launch(executable_path=chromium, headless=True,
            env=env, args=["--no-proxy-server", "--disable-quic"])
        try:
            page = browser.new_page()
            def routes(route):
                if route.request.url.startswith(origin + "/"):
                    return route.continue_()
                return route.abort()
            page.route("**/*", routes)
            page.goto(origin + "/", wait_until="domcontentloaded")
            assert page.evaluate("""() => window.isSecureContext &&
                !!crypto.subtle && typeof showDirectoryPicker === 'function'""")
            expect(page.locator("#grid")).to_contain_text("双语书")
        finally:
            browser.close()
    print("  PASS real Chromium trusted HTTPS, Secure Context and File System Access API")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rust-bin", required=True, type=Path)
    args = parser.parse_args()
    binary = args.rust_bin.resolve(strict=True)
    host = lan_interface()
    if not host:
        if os.environ.get("OPENBOOK_REQUIRE_TLS_BROWSER") == "1":
            raise AssertionError("Required LAN TLS test: no bindable RFC1918 IPv4 interface")
        print("SKIP LAN TLS: no bindable RFC1918 IPv4 interface on this runner")
        return
    with tempfile.TemporaryDirectory(prefix="openbook-tls-contract-") as tmp:
        root = Path(tmp)
        data = site_fixture(root)
        books, key, image = direct_fixture(root)
        tls = certificates(root, host)
        context = ssl.create_default_context(cafile=str(tls / "root.pem"))
        context.set_alpn_protocols(["h2", "http/1.1"])
        check_invalid_startup(root, binary, host, books, tls)
        before, site_before = snapshot(books), snapshot(data)
        with tls_server(root, binary, data, books, host, tls, context) as port:
            check_client_tls(host, port, tls, context)
            check_tls_contract(host, port, context, books, key, image)
            optional_browser(root, host, port, tls)
        with tls_server(root, binary, data, books, host, tls, context, use_env=True) as port:
            status, _, body = request(host, port, context, "/api/books")
            assert status == 200 and {b["id"] for b in json.loads(body)["books"]} == {
                key, "b999999999999"}
            print("  PASS environment-selected certificate/key")
        assert snapshot(books) == before, "TLS shared mode mutated books"
        assert snapshot(data) == site_before, "TLS shared mode mutated site data"
        print("PASS LAN TLS independent contract suite.")


if __name__ == "__main__":
    main()
