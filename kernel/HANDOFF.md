# Kernel hand-off (2026-12-09)

State of the B-rep kernel on `main` after the instancing and CGM-faces merges and what is left to finish it. Percentages are estimates of the remaining
work by area, from the measurements below, not a formal metric. Delete this file when its items are done or moved.

## Done
| Area | State | Measured |
|---|---|---|
| Core (geometry, NURBS, exact predicates, SSI, topology, trim, triangulation, check) | done | `ssi_cases` all pass, `pred_bench` 0 wrong signs |
| Booleans, fillets, sewing, functional layer (`fk`) | done for the verified cases | 15 CATIA STEP files: A-B, A^B, AuB hashes stable |
| STEP import (AP203/214/242, units, colours, AP242 triangles) | done | 557 files, 159,832 faces; `step_edges` 27,782 edges, 0 misses |
| STEP and IR writers, round trip | done | IR byte-identical on 15 files |
| CATIA CGM IR -> B-rep -> mesh | done | 1,561 parts: 544,445 faces, 0 skipped, 0 failed; 1,561 of 1,561 complete (17 corrupt inputs excluded); 0 open mesh edges (overshooting curves: folds and shared crossing points) |
| IR additions agreed with cadcore (TOLS, torus scales, bent plane, hyperbola) | done, both sides | skipped faces 62 -> 0 |
| Instanced scenes (KINS file: parts once + per-instance similarity transforms, culling; `brep mesh --instanced`, `kcore::instance`, `raster.js` `createInstRenderer`) | done | flat shading pixel-identical to the expanded baked path; 43-instance assembly 86 MB -> 12.7 MB |
| Thread pool, determinism (1 vs 4 workers), load-aware speed tests | done | 358 tests pass, 1 ignored |

## Progress by area (estimate)
| Area | Done | Left |
|---|---|---|
| STEP import | 95% | 18,313 validator violations, judged file data; not proved per file |
| CATIA CGM to mesh | 99% | 0 failed faces, 0 open mesh edges; surface kind 13 matrix order and the circle p-curve frame on NURBS unproved (no corpus instance separates the readings) |
| Booleans and modelling | 80% | verified on 15 files with a cylinder tool only; no corpus-wide boolean or fillet run |
| Writers (STEP, IR) | 90% | exact entities missing for kinds 13/14 (spline fits instead) |
| CPU renderer, 60 fps at 4K | 65% | native <= 16.6 ms up to about 41k triangles; 63k: 21.5 ms, 99k: 28 ms; browser meets it only at 16.6k (13.1 ms with stripes) |
| Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM) | 0% | blocked on the IR v3 decision |
| **Kernel overall** | **about 80%** | weighted by remaining effort: renderer and other formats are the largest parts |

## To finish (by payoff)
1. Renderer: shading cost (about 30% of thread time; a cheaper reciprocal square root changes pixels, the user
   decides); stripes presenting as the page default (fastest in the browser, 1-3 ms under one opaque canvas: a
   page-structure change, the user decides); measure on a GPU-composited canvas (`--use-angle=gl-egl` gives WebGL on
   the Intel GPU headless; 2D canvas acceleration not verified); instancing leftovers: record buffers sized for the
   worst case (no overflow growth), WebGL/preview expand instances (no instanced WebGL), `render_test`/`preview_test`
   not run on KINS files, timings measured on a loaded machine only.
2. CGM leftovers (2026-12-10, branch `kernel/cgm-leftovers`): the open mesh edges are closed (236 -> 0: lobes of negative
   winding are kept as fold triangles, crossing and touch points split every neighbour edge chain) and `cgm --out` on the
   292k-face part takes 30 s (was 18 min: the normal transfer's grid ring scan, now a k-d tree, byte-identical). Left, both
   undecidable on the corpus (`FINDINGS.md`, Status 2026-12-10, says which instance settles each): the circle p-curve frame on a
   NURBS surface (knot start or box middle: box width = knot width on all 6 surfaces) and the kind 13 matrix order (all 168
   matrices are scalings). The 6 parts changed by the failed-faces round and the 3 parts of this round (fold triangles, +0.02..0.07 area)
   await the user's visual check. `--out` is now dominated by the single-threaded simplification (17-26 s on that part).
3. IR v3 (3D vertices and edge curves, faces without p-curves) to open IGES, SAT, Parasolid, OCCT BREP, 3DM: needs the
   user's go (proposal in `cadcore/research/cgm/KERNEL_SPEC.md`).
4. Corpus-wide boolean and fillet checks (today 15 files, one tool shape).
5. Tessellation: edges sampled 10x finer than faces (`tess::Opts::edge_ratio` 0.1) gives 2-3x the triangles.

## Decisions on record
- The user judges visuals. Edge detail levels were rejected (2026-12-09): full edges, only off-screen, behind-eye and
  sub-pixel edges are skipped.
- Presenting the CPU frame through a WebGL texture is not approved.
- IR: TOLS is a tagged trailing section, magic stays v2; a coedge end at a vertex may lie off it by its edge's tolerance
  plus the largest other tolerance there (CGM stores no vertex tolerance).
- Waiting for the user: faces that fail after triangulation still emit triangles; colours, edges, preview UI, detail
  levels.

## How to resume
- Build and test: `cd kernel && cargo test --release -j4 --workspace` under `ulimit -v 8388608`, `RUST_TEST_THREADS=4`.
- Corpus: `BREP_STEP_LIST` or `kernel/data/catia_steps.tsv` (git-ignored); CGM corpus via `tools/cgm_corpus.py`.
- Renderer: `cargo run --release -p kcore --example raster_bench FILE.mesh 3840 2160` (`DUMP`, `NOBOUNDS`, `LEVEL`);
  browser: `web/cpu_bench.py`; measure only on an idle machine.
- Branches left: `wip/cpu-raster` (superseded by the merged instancing; can be deleted).
- Rules: public repo, no data, sample names or local paths (`tools/private_guard.py`); at most 4 workers, 8 GB.
