# Kernel hand-off (2026-12-11)

State of the B-rep kernel on `main` a617a9b. Open work in detail: `kernel/README.md` "Open work". Delete this file when
its items are done or moved.

## Done since the last hand-off
- Instanced scenes (KINS file, per-instance culling; native and browser).
- CATIA CGM: failed faces 71 -> 0, open mesh edges 236 -> 0 (fold triangles, shared crossing points); `cgm --out` on the
  largest part 18 min -> 30 s; corrupt inputs (no `V5_CFV` header) reported apart from kernel statistics.
- Edges: depth test with the surface's depth slope (edges on grazing surfaces were hidden).
- STEP mesher: no longer takes the self-overlap path (38 files had panicked); output identical to before.
- Renderer speed pass, pixels identical: draw about 20% less one-thread CPU on 99k triangles; record arrays grow on overflow.

## Measured (quiet machine, 2026-12-11, native, 4 threads, 3840x2160, median of 5 interleaved runs)
| Mesh | Triangles | Edge segments | Before -> after ms |
|---|---|---|---|
| small part | 7k | 9k | 6.4 -> 6.2 |
| large assembly | 99k | 898k | 20.8 -> 17.8 (best 17.1) |
| same, full detail | 1.39M | 898k | 38.7 -> 36.4 |
| board | 208k | 125k | 29.6 -> 28.5 |

Meshes in `kernel/web/meshes` carry no edges (old files): regenerate with `brep mesh FILE.stp --out DIR` for edge timings.

## Left (by payoff)
1. Renderer: 99k with edges is 1.2 ms over 16.6 ms. Costs: binning, triangle fill setup (`small`), edge pixels. Browser
   4-thread timing on a quiet machine not done. User decisions: cheaper reciprocal square root (changes pixels), stripes
   as page default. Not approved: presenting through WebGL.
2. IR v3 to open IGES, SAT, Parasolid, OCCT BREP, 3DM: waiting for the user's go (`cadcore/research/cgm/KERNEL_SPEC.md`).
3. Corpus-wide boolean and fillet checks (today 15 files, one tool shape).
4. Tessellation: edges sampled 10x finer than faces (`tess::Opts::edge_ratio` 0.1), 2-3x the triangles.
5. CGM, unproved for lack of a separating corpus instance: circle p-curve frame on NURBS, kind 13 matrix order
   (`cadcore/research/cgm/FINDINGS.md`, Status 2026-12-10). 15 overwritten CATIA parts need the user's backup.
6. Writers: kinds 13/14 as spline fits; STEP: 18,313 validator violations not proved per file.

## Waiting for the user
- Visual check of renders in `renders/cgm-faces`, `renders/cgm-edges`, `renders/cgm-leftovers` (git-ignored).
- Whether smooth (tangent) edges should be drawn stronger than half intensity.
- preview_test "middle click recentres" fails on main too (not investigated).
- cadcore `corpus` ctest fails 15 assertions (assembly_gt.cpp:78), not checked against its base.

## How to resume
- Tests: `cd kernel && cargo test --release -j4 --workspace` under `ulimit -v 8388608`, `RUST_TEST_THREADS=4`; the
  git-ignored `kernel/data/catia_steps.tsv` is stale (8 of 15 paths gone): set `BREP_STEP_LIST` to a valid list.
- CGM corpus: `kernel/tools/cgm_corpus.py` with the git-ignored `kernel/results/2026-12-09-cgm/parts.txt`.
- Renderer: `raster_bench FILE.mesh 3840 2160` (`MODE=mt|st`, `LEVEL`, `HASHES`, `DUMP`, `PERVIEW`); measure only when
  `uptime` shows no other load; interleave old/new builds.
- Leftover: worktree `.claude/worktrees/agent-a2b63de4c0a7c67f5` holds an unmerged cadcore speed round; branch
  `wip/cpu-raster` is superseded.
- Rules: public repo, no data, sample names or local paths (`tools/private_guard.py`); at most 4 workers, 8 GB.
