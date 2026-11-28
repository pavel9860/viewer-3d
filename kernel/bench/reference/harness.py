"""Shared benchmark driver: case table, timing, validation, TSV output.

A kernel module defines a class with the methods used below (make, boolean, cut_many, blend, measure,
import_step, tessellate, mesh, force, set_threads) and calls `main(kernel_class, name)`.
Unsupported operations raise `Unsupported`.  Each (case, threads) runs in a forked child with a 60 s deadline.
"""
import argparse, math, multiprocessing as mp, os, re, statistics, sys, time
import numpy as np

PI = math.pi
TIMEOUT_S = 60
COLUMNS = "kernel case threads reps ms_min ms_median faces tris volume volume_exact area valid note".split()


class Unsupported(Exception):
    pass


def _box(lo, hi): return ("box", lo, hi)
def _cyl(r, h, axis="z", at=(0, 0, 0)): return ("cyl", r, h, axis, at)


BOX20 = _box((-10, -10, -10), (10, 10, 10))
A = 20.0
FILLET_V = (A - 4) ** 3 + 6 * 2 * (A - 4) ** 2 + 3 * PI * 4 * (A - 4) + 4 / 3 * PI * 8
CHAMFER_V = (A - 4) ** 3 + 6 * 2 * (A - 4) ** 2 + 6 * 4 * (A - 4) + 2 * 8


def plate_tools(n):
    return [_cyl(2, 10, "z", (-50 + (i + .5) * 100 / n, -50 + (j + .5) * 100 / n, 0)) for i in range(n) for j in range(n)]


def plate_exact(n): return 100 * 100 * 5 - n * n * PI * 4 * 5


# name -> dict(kind, spec fields, exact volume, reps)
CASES = {
    "prim_box": dict(kind="prim", spec=_box((-5, -10, -15), (5, 10, 15)), exact=6000.0),
    "prim_cyl": dict(kind="prim", spec=_cyl(5, 20), exact=PI * 25 * 20),
    "prim_sphere": dict(kind="prim", spec=("sphere", 5), exact=4 / 3 * PI * 125),
    "prim_cone": dict(kind="prim", spec=("cone", 5, 2, 10), exact=PI * 10 / 3 * (25 + 10 + 4)),
    "prim_torus": dict(kind="prim", spec=("torus", 10, 2), exact=2 * PI ** 2 * 10 * 4),
    "bool_box_cyl": dict(kind="bool", op="cut", a=BOX20, b=_cyl(4, 30), exact=8000 - PI * 16 * 20),
    "bool_sphere_box": dict(kind="bool", op="common", a=("sphere", 10), b=_box((-7,) * 3, (7,) * 3), exact=None),
    "bool_tee": dict(kind="bool", op="fuse", a=_cyl(5, 40, "x"), b=_cyl(5, 40, "y"),
                     exact=2 * PI * 25 * 40 - 16 / 3 * 125),
    "bool_torus_box": dict(kind="bool", op="cut", a=("torus", 10, 2), b=_box((0, -20, -20), (20, 20, 20)),
                           exact=PI ** 2 * 10 * 4),
    "fillet_box": dict(kind="blend", op="fillet", base=BOX20, d=2.0, select="all", exact=FILLET_V),
    "chamfer_box": dict(kind="blend", op="chamfer", base=BOX20, d=2.0, select="all", exact=CHAMFER_V),
    "fillet_plate_holes": dict(kind="blend", op="fillet", base="plate_8", d=0.5, select="top_holes", exact=None),
    "tess_sphere": dict(kind="tess_sphere", spec=("sphere", 10), chord=0.001, exact=4 / 3 * PI * 1000),
}
for _n in (4, 8, 16):
    CASES[f"bool_plate_{_n}"] = dict(kind="plate", n=_n, batch=False, exact=plate_exact(_n))
    CASES[f"bool_plate_{_n}_batch"] = dict(kind="plate", n=_n, batch=True, exact=plate_exact(_n))
PRIM_COUNT = 1000
PLATE = _box((-50, -50, -2.5), (50, 50, 2.5))
REPS = dict(prim=5, bool=5, plate=5, blend=5, tess_sphere=5, step=3, tess=3)


def step_cases(tsv):
    with open(tsv) as f:
        paths = [ln.split("\t")[1] for ln in f.read().splitlines() if "\t" in ln]
    out = {}
    for p in paths:
        b = os.path.basename(p)
        out[f"step_import:{b}"] = dict(kind="step", path=p, exact=None)
        out[f"tess:{b}"] = dict(kind="tess", path=p, chord=0.01, ang=0.5, exact=None)
    return out


# ---------------------------------------------------------------- case preparation

def prepare(k, c):
    """Return (op, reset, post): op is timed, reset runs untimed before each run, post(result) -> measure dict."""
    kind = c["kind"]
    no_reset = None
    if kind == "prim":
        def op(): return [k.make(c["spec"]) for _ in range(PRIM_COUNT)]
        return op, no_reset, lambda r: k.measure(r[-1])
    if kind == "bool":
        a, b = k.make(c["a"]), k.make(c["b"])
        return (lambda: k.boolean(c["op"], a, b)), no_reset, k.measure
    if kind == "plate":
        plate, tools = k.make(PLATE), [k.make(t) for t in plate_tools(c["n"])]
        def op():
            if c["batch"]:
                return k.cut_many(plate, tools)
            r = plate
            for t in tools:
                r = k.boolean("cut", r, t)
            return r
        return op, no_reset, k.measure
    if kind == "blend":
        base = c["base"]
        shape = k.cut_many(k.make(PLATE), [k.make(t) for t in plate_tools(8)]) if base == "plate_8" else k.make(base)
        return (lambda: k.blend(c["op"], shape, c["d"], c["select"])), no_reset, k.measure
    if kind == "step":
        return (lambda: k.import_step(c["path"])), no_reset, k.measure
    if kind in ("tess", "tess_sphere"):
        shape = k.import_step(c["path"]) if kind == "tess" else k.make(c["spec"])
        ang = c.get("ang", 0.5)
        def post(_):
            m = k.measure(shape)
            m.update(mesh_stats(*k.mesh(shape), exact_r=10.0 if kind == "tess_sphere" else None))
            return m
        return (lambda: k.tessellate(shape, c["chord"], ang)), (lambda: k.clean_mesh(shape)), post
    raise ValueError(kind)


def case_reps(c):
    return REPS.get(c["kind"] if c["kind"] != "bool" else "bool")


def mesh_stats(pts, tris, exact_r=None):
    """Closed-mesh check (welded vertices, every edge shared by two triangles), mesh volume and tri count."""
    pts, tris = np.asarray(pts, float).reshape(-1, 3), np.asarray(tris, np.int64).reshape(-1, 3)
    out = dict(tris=len(tris))
    if not len(tris):
        return dict(out, closed=False, mesh_volume=0.0)
    _, inv = np.unique(np.round(pts / 1e-6).astype(np.int64), axis=0, return_inverse=True)
    t = inv.ravel()[tris]
    t = t[(t[:, 0] != t[:, 1]) & (t[:, 1] != t[:, 2]) & (t[:, 0] != t[:, 2])]
    e = np.sort(np.concatenate([t[:, [0, 1]], t[:, [1, 2]], t[:, [2, 0]]]), axis=1)
    _, cnt = np.unique(e, axis=0, return_counts=True)
    p0, p1, p2 = (pts[tris[:, i]] for i in range(3))
    out.update(closed=bool((cnt == 2).all()), mesh_volume=float(np.einsum("ij,ij->", p0, np.cross(p1, p2)) / 6),
               mesh_area=float(np.linalg.norm(np.cross(p1 - p0, p2 - p0), axis=1).sum() / 2))
    if exact_r:
        out["dev"] = float(exact_r - np.linalg.norm((p0 + p1 + p2) / 3, axis=1).min())
    return out


# ---------------------------------------------------------------- child / parent

def _child(conn, kcls, name, c, threads):
    try:
        k = kcls()
        k.set_threads(threads)
        op, reset, post = prepare(k, c)
        reps = case_reps(c)
        res = None
        for i in range(reps + 1):
            if reset:
                reset()
            t0 = time.perf_counter()
            res = op()
            k.force(res)
            dt = (time.perf_counter() - t0) * 1e3
            if i:
                conn.send(("t", dt))
        conn.send(("m", post(res)))
    except Unsupported as e:
        conn.send(("u", str(e)))
    except BaseException as e:  # report every failure as data
        conn.send(("e", f"{type(e).__name__}: {e}"[:300].replace("\t", " ").replace("\n", " ")))
    conn.close()


def run_case(kcls, kname, name, c, threads):
    reps = case_reps(c)
    row = dict(kernel=kname, case=name, threads=threads, reps=reps, volume_exact=c["exact"], note="")
    ctx = mp.get_context("fork")
    parent, child = ctx.Pipe(duplex=False)
    p = ctx.Process(target=_child, args=(child, kcls, name, c, threads))
    p.start()
    child.close()
    deadline, times, meas = time.time() + TIMEOUT_S, [], None
    while True:
        left = deadline - time.time()
        if left <= 0 or not parent.poll(left):
            row["note"] = f"timeout {TIMEOUT_S} s after {len(times)} of {reps} timed reps"
            break
        try:
            tag, val = parent.recv()
        except EOFError:
            row["note"] = "child died (out of memory or crash)"
            break
        if tag == "t":
            times.append(val)
        elif tag == "m":
            meas = val
            break
        elif tag == "u":
            row["note"] = "unsupported" + (f": {val}" if val else "")
            break
        else:
            row["note"] = val
            break
    if p.is_alive():
        p.kill()
    p.join()
    row["reps"] = len(times) or reps
    if times:
        row["ms_min"], row["ms_median"] = round(min(times), 3), round(statistics.median(times), 3)
    if meas:
        fill_row(row, meas, c)
    return row


def fill_row(row, m, c):
    notes = [m.get("note", "")] if m.get("note") else []
    vol = m.get("mesh_volume") if "mesh_volume" in m else m.get("volume")
    row.update(faces=m.get("faces"), tris=m.get("tris"), volume=vol, area=m.get("mesh_area", m.get("area")))
    valid = m.get("valid")
    if "closed" in m:
        notes.append(f"mesh_closed={str(m['closed']).lower()}")
        notes.append(f"brep_volume={m.get('volume'):.6g}" if m.get("volume") is not None else "")
        valid = bool(valid) and m["closed"] if valid is not None else m["closed"]
    if "dev" in m:
        notes.append(f"max_centroid_gap={m['dev']:.3g}")
    if c.get("exact") and vol is not None:
        notes.append(f"vol_rel_err={(vol - c['exact']) / c['exact']:.3e}")
    row["valid"] = None if valid is None else str(bool(valid)).lower()
    row["note"] = "; ".join(n for n in notes if n)


def fmt(v):
    if v is None:
        return ""
    return f"{v:.9g}" if isinstance(v, float) else str(v)


def main(kcls, kname, runner=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--steps", help="TSV list of STEP files (column 2 = path)")
    ap.add_argument("--filter", default="", help="regex on case names")
    ap.add_argument("--threads", default="1,4")
    a = ap.parse_args()
    cases = dict(CASES)
    if a.steps:
        cases.update(step_cases(a.steps))
    rx = re.compile(a.filter)
    new = not os.path.exists(a.out) or os.path.getsize(a.out) == 0
    with open(a.out, "a") as out:
        if new:
            out.write("\t".join(COLUMNS) + "\n")
        for name, c in cases.items():
            if not rx.search(name):
                continue
            kinds = kcls.PARALLEL_KINDS
            for t in [int(x) for x in a.threads.split(",")]:
                if t > 1 and c["kind"] not in kinds:
                    continue
                row = runner(kname, name, c, t) if runner else run_case(kcls, kname, name, c, t)
                out.write("\t".join(fmt(row.get(col)) for col in COLUMNS) + "\n")
                out.flush()
                print(f"{kname} {name} t={t} {row.get('ms_min','-')} ms {row['note']}", file=sys.stderr)
