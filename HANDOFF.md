# Handoff (2026-12-14)

State: `main`, clean tree, last commit `d81ed86`. Plan: `PLAN.md`. Measurements: `kernel/MEASUREMENTS.md`. Display format: `kernel/KINS2.md`.

## Done earlier (Phases 0-1, T2.1, T2.2)

| Task | Commit | Result |
|---|---|---|
| T1.1 cadcore in WASM | d19536b | embind `Scene`, `decode`, `documentId`, `viewMesh`; `scenehash` in cadcli; `cadcore/wasm/parity.sh`: 1579 files < 1 MB, 1 differs (1-ulp DXF `sin`/`cos`, listed in `wasm/parity.known`). Needs Emscripten 7.0.0 in `~/emsdk` (`source ~/emsdk/emsdk_env.sh`). |
| T1.2/T1.3 brep in WASM, own trig | ce03c1f.. | `kcore::dmath` (`dsin`, `dcos`, `dtan`, `datan2` ...) replaces platform trig, all within 2 ulp of std; `kernel/wasm-brep` (`kbrep`, nightly `-Zbuild-std`, atomics, shared memory). STEP body hashes native == WASM on 104 files, mesh hashes on 103, CGM mesh on 379. `powi` and `sqrt` still platform. |
| T1.4 worker pool | | `kernel/web/pool.js` + `pool-worker.js`, 4 workers (D2), Node and browser; `pool_test.mjs`/`.html` hashes equal native. |
| T1.5 file input | | `kernel/web/files.js` (drop, file list, directory handle, folder picker); `files_test.mjs`, `files_test.html`, `files_ui_test.html` (19/19, drag and pick stubbed, not real OS input). |
| T1.6 conversions in the page | 9f72b59 | `brep::viewmesh::from_step` and cadcore `view_mesh` (byte-identical to the old CLIs on 11 and 90 files); `serve.py` is static only (COOP/COEP, wasm MIME); `preview_test.html` ALL PASS. |
| T2.1 crate split (D8) | 46f6141 | `kcore`, `brep`, `meshio`, `step`, `cgmir`, `cli`, `fk`, `testkit`; `wasm` and `wasm-brep` excluded; hashes unchanged. Fix: `dmath::tan` = sin/cos plus one Newton step on `atan` (else STEP cone write-read-write was unstable). |
| T2.2 one scene tree | b90e78d | `kernel/web/scene.js` `normalizeTree` validates every TREE (STEP or CAD) in one layout (`format`, `unit_to_mm`, `warnings`, `nodes{name,inst,kids,props}`, `instances`); both writers emit it (`step/src/assembly.rs tree_json`, `cadcore/src/core/viewmesh.cpp`); `scene_test.mjs` ALL PASS. Not done: one shared `Scene` implementation across C++ and Rust; per-node transforms (baked to world). |

## Done this stretch

| Task | Commit | Result |
|---|---|---|
| T2.3 KINS v2 (`.kin2`) | 3687264 | 0.32x of v1 size; positions 16 bit per part box, normals 12 bit octahedral, 1 deg split (constants kept, U3 closed); Rust and C++ encoders byte-identical (`kernel/testdata/kins2`); `.mesh` and v1 removed. Open time is NOT faster than v1: the "decodes faster" clause of the Done-when is unmet; no pixel-level v1-vs-v2 frame test (geometry-level test instead). |
| T2.4 f32 renderer | in 3687264 | JS memory per triangle 65 -> 22 bytes after open; frame hashes identical. |
| T2.5 streaming open | 5a12449 | first frame before any full-mesh chunk decodes; flat-file camera box from the header (<= 7.7e-6 of the diagonal off). |
| T2.6 B-rep-only CATParts | 9a6adbc, 7a59db0 | 225/225 local B-rep-only parts display with normals, edges, levels (above 1000 triangles). `-fexceptions` added to the cadcore WASM build. |
| T2.7 density options | 747428d | `sag_rel` and `edge_ratio` options; defaults unchanged (U3 closed: keep current). |
| T3.0 / T3.0b | 07a2b03, 8065196 | page JS < 1 ms per frame; the "25 ms outside the GPU" is the sync `readPixels` of the timing method. Instanced WebGL draws: GL memory 7x less on the largest scene, GPU frame +20 % (9.3 -> 11.5 ms). `?expand=1` kept as reference path. |
| T3.1 benchmark | 65aae58 | `kernel/tools/cpu_bench_runs.py`; spread >= 5 % on 8 of 15 scenes on this desktop (partial). |
| T3.2 / T3.3 | a44f0f4, 1425093 | no gain from cluster binning or f32 setup; findings only. |
| T3.4 / T3.5 | d81ed86 | per-tile background flags kept (0.7-2.9 ms faster, output identical); stripe present fixed but not the default (slower on large scenes). |

## Open

- T3.6 (large scenes: per-instance LOD, occlusion from previous depth: changes output, needs approval of any pixel difference) and T3.7 (picking from the id buffer): not started.
- Bigger renderer options not approved: deferred per-triangle setup at tile time; per-triangle plane data in the record.
- T3.0 Done-when needs a headed run on a quiet host (the Nvidia GPU is not usable here: driver stack broken).
- Decision pending: keep or remove `?expand=1` (gl.js, ~10 lines); stripes as default or not.
- Tessellation bugs seen, not investigated: one STEP input with self-crossing edges (flipped normals at edge_ratio 0.1); two STEP inputs with faces off their surface by ~1.5 % of the diagonal at every density.
- Mixed CATParts: 2 of 35 disagree between stored mesh and B-rep area; the surfaces-only fallback may show helper surfaces CATIA hides.
- Phase 0 (T0.x clean-up), T1.x leftovers, Phases 4-7: see `PLAN.md`.

## Baseline failures (not regressions)

- `cargo test`: `kcore --test raster random_triangles_never_break_the_rasterizer` (subtract overflow, `raster.rs`).
- `ctest`: `corpus` (15 overwritten CATParts, U5), `perf` (timing under load).
- `render_test`: time budgets fail on a loaded host; cracks, spills, occlusion are 0.
- `files_test.mjs`, `pool_test.mjs`, `scene_test.mjs` run in Node against git-ignored fixtures (`kernel/web/fixtures/`); rebuild them by hand.
- CI (`.github/workflows/ci.yml`: rust, cadcore, wasm, cadcore-wasm, python) never ran on GitHub; PR #2 (phase0-cleanup) showed 0 checks.

## Working rules learned

- Push only `git push origin main:refs/heads/phase0-cleanup`; never to `main`, no tags (the auto-mode classifier blocked other pushes). Commit trailer `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.
- Test server: `PORT=18431 python3 kernel/web/serve.py`, stop it with `fuser -k 18431/tcp` (never `pkill -f`; port 8765 is another project). Browser tests: `preview_test.html`, `files_ui_test.html`, `present_test.html`, `gl_instanced_test.html`.
- Not verified: files over the size limits of the parity runs (1 MB cadcore, 3 MB STEP, 600 KB CGM), real OS drag-and-drop and the native folder dialog, clippy/rustfmt/clang-format in CI, the 15 overwritten CATParts (U5, needs the user's backup).
- Branch `wip/mesh-decoders-lossless` is kept for review.

- `tools/private_guard.py` refuses sample and file names in committed files and in commit messages: use neutral names (triangle counts, keys).
- Rebuild the git-ignored WASM outputs (`web/k.wasm`, `kbrep.wasm`, `cadcore.wasm`, `cadcore.js`) after pulling; `scene_test` fails on stale ones.
- Benchmarks: record only on a quiet host (see the gating in `cpu_bench_runs.py`); a gain smaller than the scene's own spread is not a gain.
