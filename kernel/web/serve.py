"""Static server for the browser pages, on 127.0.0.1 only: cross-origin isolation headers (SharedArrayBuffer), wasm MIME
type, POST /result (the page posts its log; saved under web/results/), and the converter the preview page uses to open
CAD files that are not already a .mesh:

  PUT  /upload?session=ID&name=REL/PATH   store one file of a multi-file open (a CATProduct and its CATParts)
  GET  /convert?session=ID&main=REL/PATH  convert that file; the files uploaded to the session sit in one folder tree
  GET  /convert?path=/ABS/PATH            convert a file by its path on this machine (linked files resolve next to it)
  GET  /tools                             which converters were found

Converters (own code in this repository): `.stp .step .p21` -> kernel/target/release/brep mesh --out (exact B-rep,
assemblies placed, normals and edges); everything else cadcore decodes (CATIA, STL, OBJ, ...) -> cadcore/build/cadcli
viewmesh (the decoded triangles with the instance tree). Paths: env BREP and CADCLI override. A conversion that fails
answers 422 with {"error": ...}; the page shows it. Port from $PORT or argv[1].
"""
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
os.chdir(HERE)
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
STEP_EXT = (".stp", ".step", ".p21")
TIMEOUT = int(os.environ.get("CONVERT_TIMEOUT", "600"))
UPLOADS = os.path.join(tempfile.gettempdir(), "viewer3d-uploads")


def tool(env, *candidates):
    for c in [os.environ.get(env)] + list(candidates):
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    return None


def brep():
    return tool("BREP", os.path.join(REPO, "kernel", "target", "release", "brep"), os.path.join(HERE, "..", "target", "release", "brep"))


def cadcli():
    return tool("CADCLI", os.path.join(REPO, "cadcore", "build", "cadcli"), os.path.join(REPO, "cadcore", "build-release", "cadcli"))


def run(cmd):
    """a converter with at most 8 GB of address space"""
    import resource
    limit = lambda: resource.setrlimit(resource.RLIMIT_AS, (8 << 30, 8 << 30))
    return subprocess.run(cmd, capture_output=True, text=True, timeout=TIMEOUT, preexec_fn=limit)


def safe_rel(name):
    """a relative path without parents or absolute parts"""
    parts = [p for p in re.split(r"[\\/]+", name) if p not in ("", ".", "..")]
    return os.path.join(*parts) if parts else None


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".mesh": "application/octet-stream"}

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def reply(self, code, body, ctype="application/json", extra=None):
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
        elif isinstance(body, str):
            body = body.encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        os.makedirs("results", exist_ok=True)
        browser = "firefox" if b"Firefox" in body[:400] else "chromium"
        with open(f"results/{browser}-{int(time.time())}.txt", "wb") as f:
            f.write(body)
        self.send_response(204)
        self.end_headers()

    def do_PUT(self):
        u = urllib.parse.urlparse(self.path)
        q = urllib.parse.parse_qs(u.query)
        sid, rel = re.sub(r"[^A-Za-z0-9_-]", "", q.get("session", [""])[0]), safe_rel(q.get("name", [""])[0])
        if u.path != "/upload" or not sid or not rel:
            return self.reply(400, {"error": "bad upload request"})
        dst = os.path.join(UPLOADS, sid, rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        n = int(self.headers.get("Content-Length", 0))
        with open(dst, "wb") as f:
            while n > 0:
                chunk = self.rfile.read(min(n, 1 << 20))
                if not chunk:
                    break
                f.write(chunk)
                n -= len(chunk)
        self.reply(200, {"ok": True})

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        if u.path == "/tools":
            return self.reply(200, {"brep": brep(), "cadcli": cadcli()})
        if u.path == "/convert":
            return self.convert(urllib.parse.parse_qs(u.query))
        super().do_GET()

    def convert(self, q):
        sid = re.sub(r"[^A-Za-z0-9_-]", "", q.get("session", [""])[0])
        cleanup = None
        if q.get("path"):
            src = q["path"][0]
        elif sid and safe_rel(q.get("main", [""])[0]):
            src = os.path.join(UPLOADS, sid, safe_rel(q["main"][0]))
            cleanup = os.path.join(UPLOADS, sid)
        else:
            return self.reply(422, {"error": "no file given"})
        try:
            if not os.path.isfile(src):
                return self.reply(422, {"error": f"no such file: {os.path.basename(src)}"})
            out = tempfile.mkdtemp(prefix="viewer3d-")
            name = os.path.basename(src)
            if src.lower().endswith(STEP_EXT):
                exe = brep()
                if not exe:
                    return self.reply(422, {"error": "the STEP converter (kernel `brep`) is not built: cargo build --release -p brep in kernel/"})
                # chord relative to the model diagonal; the mesh is named after the file
                r = run([exe, "mesh", src, "--out", out])
                made = [f for f in os.listdir(out) if f.endswith(".mesh")]
                if not made:
                    return self.reply(422, {"error": f"{name}: the STEP reader produced no mesh", "detail": (r.stdout + r.stderr)[-2000:]})
                msg = (r.stdout.strip().splitlines() or [""])[0]
                path = os.path.join(out, made[0])
            else:
                exe = cadcli()
                if not exe:
                    return self.reply(422, {"error": "the CAD decoder (cadcore `cadcli`) is not built: cmake --build in cadcore/"})
                path = os.path.join(out, "x.mesh")
                r = run([exe, "viewmesh", src, path])
                if r.returncode != 0 or not os.path.isfile(path):
                    return self.reply(422, {"error": f"{name}: {(r.stderr.strip().splitlines() or ['decoding failed'])[-1]}", "detail": r.stderr[-2000:]})
                msg = r.stdout.strip()
            with open(path, "rb") as f:
                data = f.read()
            self.reply(200, data, "application/octet-stream", {"X-Convert-Info": re.sub(r"[^\x20-\x7e]", "?", msg)[:300]})
        except subprocess.TimeoutExpired:
            self.reply(422, {"error": f"conversion of {os.path.basename(src)} took more than {TIMEOUT} s"})
        except Exception as e:  # never a silent failure: the page shows this
            self.reply(500, {"error": f"{type(e).__name__}: {e}"})
        finally:
            if cleanup:
                shutil.rmtree(cleanup, ignore_errors=True)
            if "out" in locals():
                shutil.rmtree(out, ignore_errors=True)


port = int(os.environ.get("PORT", sys.argv[1] if len(sys.argv) > 1 else 8766))
http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
