"""Truck reference driver: runs the standalone truck-bench binary per (case, threads) with a 60 s deadline.
Usage: TRUCK_BIN=<path to truck-bench> python truck.py --out FILE [--steps TSV] [--filter RX] [--threads 1,4]
Parallel switch: rayon global pool size (truck-meshalgo/topology use rayon)."""
import os, statistics, subprocess
import harness
from harness import main, TIMEOUT_S


class Truck:
    PARALLEL_KINDS = {"bool", "plate", "tess", "tess_sphere"}


def run_truck(kname, name, c, threads):
    reps = harness.REPS[c["kind"]]
    row = dict(kernel=kname, case=name, threads=threads, reps=reps, volume_exact=c["exact"], note="")
    kind, _, _ = name.partition(":")
    cmd = [os.environ["TRUCK_BIN"], "--case", kind, "--threads", str(threads)]
    if "path" in c:
        cmd += ["--step", c["path"]]
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=TIMEOUT_S)
        line = p.stdout.strip().splitlines()[-1] if p.stdout.strip() else ""
    except subprocess.TimeoutExpired:
        row["note"] = f"timeout {TIMEOUT_S} s"
        return row
    kv = dict(x.split("=", 1) for x in line.split(";") if "=" in x)
    if not kv or "error" in kv:
        row["note"] = kv.get("error", f"no output (exit {p.returncode}): {p.stderr.strip()[-120:]}")
        return row
    ts = [float(t) for t in kv["times"].split(",")]
    row.update(reps=len(ts), ms_min=round(min(ts), 3), ms_median=round(statistics.median(ts), 3))
    m = {k: float(kv[k]) for k in ("volume", "area", "mesh_volume", "mesh_area") if k in kv}
    m.update({k: int(kv[k]) for k in ("faces", "tris") if k in kv})
    m.update({k: kv[k] == "true" for k in ("valid", "closed") if k in kv})
    m["note"] = kv.get("note", "")
    harness.fill_row(row, m, c)
    return row


if __name__ == "__main__":
    main(Truck, "truck", run_truck)
