"""Static server for the browser pages, on 127.0.0.1 only (development). It adds what the pages need and nothing else:
cross-origin isolation headers (SharedArrayBuffer for the worker pool), the wasm MIME type, no caching, and POST /result
(a test page posts its log; saved under web/results/). Every conversion runs in the page (pool.js: kbrep.wasm, cadcore.wasm),
so any static host that sends the two headers in `_headers` serves the viewer. Port from $PORT or argv[1]."""
import http.server
import os
import sys
import time

os.chdir(os.path.dirname(os.path.abspath(__file__)))


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".kin2": "application/octet-stream", ".mjs": "text/javascript"}

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def do_GET(self):
        if self.path.split("?")[0] == "/__load":   # host load for the browser tests' time budgets: {"load1": 1-minute load average, "cpus": n}
            body = ('{"load1": %.2f, "cpus": %d}' % (os.getloadavg()[0], os.cpu_count() or 1)).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        os.makedirs("results", exist_ok=True)
        browser = "firefox" if b"Firefox" in body[:400] else "chromium"
        with open(f"results/{browser}-{int(time.time())}.txt", "wb") as f:
            f.write(body)
        self.send_response(204)
        self.end_headers()


port = int(os.environ.get("PORT", sys.argv[1] if len(sys.argv) > 1 else 8766))
http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
