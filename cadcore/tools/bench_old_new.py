#!/usr/bin/env python3
"""Old/new speed comparison of cadcore decoders and encoders on the same files, interleaved.

Builds the library of an old commit (git archive into WORK, cmake, library target only), builds
`cadcli benchsuite` (tools/benchsuite.cpp, public API only) against it, and runs it and the current
build's cadcli on every sample file: per chunk of files the two binaries alternate (old, new / new, old / ...) for --rounds
rounds, so a slow phase of a shared machine hits both. Per file and thread count the minimum over
rounds of the minimum wall and CPU time is kept; only files both versions decode count.

  python3 -I cadcore/tools/bench_old_new.py --samples SAMPLES --work SCRATCH --build build \
      [--old-decode 774acb4] [--old-encode 562d90c] [--rounds 3] [--formats stl,obj] [--no-encode | --no-decode] \
      [--write-baseline cadcore/tests/fixtures/bench_baseline.tsv] [--raw RAW.tsv]

Default commits: 774acb4 is the first cadcore commit (2026-11-23 10:28, the closest to the 2026-11-22
baseline date); encoders first exist in 562d90c (2026-11-28). --write-baseline writes the old decode
times in the format `cadcli benchsuite --check` reads (content key, min wall ms with the most threads,
calibration line from the old binary run in the same session). Every run is limited to 8 GB of
address space.
"""
import argparse
import os
import resource
import statistics
import subprocess
import sys
from collections import defaultdict

HERE = os.path.dirname(os.path.abspath(__file__))
CADCORE = os.path.dirname(HERE)
DECODE_EXTS = ["catpart", "catproduct", "3dxml", "cgr", "stl", "gltf", "glb", "obj", "dxf", "ply", "off", "3mf", "drc"]
ENCODE_INPUT_EXTS = ["stl", "obj", "ply", "off"]
CHUNK_BYTES = 64 << 20


def limit_memory():
    resource.setrlimit(resource.RLIMIT_AS, (8 << 30, 8 << 30))


def run(cmd, **kw):
    return subprocess.run(cmd, check=True, preexec_fn=limit_memory, **kw)


def build_old(commit, work):
    src, bld = os.path.join(work, "src-" + commit), os.path.join(work, "build-" + commit)
    if not os.path.isdir(src):
        os.makedirs(src)
        top = subprocess.run(["git", "-C", CADCORE, "rev-parse", "--show-toplevel"], check=True, capture_output=True, text=True).stdout.strip()
        archive = subprocess.run(["git", "-C", top, "archive", commit], check=True, capture_output=True).stdout  # the whole tree (from a subdirectory git archives only that subdirectory)
        subprocess.run(["tar", "-x", "-C", src], input=archive, check=True)
    root = src if os.path.isfile(os.path.join(src, "CMakeLists.txt")) and not os.path.isdir(os.path.join(src, "cadcore")) else os.path.join(src, "cadcore")
    run(["cmake", "-S", root, "-B", bld, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release", "-DCADCORE_TESTS=OFF"], stdout=subprocess.DEVNULL)
    run(["ninja", "-C", bld, "-j4", "cadcore"], stdout=subprocess.DEVNULL)
    return os.path.join(root, "include"), os.path.join(bld, "libcadcore.a")


def build_bench(include, lib, out):
    sources = [os.path.join(HERE, f) for f in ("benchsuite.cpp", "host.cpp")]
    run(["g++", "-O2", "-std=c++20", "-DCADCORE_BENCHSUITE_MAIN", "-I", include] + sources + [lib, "-lpthread", "-o", out])
    return out


def files_of(samples, ext):
    found = []
    for d, _, names in os.walk(samples):
        found += [os.path.join(d, n) for n in names if n.lower().endswith("." + ext)]
    return sorted(found)


def chunks(files):
    cur, size = [], 0
    for f in files:
        cur.append(f)
        size += os.path.getsize(f)
        if size >= CHUNK_BYTES:
            yield cur
            cur, size = [], 0
    if cur:
        yield cur


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--samples", required=True)
    ap.add_argument("--work", required=True, help="scratch folder for the old sources and builds")
    ap.add_argument("--build", required=True, help="cmake build folder of the current tree (libcadcore.a, cadcli)")
    ap.add_argument("--old-decode", default="774acb4")
    ap.add_argument("--old-encode", default="562d90c")
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--budget-ms", default="30", help="benchsuite --budget-ms: wall time per file and thread count after the first 3 runs")
    ap.add_argument("--threads", default="1,4")
    ap.add_argument("--formats", default="", help="comma separated extensions (default: all)")
    ap.add_argument("--no-encode", action="store_true")
    ap.add_argument("--no-decode", action="store_true")
    ap.add_argument("--write-baseline")
    ap.add_argument("--raw", help="also write every measurement here")
    a = ap.parse_args()
    os.makedirs(a.work, exist_ok=True)
    new_bin = os.path.join(os.path.abspath(a.build), "cadcli")
    old_dec = build_bench(*build_old(a.old_decode, a.work), os.path.join(a.work, "benchsuite-" + a.old_decode))
    old_enc = None if a.no_encode else build_bench(*build_old(a.old_encode, a.work), os.path.join(a.work, "benchsuite-" + a.old_encode))
    wanted = [e for e in a.formats.split(",") if e] or DECODE_EXTS
    jobs = [] if a.no_decode else [("decode", e, old_dec) for e in DECODE_EXTS if e in wanted]
    if old_enc:
        jobs += [("encode", e, old_enc) for e in ENCODE_INPUT_EXTS if e in wanted]
    calib = {"old": []}
    # rows[(side, kind, path, encoder, variant, threads)] -> per round (wall, cpu, input bytes, extra)
    rows = defaultdict(list)
    listfile, rawfile = os.path.join(a.work, "list.txt"), os.path.join(a.work, "raw.tsv")
    for kind, ext, old_bin in jobs:
        for part in chunks(files_of(a.samples, ext)):
            with open(listfile, "w") as f:
                f.write("\n".join(part) + "\n")
            for r in range(a.rounds):
                for side in (["old", "new"] if r % 2 == 0 else ["new", "old"]):
                    exe = old_bin if side == "old" else new_bin
                    if kind == "decode" and r == 0 and side == "old":
                        calib["old"].append(float(run([exe, "calibrate"], capture_output=True, text=True).stdout.split()[1]))
                    roots = ["--roots", a.samples] if ext == "catproduct" else []  # linked parts are looked up under the roots
                    for attempt in range(3):  # a run killed from outside (shared machine) is repeated
                        if os.path.exists(rawfile):
                            os.remove(rawfile)
                        rc = subprocess.run([exe, "benchsuite", "--list", listfile, "--raw", rawfile, "--threads", a.threads, "--budget-ms", a.budget_ms]
                                            + (["--encode"] if kind == "encode" else []) + roots, preexec_fn=limit_memory, stdout=subprocess.DEVNULL).returncode
                        if rc >= 0:
                            break
                        print(f"{side} {kind} {ext}: killed by signal {-rc}, repeated", file=sys.stderr, flush=True)
                    with open(rawfile) if os.path.exists(rawfile) else open(os.devnull) as f:
                        out = f.read()
                    for line in out.splitlines():
                        fields = line.split("\t")
                        if len(fields) != 9:
                            continue  # the cut last line of a killed run
                        k, path, enc, var, t, nbytes, wall, cpu, extra = fields
                        rows[(side, k, path, enc, var, int(t))].append((float(wall), float(cpu), int(nbytes), int(extra)))
            print(f"{kind} {ext}: {len(part)} files", file=sys.stderr, flush=True)
    if a.raw:
        with open(a.raw, "w") as f:
            for key, vals in sorted(rows.items()):
                for i, v in enumerate(vals):
                    f.write("\t".join(map(str, key + (i,) + v)) + "\n")
    threads = [int(t) for t in a.threads.split(",")]
    # Per format: sums over files both sides measured in every round.
    agg = defaultdict(lambda: {"n": 0, "bytes": 0, "old_w": 0.0, "new_w": 0.0, "old_c": 0.0, "new_c": 0.0,
                               "rounds": {"old": [0.0] * a.rounds, "new": [0.0] * a.rounds}, "out_old": 0, "out_new": 0})
    for (side, kind, path, enc, var, t), vals in rows.items():
        if side != "old":
            continue
        new = rows.get(("new", kind, path, enc, var, t))
        if not new or len(new) != a.rounds or len(vals) != a.rounds:
            continue
        ext = path.rsplit(".", 1)[-1].lower()
        fmt = (kind, ext if kind == "decode" else f"{enc}/{var}", t)
        g = agg[fmt]
        g["n"] += 1
        g["bytes"] += vals[0][2]
        g["old_w"] += min(v[0] for v in vals)
        g["new_w"] += min(v[0] for v in new)
        g["old_c"] += min(v[1] for v in vals)
        g["new_c"] += min(v[1] for v in new)
        g["out_old"] += vals[0][3]
        g["out_new"] += new[0][3]
        for i in range(a.rounds):
            g["rounds"]["old"][i] += vals[i][1]
            g["rounds"]["new"][i] += new[i][1]
    if calib["old"]:
        print(f"calibration ms (old binary): median {statistics.median(calib['old']):.1f}, min {min(calib['old']):.1f}, max {max(calib['old']):.1f}")
    print("kind\tformat\tthreads\tfiles\tMB\told_wall_ms\tnew_wall_ms\twall_x\told_cpu_ms\tnew_cpu_ms\tcpu_x\tnoise\tout_old_MB\tout_new_MB")
    for (kind, fmt, t), g in sorted(agg.items()):
        # noise: largest spread (max/min - 1) of one side's per-round CPU sums
        noise = max(max(r) / min(r) - 1 if min(r) > 0 else 0 for r in g["rounds"].values())
        print(f"{kind}\t{fmt}\t{t}\t{g['n']}\t{g['bytes'] / 1e6:.1f}\t{g['old_w']:.1f}\t{g['new_w']:.1f}\t{g['old_w'] / g['new_w']:.2f}\t"
              f"{g['old_c']:.1f}\t{g['new_c']:.1f}\t{g['old_c'] / g['new_c']:.2f}\t{noise * 100:.0f}%\t{g['out_old'] / 1e6:.1f}\t{g['out_new'] / 1e6:.1f}")
    if a.write_baseline:
        paths = sorted({k[2] for k in rows if k[0] == "old" and k[1] == "decode"})
        keys = {}
        for i in range(0, len(paths), 500):
            out = run([os.path.join(a.build, "cadcli"), "hash"] + paths[i:i + 500], capture_output=True, text=True).stdout
            for line in out.splitlines():
                h, n, p = line.split("\t")
                keys[p] = h + "\t" + n
        tmax = max(threads)
        with open(a.write_baseline, "w") as f:
            f.write(f"# content hash\tbytes\tmin_ms: decode with {tmax} threads at commit {a.old_decode}, min over {a.rounds} rounds "
                    f"(tools/bench_old_new.py)\n# calibration_ms\t{statistics.median(calib['old']):.3f}\n")
            for p in paths:
                vals = rows[("old", "decode", p, "-", "-", tmax)]
                f.write(f"{keys[p]}\t{min(v[0] for v in vals):.4f}\n")


if __name__ == "__main__":
    main()
