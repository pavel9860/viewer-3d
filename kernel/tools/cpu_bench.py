#!/usr/bin/env python3
"""Run web/cpu_bench.html in headless Chrome against web/serve.py and print the result.

  tools/cpu_bench.py [QUERY]      QUERY as in cpu_bench.html, e.g. "m=assembly.mesh&frames=60&edges=1"

The meshes are read from web/meshes/. Chrome is `$CHROME` or the first of google-chrome, chromium found on PATH. The
page posts its log to the server (web/results/); this script waits for it (at most $TIMEOUT s, default 600).
"""
import glob
import os
import shutil
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
WEB = os.path.join(HERE, "..", "web")
PORT = os.environ.get("PORT", "8765")


def main():
    query = sys.argv[1] if len(sys.argv) > 1 else ""
    chrome = os.environ.get("CHROME") or next((shutil.which(c) for c in ("google-chrome", "chromium") if shutil.which(c)), None)
    if not chrome:
        sys.exit("no Chrome found (set CHROME)")
    results = os.path.join(WEB, "results")
    before = set(glob.glob(os.path.join(results, "*.txt")))
    server = subprocess.Popen([sys.executable, os.path.join(WEB, "serve.py"), PORT], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))  # the finally below runs: the profile directory is removed
    prof = subprocess.run(["mktemp", "-d"], capture_output=True, text=True).stdout.strip()
    browser = subprocess.Popen([chrome, "--headless=new", "--no-sandbox", f"--user-data-dir={prof}", "--window-size=3840,2160",
                                "--disable-gpu-vsync", "--disable-frame-rate-limit", "--enable-unsafe-swiftshader", "--use-gl=angle", "--use-angle=swiftshader",
                                f"http://127.0.0.1:{PORT}/{os.environ.get("PAGE", "cpu_bench.html")}?{query}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        end = time.time() + int(os.environ.get("TIMEOUT", "600"))
        while time.time() < end:
            new = set(glob.glob(os.path.join(results, "*.txt"))) - before
            if new:
                print(open(sorted(new)[-1]).read())
                return
            time.sleep(1)
        sys.exit("timeout")
    finally:
        browser.terminate()
        server.terminate()
        shutil.rmtree(prof, ignore_errors=True)


main()
