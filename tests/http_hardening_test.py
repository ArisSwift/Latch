#!/usr/bin/env python3
"""Phase 5 hardening tests for Latch's local service (HardPatch).

Build first:  cargo build
Run:          python3 tests/http_hardening_test.py
Port 8443 must be free (stop the latch service first).

Checks, over raw TCP and over the Unix socket: wrong Host rejected, Origin
header rejected, missing token rejected, valid token accepted, no CORS
headers on any response, failed-token rate limiting, and socket plus data
dir permissions. Output only ever shows statuses and modes, never tokens.
"""

import json
import os
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

SECRET_NAME = "LATCH_TEST_KEY"
AGENT = "test-agent"


def raw_tcp(request: bytes):
    with socket.create_connection(("127.0.0.1", 8443), timeout=5) as s:
        s.sendall(request)
        data = b""
        while True:
            chunk = s.recv(4096)
            if not chunk:
                break
            data += chunk
    head, _, body = data.partition(b"\r\n\r\n")
    lines = head.decode(errors="replace").splitlines()
    status = int(lines[0].split()[1]) if lines else 0
    headers = {}
    for line in lines[1:]:
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    return status, headers, body.decode(errors="replace")


def raw_unix(path, request: bytes):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(5)
        s.connect(path)
        s.sendall(request)
        data = b""
        while True:
            chunk = s.recv(4096)
            if not chunk:
                break
            data += chunk
    head, _, body = data.partition(b"\r\n\r\n")
    lines = head.decode(errors="replace").splitlines()
    status = int(lines[0].split()[1]) if lines else 0
    return status, body.decode(errors="replace")


def main():
    repo = Path(__file__).resolve().parent.parent
    binary = os.environ.get("LATCH_BIN", str(repo / "target" / "debug" / "latch"))
    if not Path(binary).exists():
        print(f"binary not found at {binary}; run cargo build first")
        return 2

    home = tempfile.mkdtemp(prefix="latch-http-home-")
    env = dict(os.environ, LATCH_HOME=home)

    def cli(*args, extra_env=None):
        full = dict(env)
        if extra_env:
            full.update(extra_env)
        r = subprocess.run([binary, *args], env=full, capture_output=True, text=True, timeout=60)
        if r.returncode != 0:
            print(f"setup step failed: latch {' '.join(args)} -> {r.stderr.strip()[:200]}")
            raise SystemExit(2)

    cli("init", extra_env={"LATCH_PASSWORD": "test-password-123"})
    cli("secret", "set", SECRET_NAME, extra_env={"LATCH_SECRET_VALUE": "sk-test-SECRET-1234567890"})
    cli("agent", "create", AGENT, "--secrets", SECRET_NAME)
    token = Path(home, "agents", f"{AGENT}.token").read_text().strip()

    serve = subprocess.Popen([binary, "serve"], env=env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    results = []

    def report(label, ok, detail):
        results.append(ok)
        print(f"{'PASS' if ok else 'FAIL'} {label}: {detail}")

    def req(path, host=None, auth=True, origin=False, token_override=None):
        lines = [f"GET {path} HTTP/1.1"]
        if host is not None:
            lines.append(f"Host: {host}")
        if origin:
            lines.append("Origin: https://evil.example")
        tok = token_override if token_override is not None else (token if auth else None)
        if tok:
            lines.append(f"Authorization: Bearer {tok}")
        lines.append("Connection: close")
        return raw_tcp(("\r\n".join(lines) + "\r\n\r\n").encode())

    try:
        for _ in range(50):
            if serve.poll() is not None:
                print("test server exited early; port 8443 is probably taken by the real latch service")
                print("stop it first: systemctl --user stop latch.service")
                return 2
            try:
                health_req = urllib.request.Request(
                    "http://127.0.0.1:8443/health",
                    headers={"Authorization": f"Bearer {token}"},
                )
                urllib.request.urlopen(health_req, timeout=1)
                break
            except Exception:
                time.sleep(0.1)

        sock_path = os.path.join(home, "latch.sock")
        for _ in range(50):
            if os.path.exists(sock_path):
                break
            time.sleep(0.1)
        dir_mode = stat.S_IMODE(os.stat(home).st_mode)
        sock_mode = stat.S_IMODE(os.stat(sock_path).st_mode) if os.path.exists(sock_path) else 0
        report("unix socket exists with 0600 and parent dir 0700",
               sock_mode == 0o600 and dir_mode == 0o700,
               f"socket={oct(sock_mode)} dir={oct(dir_mode)}")

        st, hdrs, _ = req("/v1/secrets", host="evil.example.com")
        report("wrong Host rejected", st == 403 and "access-control-allow-origin" not in hdrs, f"status={st}")

        st, hdrs, _ = req("/v1/secrets", host="127.0.0.1:8443", origin=True)
        report("Origin header rejected", st == 403 and "access-control-allow-origin" not in hdrs, f"status={st}")

        st, hdrs, _ = req("/v1/secrets", host="localhost:8443", auth=False)
        report("no token rejected", st == 401 and "access-control-allow-origin" not in hdrs, f"status={st}")

        st, hdrs, body = req("/v1/secrets", host="127.0.0.1:8443")
        report("valid token accepted, no CORS", st == 200 and "access-control-allow-origin" not in hdrs, f"status={st}")

        ust, ubody = raw_unix(sock_path, (
            f"GET /v1/secrets HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
        ).encode())
        report("unix socket serves agent traffic", ust == 200 and AGENT in ubody, f"status={ust}")

        statuses = []
        for _ in range(12):
            st, _, _ = req("/v1/secrets", host="127.0.0.1:8443", token_override="wrong-token")
            statuses.append(st)
        st, _, _ = req("/v1/secrets", host="127.0.0.1:8443")
        report("failed tokens rate limited", 429 in statuses and st == 429,
               f"bad attempts ended {statuses[-3:]}, valid after = {st}")
    finally:
        serve.kill()
        shutil.rmtree(home, ignore_errors=True)

    passed = sum(1 for r in results if r)
    print(f"---\n{passed}/{len(results)} passed")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
