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
- Branch `wip/mesh-decoders-lossless`: merged with `-s ours` (2207987, tree unchanged): main already holds its content in a later form (OBJ normals and per-mesh vertex colours, polyline colours stored via `usemtl`, PLY edge colours). No unmerged branches remain.

- `tools/private_guard.py` refuses sample and file names in committed files and in commit messages: use neutral names (triangle counts, keys).
- Rebuild the git-ignored WASM outputs (`web/k.wasm`, `kbrep.wasm`, `cadcore.wasm`, `cadcore.js`) after pulling; `scene_test` fails on stale ones.
- Benchmarks: record only on a quiet host (see the gating in `cpu_bench_runs.py`); a gain smaller than the scene's own spread is not a gain.

## Review and planning session (2026-12-12 .. 14)

Produced `PLAN.md` (scope, decisions D1-D11, measured state, editing seam, tasks T0-T7, user decisions U3-U8) and removed the three old hand-off files (`kernel/`, `cadcore/`, `cadcore/research/cgm/`); their open items went into `PLAN.md`. Commits: 6b83787, cd402cc, 6eb124e.

User decisions recorded there:
- Scope: a viewer now with a CATIA V5 (P3)-like UI; editing later through one common model (feature tree + exact geometry + stored tessellation) with a per-entity source link, so unchanged entities write back byte-for-byte. No per-format operations. `fk` frozen (future LLM use).
- D7: WebGL and the CPU renderer both stay; WebGL drives the UI.
- T1.1: Emscripten for cadcore, no rewrite.
- D11: standard libraries allowed freely (C/C++ std, Emscripten runtime, Rust `core`/`alloc`/`std`, browser APIs); no other third-party code.

Findings from the review (state on 2026-12-12; later commits above supersede where they differ):
- 43 % of `brep` (6.5k of 15.3k lines) was file I/O, which led to the T2.1 split; the `.mesh` writer existed twice (C++ `cadcli` and Rust `mesh_file.rs`), removed in T2.3.
- KINS v1: 34 B per triangle + 12 B per vertex, no quantization, compression or chunk table; `raster.js` widened data to `Float64Array` at load. These were the reasons for T2.3/T2.4.
- `cadcore/CMakeLists.txt` named `wasm/bindings.cpp`, which did not exist; `FORMAT_COVERAGE.md` is stale (dated 2026-11-22).
- Exact CATIA geometry: CGMIR v2 (`cadcore/include/cadcore/brep.hpp`); IR v3 (3D vertices, edge curves) is only a proposal. OSMX feature-tree containers rebuild byte-exact (407/407) but their meaning is decoded only in Python research code. The CATPart writer has layer 1 (CGM stream) only, and no written file has been opened in CATIA.
- WebGL measured (headless Chrome, Intel UHD 630 via ANGLE, 3840x2073, load 5.8, meshes without edges): GPU median 3.7 ms (7.9k triangles), 10.7 ms (66k), 10.7 ms (223k). Page 22-34 fps; T3.0 later showed the extra time comes from the timing `readPixels`.
- Test baseline then: `cargo test` failed only `step_p21 numbers_match_str_parse_on_the_corpus` (missing paths in `kernel/data/catia_steps.tsv`, `unwrap`); ctest `roundtrip_corpus_full` hits `bad_alloc` under 8 GB on a 30 MB DXF after 185 s, and 6 binary DXFs fail with "unreferenced-polylines" (T0.5). Not re-run in this session after the later commits.
- Web research: CAD systems translate imports into their native model, and imports arrive without history (direct editing; Onshape records direct edits as features and versions documents as git-like microversions). STEP Tools has `preserve_eids` to keep entity ids on write. WebAssembly exception handling with exnref ships in Chrome 137, Firefox 131 and Safari 18.4.
- cadcore's C++ standard-library use: `<vector>` 59 files, `<string>` 50, `<map>` 18, `<functional>` 16, `<charconv>` 7; 55 `throw` in 13 files; threads in 1 file, SIMD intrinsics in 3. No clang or `wasm-ld` installed natively (Emscripten brings its own).
- The memory directory must not be written (user rule); keep decisions in `PLAN.md`.
