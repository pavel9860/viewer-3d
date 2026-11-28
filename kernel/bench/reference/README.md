# Reference-kernel benchmarks

Runs the suite in `../CASES.md` on OCCT, Manifold and Truck and writes one TSV (format in `CASES.md`).
Reference kernels run in their own processes; nothing here is linked into our kernel.

## Setup (local, not committed)

A data directory `BASELINES` (default `<repo>/samples/baselines`, gitignored) holds:

```
uv venv --python 3.12 $BASELINES/py
uv pip install --python $BASELINES/py/bin/python cadquery-ocp manifold3d numpy
```

Truck is built by `run.sh` into `$BASELINES/truck-target` (`cargo build --release -j2`, standalone project in
`truck/` with its own `[workspace]`; crates from crates.io).

## Run

```
BASELINES=... ./run.sh OUT.tsv [STEP_LIST.tsv]
```

`STEP_LIST.tsv`: tab-separated, column 2 = path of a STEP file (read at run time; adds `step_import:` and `tess:`
cases). Single kernel: `PYTHONPATH=. $BASELINES/py/bin/python occt.py --out OUT.tsv [--filter REGEX] [--threads 1,4]`
(same for `manifold.py`; `truck.py` also needs `TRUCK_BIN`).

Limits: each process runs under `ulimit -v 8388608`; at most 4 threads; every (case, threads) has a 60 s deadline
(a timeout row reports the reps finished). Each case runs in a forked child (Python) or subprocess (Truck).
Timing: one warm-up, then 5 reps (primitives: 1000 bodies per rep; booleans, blends, tess_sphere), 3 reps (STEP,
tess); min and median in ms. For `tess:` the mesh is cleaned (untimed) before each rep.
Threads 1 and 4 are run only for the case kinds a kernel can parallelise (see below).

## Versions and parallel switches

Versions are listed in the manifest row of the data directory. Python 3.12; `cadquery-ocp` (OCCT 8.0 bindings);
`manifold3d`; Truck crates truck-modeling 0.6.0, truck-shapeops 0.4.0, truck-meshalgo 0.4.0, truck-stepio 0.3.0.

| kernel | switch | cases run at 4 threads |
|---|---|---|
| OCCT | `OSD_ThreadPool.DefaultPool_s(n)`; `SetRunParallel(n>1)` on boolean builders; `isParallel` of `BRepMesh_IncrementalMesh` | booleans, plates, tess |
| Manifold | no API; its TBB pool follows the process CPU affinity, so n CPUs are pinned with `sched_setaffinity` | primitives, booleans, plates |
| Truck | rayon global pool size (`--threads`) | booleans, plates, tess |

## Notes per kernel

- OCCT: volume and area by `BRepGProp`; valid = `BRepCheck_Analyzer`; tess volume/closed from the triangulation (welded
  at 1e-6). Chamfer adds no corner patch differences beyond what CASES.md states. Fillet/chamfer/STEP run at 1 thread.
- Manifold: circles use n = ceil(pi / acos(1 - 0.01/r)) segments (chord sagitta <= 0.01 mm); sphere facets have a
  larger error at their centres (see `vol_rel_err`). Booleans are lazy; `num_tri()` is called inside the timed region.
  No fillet/chamfer/STEP/B-rep tessellation: `unsupported`.
- Truck: no fillet/chamfer, no multi-tool boolean (`_batch` unsupported). Cut is `and(a, not(b))`, tolerance 0.05.
  Volume/area/closed come from a tessellation (no B-rep integrals), valid = all shells `ShellCondition::Closed`.
  Tessellation tolerance is one absolute value (no angular deflection). Failures (None or panic) are reported in `note`.
- Fornjot: skipped. fj-core 0.49 (current on crates.io) has sweep/transform/triangulate operations but no boolean
  operations and no sphere, cone or torus builders, so it cannot run any boolean, blend or curved-primitive case.
