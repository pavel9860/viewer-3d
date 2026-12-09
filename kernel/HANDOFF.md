# Kernel hand-off (2026-12-09)

State of the B-rep kernel at `main` c34ebd1 and what is left to finish it. Percentages are estimates of the remaining
work by area, from the measurements below, not a formal metric. Delete this file when its items are done or moved.

## Done
| Area | State | Measured |
|---|---|---|
| Core (geometry, NURBS, exact predicates, SSI, topology, trim, triangulation, check) | done | `ssi_cases` all pass, `pred_bench` 0 wrong signs |
| Booleans, fillets, sewing, functional layer (`fk`) | done for the verified cases | 15 CATIA STEP files: A-B, A^B, AuB hashes stable |
| STEP import (AP203/214/242, units, colours, AP242 triangles) | done | 557 files, 159,832 faces; `step_edges` 27,782 edges, 0 misses |
| STEP and IR writers, round trip | done | IR byte-identical on 15 files |
| CATIA CGM IR -> B-rep -> mesh | done | 1,683 parts: 549,982 faces, 0 skipped, 0 failed; 1,657 of 1,657 complete; 236 open mesh edges (dropped lobes of overshooting curves) |
| IR additions agreed with cadcore (TOLS, torus scales, bent plane, hyperbola) | done, both sides | skipped faces 62 -> 0 |
| Thread pool, determinism (1 vs 4 workers), load-aware speed tests | done | 358 tests pass, 1 ignored |

## Progress by area (estimate)
| Area | Done | Left |
|---|---|---|
| STEP import | 95% | 18,313 validator violations, judged file data; not proved per file |
| CATIA CGM to mesh | 100% | 0 failed faces; open: conforming mesh at tangent contacts (edge samples at the contact), circle p-curve frame on NURBS (knot start or box middle, not told apart); surface kind 13 matrix order unproved (corpus matrices are symmetric) |
| Booleans and modelling | 80% | verified on 15 files with a cylinder tool only; no corpus-wide boolean or fillet run |
| Writers (STEP, IR) | 90% | exact entities missing for kinds 13/14 (spline fits instead) |
| CPU renderer, 60 fps at 4K | 60% | native <= 16.6 ms up to about 41k triangles; 63k: 21.5 ms, 99k: 28 ms; browser meets it only at 16.6k (13.1 ms with stripes) |
| Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM) | 0% | blocked on the IR v3 decision |
| **Kernel overall** | **about 80%** | weighted by remaining effort: renderer and other formats are the largest parts |

## To finish (by payoff)
1. Renderer: instancing is DONE on branch `kernel/instancing` (KINS file: parts stored once, per-instance similarity
   transforms, per-instance culling; `brep mesh --instanced`, `kcore::instance`, `raster.js` `createInstRenderer`, native
   `raster_bench` with `kins.rs`; baked files still work). Left: record buffers are still allocated for the worst case
   (no overflow growth), the WebGL/preview path expands the instances lazily (no instanced WebGL), `wip/cpu-raster` was
   not used. Still open: shading cost (about 30% of thread time; a cheaper reciprocal square root changes pixels, the
   user decides); stripes presenting as the page default (fastest in the browser, 1-3 ms under one opaque canvas: a
   page-structure change, the user decides); measure on a GPU-composited canvas (`--use-angle=gl-egl` gives WebGL on
   the Intel GPU headless; 2D canvas acceleration not verified).
2. CGM: done (71 -> 0 failed faces, `cadcore/research/cgm/FINDINGS.md`, Status 2026-12-09, last section). Left: the 236 open mesh edges come from dropped lobes of curves that overshoot a boundary; a conforming mesh needs the contact as an edge sample of both edges. `cgm --out` on the 292k-face part takes minutes (main thread, writer) while meshing takes 4 s: not looked at.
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
- Branches left: `wip/cpu-raster` (unfinished multi-item `bin_append`; superseded by `kernel/instancing`).
- Rules: public repo, no data, sample names or local paths (`tools/private_guard.py`); at most 4 workers, 8 GB.
