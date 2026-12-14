#!/usr/bin/env python3
"""Repeated headless runs of web/cpu_bench.html (via cpu_bench.py) on a quiet machine, as JSON: the reference for the CPU renderer.

  tools/cpu_bench_runs.py [--runs N] [--frames F] [--meshes a.kin2,b.kin2] [--edges 0|1] [--profile] [--cpus LIST|none] [--max-load L] [--out FILE.json]

Every run is a fresh browser (4 render threads, 3840x2160, W warm-up frames per scene discarded by the page, then F measured
frames per scene), pinned to the CPUs of --cpus: without pinning, thread migration across the 12 logical CPUs and the desktop's other
processes gave run-to-run spreads of 5-10 % in the small scenes, pinned 2.6-3.9 %. A run starts only when the machine is quiet: fewer than L (default 1.5) cores busy over the last 5 seconds
(/proc/stat) and the CPU package is cooler than 65 C (/sys/class/thermal; a hot start throttles) (the 1-minute load average is recorded but not gated on, because the benchmark's own load stays in it for minutes); otherwise
it waits and retries (at most 80 tries). After the run, the CPU other programs took
during it (machine total minus the benchmark's own processes) must also be below L cores, else the run is discarded and repeated.
All three numbers are recorded per run. Per scene and column (total frame, render, copy-out, putImageData) the output has, for the median and for the 25th percentile of each
run's frames, the median over the runs, the minimum and maximum over the runs, and the spread (max - min) / median in percent. `--profile` runs the
single-thread phase profile instead (bin, tris, shade, edges). The meshes are web/meshes/*.kin2 above 1 kB unless --meshes is given.
"""
import argparse, urllib.parse, json, os, platform, re, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
WEB = os.path.join(HERE, "..", "web")
LINE = re.compile(r"^(.+?)\s+(\d+) tris \(level (\d+): (\d+)\) total ([\d.]+) / ([\d.]+) / ([\d.]+) \| render ([\d.]+) / [\d.]+ / [\d.]+ \| copy ([\d.]+) / [\d.]+ / [\d.]+ \| putImageData ([\d.]+)")
PROF = re.compile(r"^(.+?)\s+level (\d+): (\d+) tris \| one thread median ms: (.*)$")


# the CPU package (i7 laptop part) throttles above ~90 C: a browser run that starts hot is 20-50 % slower in its first scenes (observed: two
# runs started at 94-97 C against four at 59-61 C). Runs wait until the package is below this (C).
MAX_TEMP = 65.0


def load():
    return float(open("/proc/loadavg").read().split()[0])


def pkg_temp():
    """CPU package temperature in degrees C (x86_pkg_temp thermal zone), or 0 when there is none"""
    for z in sorted(os.listdir("/sys/class/thermal")):
        try:
            if open(f"/sys/class/thermal/{z}/type").read().strip() == "x86_pkg_temp":
                return int(open(f"/sys/class/thermal/{z}/temp").read()) / 1000
        except OSError:
            pass
    return 0.0


def proc_table():
    """{pid: (ppid, cpu seconds)} of every process"""
    t, hz = {}, os.sysconf("SC_CLK_TCK")
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                f = open(f"/proc/{d}/stat").read()
                r = f[f.rindex(")") + 2:].split()
                t[int(d)] = (int(r[1]), (int(r[11]) + int(r[12])) / hz)
            except (OSError, ValueError):
                pass
    return t


def watch(proc, period=1.0):
    """average cores used by processes that are not `proc` or its descendants, while `proc` runs"""
    def mine(t, pid):
        while pid in t and pid != 1:
            if pid == proc.pid:
                return True
            pid = t[pid][0]
        return False
    prev, total, t0 = None, 0.0, time.time()
    while proc.poll() is None:
        t = proc_table()
        cur = {p: c for p, (pp, c) in t.items() if not mine(t, p)}
        if prev is not None:
            total += sum(max(0.0, c - prev.get(p, c)) for p, c in cur.items())
        prev = cur
        time.sleep(period)
    return total / max(1e-9, time.time() - t0)


def busy_cores(window=5.0):
    """cores busy (not idle, not iowait) over `window` seconds, from /proc/stat"""
    def snap():
        f = [int(x) for x in open("/proc/stat").readline().split()[1:]]
        return sum(f), f[3] + f[4]
    t0, i0 = snap()
    time.sleep(window)
    t1, i1 = snap()
    return (1 - (i1 - i0) / max(1, t1 - t0)) * os.cpu_count()


def host():
    cpu = next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), platform.processor())
    chrome = os.environ.get("CHROME") or "google-chrome"
    try:
        ver = subprocess.run([chrome, "--version"], capture_output=True, text=True).stdout.strip()
    except OSError:
        ver = "unknown"
    return {"cpu": cpu, "cores": os.cpu_count(), "browser": ver, "kernel": platform.release()}


def one_run(query, max_load, pin, tries=240):
    for _ in range(tries):
        la, busy = load(), busy_cores()
        temp = pkg_temp()
        if busy >= max_load or temp > MAX_TEMP:
            print(f"  waiting: busy cores {busy:.2f}, load {la:.2f}, package {temp:.0f} C", file=sys.stderr)
            time.sleep(15)
            continue
        # while the run lasts, every second the CPU time of all processes outside the benchmark's own tree is sampled: a run in which
        # other programs took L cores or more on average is thrown away
        proc = subprocess.Popen(pin + [sys.executable, os.path.join(HERE, "cpu_bench.py"), query], stdout=subprocess.PIPE, text=True, env={**os.environ, "TIMEOUT": "900"})
        foreign = watch(proc)
        out = proc.communicate()[0]
        if foreign >= max_load:
            print(f"  run discarded: other programs used {foreign:.2f} cores during it", file=sys.stderr)
            continue
        return out, la, busy, foreign, temp
    sys.exit("the machine never got quiet")


def spread(v):
    m = statistics.median(v)
    return {"median": round(m, 2), "min": round(min(v), 2), "max": round(max(v), 2), "spread_pct": round(100 * (max(v) - min(v)) / m, 1) if m else 0.0, "runs": [round(x, 2) for x in v]}


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--runs", type=int, default=5)
    a.add_argument("--frames", type=int, default=600)
    a.add_argument("--warmup", type=int, default=30)
    a.add_argument("--meshes")
    a.add_argument("--edges", default="1")
    a.add_argument("--profile", action="store_true")
    a.add_argument("--present", default="image", help="how the frame is presented: image (default: copy + putImageData, as the T3.1 reference), stripes (every thread puts its rows), frame")
    a.add_argument("--cpus", default="2-9", help="CPU list the browser is pinned to (taskset -c); 'none' to leave it to the scheduler")
    a.add_argument("--max-load", type=float, default=1.5)
    a.add_argument("--out")
    a = a.parse_args()
    meshes = a.meshes or ",".join(sorted(f for f in os.listdir(os.path.join(WEB, "meshes")) if f.endswith(".kin2") and not os.path.islink(os.path.join(WEB, "meshes", f)) and os.path.getsize(os.path.join(WEB, "meshes", f)) > 1000))
    names = meshes.split(",")
    # the page keeps every scene's renderer (workers and shared memory) alive, and a browser that has held 15 of them stalled: a browser
    # run measures at most CHUNK scenes, the scenes of one run are measured by several browsers one after the other
    CHUNK = 4
    chunks = [names[i:i + CHUNK] for i in range(0, len(names), CHUNK)]
    q = lambda ms: f"m={urllib.parse.quote(','.join(ms), safe=',.')}&frames={a.frames}&warmup={a.warmup}&edges={a.edges}&present={a.present}&series=1" + ("&profile=1" if a.profile else "")
    query = q(names)
    runs, loads, scenes = [], [], {}
    for r in range(a.runs):
        outs, started = [], []
        for ch in chunks:
            out, b, e, fo, tp = one_run(q(ch), a.max_load, ["taskset", "-c", a.cpus] if a.cpus != "none" else [])
            outs.append(out); started.append({"load1": round(b, 2), "busy_cores_before": round(e, 2), "other_cores_during": round(fo, 2), "package_c": round(tp)})
        out = "\n".join(outs)
        loads.append({"load1": max(x["load1"] for x in started), "busy_cores_before": max(x["busy_cores_before"] for x in started), "other_cores_during": max(x["other_cores_during"] for x in started), "package_c": max(x["package_c"] for x in started)})
        b, e = loads[-1]["load1"], loads[-1]["busy_cores_before"]
        for line in out.splitlines():
            if line.startswith("SERIES\t") and not a.profile:
                _, name, js = line.split("\t", 2)
                sc = scenes.setdefault(name, {"triangles": None, "level": None, "level_triangles": None, "series": {}})
                for k, v in json.loads(js).items():
                    sc["series"].setdefault(k, []).append(v)
                continue
            m = (PROF if a.profile else LINE).match(line)
            if not m:
                continue
            s = scenes.setdefault(m[1], {"triangles": None, "level": None, "level_triangles": None, "series": {}})
            if a.profile:
                s["level"], s["level_triangles"] = int(m[2]), int(m[3])
                for k, v in re.findall(r"(\w+) ([\d.]+)", m[4].split("| sum")[0]):
                    s["series"].setdefault(k, []).append(float(v))
            else:
                s["triangles"], s["level"], s["level_triangles"] = int(m[2]), int(m[3]), int(m[4])
        print(f"run {r + 1}/{a.runs} load {b:.2f}, busy cores {e:.2f}", file=sys.stderr)
    res = {"cpus": a.cpus, "date": time.strftime("%Y-%m-%d"), "host": host(), "query": query, "mode": "profile (one thread)" if a.profile else "4 threads", "runs_started_at": loads, "scenes": {}}
    for name, s in scenes.items():
        if a.profile:
            res["scenes"][name] = {k: s[k] for k in ("triangles", "level", "level_triangles")} | {k: spread(v) for k, v in s["series"].items()}
            continue
        # per run: the median and the 25th percentile of the frames (noise only ever adds time, so the lower quartile is steadier); then
        # the spread over the runs of each
        q = lambda v, f: sorted(v)[int(f * (len(v) - 1))]
        res["scenes"][name] = {k: s[k] for k in ("triangles", "level", "level_triangles")} | {f"{k}_{n}": spread([q(r, f) for r in runs_]) for k, runs_ in s["series"].items() for n, f in (("median", 0.5), ("p25", 0.25))} | {"total_p95": spread([q(r, 0.95) for r in s["series"]["total"]]), "total_worst": spread([max(r) for r in s["series"]["total"]])}
    js = json.dumps(res, indent=1)
    if a.out:
        open(a.out, "w").write(js)
    print(js)


main()
