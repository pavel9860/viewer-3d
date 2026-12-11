# kernel

A browser-first B-rep kernel in Rust (native and WASM), its CPU renderer and a functional modelling layer. Separate from
the format decoders (`../cadcore`, `../catia`). Nothing here depends on third-party code.

```
brep/      the kernel (no dependencies)
             geom (vectors, `Surf`, analytic surfaces), nurbs (B-splines, extrusion, revolution), exact (adaptive exact predicates),
             ssi / ssi_analytic (surface-surface intersection: closed forms, else tracing), topo (chunked copy-on-write arena, typed ids,
             provenance, tolerances), trim (faces in UV), tri (UV triangulation), make (primitives, sweeps), classify (point in body),
             boolean/ (union, intersection, difference: contact solvers, face-pair events, weld, arrangement, pass, rules),
             blend (fillets), sew, check (topology + geometry validator), mesh (exact volume and area), tess, refine, simplify,
             mesh_attr, mesh_file (levels, normals, edges, colours), p21 + step + units + style + tessellated + report (STEP import: units,
             colours, AP242 triangles, unused-entity report), assembly, step_write + step_ent (STEP AP242/AP214 writer), convert + fit
             (exact forms and spline fits for the writers), roundtrip, cgm + cgm_mesh (CATIA CGM IR to B-rep), cgm_write + cgm_quad (B-rep to IR),
             par (the one thread pool, `par::WORKERS` = 4), fxhash (the one fast hasher), face_cache, xform
             bins: `brep` (check | bool | assembly | mesh | step-report | write | roundtrip | ir), `cgm` (CGM IR -> meshes)
kcore/     no_std shared math (PRNG, hash, own sin/sqrt, mesh workloads), simd (four f32/i32 lanes: SSE2, wasm simd128, arrays),
             raster (CPU renderer: exact 1/16-px coverage, 64x32 tiles over threads, deferred shading, B-rep edges depth-tested)
fk/        pure functional modelling layer: text language, op graph, memoised parallel evaluator, JSON report (fk/ARCHITECTURE.md)
testkit/   test support: load-aware speed budgets, seeded generators
wasm/      kcore exports for the browser (separate crate, nightly, real atomics: wasm/build.sh)
web/       browser pages: mesh.html (WebGL viewer, else the CPU renderer on 4 workers), render_test.html, bench.html, cpu_bench.html,
             index.html (WASM tests against native), serve.py (COOP/COEP)
tools/     export_parts.py (CATIA -> PLY via cadcli), cgm_corpus.py (CGM corpus run/sum/diff), cpu_bench.py, mesh_area_compare.py
bench/     cross-kernel benchmark cases (CASES.md) and reference harnesses
```

Examples (`cargo run --release --example NAME -p PACKAGE`), in brep: `body_hash` (hash of every imported body; `--bool` hashes the
boolean results: the check that a refactor changes no bit), `bench_bool`, `bench_tess`, `ssi_cases` (hand-made SSI cases, and
`stress [N]` against analytic truth), `pred_bench` (exact predicates against the exact fallback), `step_edges` (every edge of
CATIA STEP exports against the exact intersection of its two surfaces), `diag` (one subcommand per probe of a CGM IR or a STEP face);
in kcore: `raster_bench FILE.mesh` (per-phase renderer timing) and `arch_bench` (thread scaling, determinism reference for
web/index.html, transfer, hashing, naming, instancing; `arch_bench real DIR` packs parts for the browser test).

```bash
cargo build --release -j4
cargo test --release -j4
./target/release/brep check LIST.tsv          # import + validate STEP files listed in a local TSV (last column = path)
./target/release/brep bool FILE.stp 1         # A-B, A^B, AuB of the largest closed shell with a cylinder: validator + volume identities
./target/release/brep mesh LIST.tsv --out web/meshes     # meshes for mesh.html / render_test.html / bench.html
./target/release/cgm IR.cgmir --out DIR       # CATIA CGM exact B-rep (IR from `cadcli cgm PART IR`): DIR/NAME.mesh, JSON line with face failures
./target/release/examples/ssi_cases stress 60 # 600 random SSI trials
python3 -I tools/export_parts.py ...          # see the script; then wasm/build.sh && cp DATA/parts.* web/
BREP_DEBUG=sew,tess ./target/release/brep mesh FILE.stp   # diagnostics: 1/all or topics (check, bool, time, mesh, tess, sew, ...); BREP_FACE=ID prints one face's details
```

The corpus list (a TSV whose last column is a STEP path) is named by `BREP_STEP_LIST` or sits at `kernel/data/catia_steps.tsv` (git-ignored, local); the tests that use real files read it through `testkit::step_files()` and skip without it.

Verified on this tree (2026-12): the boolean results of 15 CATIA STEP files (A-B, A^B, AuB of the largest shell with a cylinder)
and the imports of the same files have the same hashes before and after the module split and the speed changes; `ssi_cases`
all hand-made cases pass; `step_edges` over 27,782 CATIA STEP edges: 0 misses; `pred_bench`: 0 wrong signs.

Resources: at most 4 workers (`brep::par::WORKERS`), 8 GB per process. Results do not depend on the worker count.
Builds: edition 2024, workspace lints in the root Cargo.toml, release profile `opt-level = 3` (thin lto and codegen-units=1 shrink the binaries by 14 to 20 percent, but no CPU-time gain was measurable above the 10 percent noise of a loaded machine, so the defaults stay).

## Open work
- CPU renderer: 60 fps at 3840x2160 on 4 threads (<= 16.6 ms per frame). Edges are always drawn in full; every edge has a
  bounding sphere (`raster::edge_bounds`) that rejects it before its points are transformed when it is off screen, behind
  the eye or under a pixel across (the chord rule draws one pixel for anything shorter). Measured (4 threads, 3840x2160, load average about 2,
  render + copy-out, before -> after, noise about 1 ms): 1.8k triangles (546 edge segments) 15.6 -> 17.3, 3.0k (3.5k) 16.8 -> 18.5,
  4.5k (4.9k) 21.4 -> 22.9, 5.4k (7.4k) 19.9 -> 21.1, 8.1k (5.0k) 17.7 -> 18.5, 23k (82k) 29.8 -> 30.9; repeated in reversed
  order the two are equal within the noise (the second run of a pair is slower by up to 1 ms), so meshes with few edge
  segments do not change. The gain is where segments are many: in one loaded window a 99k-triangle assembly with 898k
  segments binned its edges in 82 ms of one thread before and 22 ms after. Frames differ from the unrejected frame in 0 to 29
  pixels of 8.3M (sub-pixel edges). The 16.6 ms goal is not reached on these meshes either.
  What keeps the frame over 16.6 ms: the draw phase (triangles + shading + edge pixels), and for small meshes the
  full-screen background of 8.3M pixels (33 MB written, about 5 ms of one thread: memory bound).
  Speed pass (branch kernel/renderer-speed; frames byte-identical to before: `raster_bench` `HASHES=file` hashes the frames of 6
  views, flat and smooth, near and far, with edges, on 5 meshes plus a KINS scene, 0 of 6 differ everywhere): tiles with nothing binned
  are filled without the depth/id arrays, rows are shaded only between the pixels a triangle touched (no id scan over the
  background), four colours stored at once, edge spheres take the square root only where it decides, edge pixels compute the
  depth slope only when the biased depth fails, the highlight power skips its unused last squaring. One thread, CPU time,
  medians of 5 interleaved rounds before -> after, ms per frame (machine NOT quiet: load average 15 to 18 from other
  processes, so SMT and cache sharing inflate everything and these are indicative, not a measurement of the 4-thread frame):
  1.7k triangles draw 40.8 -> 38.7 (shade 20.0 -> 13.6), 15k triangles / 107k segments 74.8 -> 55.9 (bin 12.6 -> 10.1), 99k triangles /
  898k segments 103.5 -> 82.5 (bin 32.6 -> 24.9; edge binning 15.1 -> 8.4, shading 29.3 -> 16.5). The 4-thread frames (bin, draw, copy)
  varied 22 to 65 ms between identical runs under that load: no 4-thread claim is made, and the 16.6 ms goal for 99k triangles is
  not shown reached; it needs a quiet machine to measure. Remaining largest costs (profile of the 99k scene): triangle fill `small`
  about 20 percent of the frame (per-row span arithmetic, per-triangle f64 setup), edge pixels about 17, binning about 27, flat/smooth
  light4 about 9 (no cheaper rsqrt: user decision), the memory-bound background and copy-out.
  Instancing: `brep mesh --instanced` writes a KINS file (format: `brep/src/inst_file.rs`: every part once per detail level,
  per-instance rotation x uniform scale + translation, edges per part, tree, colours); instances outside the view are culled by
  their part's bounding sphere and instances of one part share its vertex cache (`kcore::instance`, `raster.js`
  `createInstRenderer`). Assembly with 43 instances of 19 parts: 86 MB baked, 12.7 MB instanced. Frames match the baked path
  except for a few pixels (largest channel difference 1: the baked file rounds placed positions to f32 and re-quantizes
  rotated normals); with flat shading they are identical. Times at 3840x2160 are about equal (load 7-11, noisy). Mirrored or
  non-similarity placements fall back to the baked file. `raster_bench` takes `DIST`, `EXPAND`, `NONC`, `LEVEL`, `DUMP`.
  Record and segment arrays grow on overflow (`OVER` bit in `Bins::need`/`sneed`; page, `raster_bench` and a test start them at one
  entry) instead of being sized for the worst case; identical frames; render_test on a KINS scene: 0 holes/spills, deterministic 1 vs 4 threads
  (its 3.3 ms budget check fails on this loaded machine); preview_test passes except 'middle click recentres' which fails the same on main with the test meshes used here.
  Not done: a cheaper reciprocal square root (changes pixels). Browser (headless Chrome,
  software canvas): render 6-10 ms but copy-out 4-7 ms + putImageData 4-6 ms; an opaque canvas (`alpha: false`, the default
  of `cpu_bench`; `setPresent(canvases, ctxOptions)`) measured on a quiet machine (headless Chrome, SwiftShader software canvas,
  3840x2160, 4 threads, 7 modes interleaved over 3 rounds, median ms): total frame, opaque vs
  alpha canvas: 5.4k triangles 21.7 vs 32.4, 16.6k 15.0 vs 23.8, 99k 34.3 vs 43.9. putImageData itself gains only 0.2 to 0.5 ms
  (3.0 vs 3.4, 3.0 vs 3.5, 2.7 vs 2.9); most of the gain shows up in the render phase (14.0 vs 20.1, 6.0 vs 10.8, 26.5 vs
  34.2), so the compositing of an alpha canvas competes with the render threads. `desynchronized` (opaque) equals opaque (20.6,
  14.9, 33.7 total); `ImageBitmapRenderingContext` is 2-7x slower in the put (20 ms); `VideoFrame` + drawImage is slower
  (put 9-16 ms). Stripes (one opaque canvas per thread, each thread puts its quarter, so no separate copy/put) are the fastest
  present: 18.6, 13.1, 33.5 total (1 to 3 ms under opaque, ranges do not overlap), at the price of four stacked canvases in
  the page; with alpha canvases 26.9, 21.4, 39.9. Copy-out stays 4.6 to 5.2 ms in the single-canvas modes. A GPU-composited
  canvas was not measured: headless Chrome gives WebGL on the Intel GPU with `--use-angle=gl-egl`, but the machine was busy
  again before the run (not verified that the 2D canvas is accelerated); a copy-free present is
  impossible without WebGL (ImageData cannot wrap shared wasm memory).
- Instancing leftovers: record buffers are sized for the worst case (no overflow growth); WebGL and the preview expand
  instances (no instanced WebGL); `render_test`/`preview_test` not run on KINS files; timings taken on a loaded machine.
- CATIA CGM to mesh: 0 failed faces, 0 open mesh edges on 1,561 parts (17 corrupt inputs excluded). Unproved, no corpus
  instance separates the readings (`cadcore/research/cgm/FINDINGS.md`, Status 2026-12-10, names the settling instance):
  the circle p-curve frame on a NURBS surface (knot start or box middle) and the kind 13 matrix order. `cgm --out` is
  dominated by the single-threaded simplification (17-26 s on the 292k-face part).
- Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM) need IR v3 (3D vertices and edge curves, faces without
  p-curves): waiting for the user's go (proposal in `cadcore/research/cgm/KERNEL_SPEC.md`).
- Booleans and fillets are verified on 15 STEP files with one cylinder tool; no corpus-wide run.
- Writers: kinds 13/14 are written as spline fits, not exact entities.
- STEP import: 18,313 validator violations judged to be file data, not proved per file.
- Tessellation: edges are sampled 10x finer than faces by default (`tess::Opts::edge_ratio` 0.1): 2-3x the triangles.
- Waiting for the user: faces that fail after triangulation still emit triangles; presenting the CPU frame through a
  WebGL texture is not approved; the user judges colours, edges (smooth edges drawn at half intensity), the preview UI, the detail levels and the
  meshes changed by the CGM rounds (`renders/cgm-faces`, `renders/cgm-edges`, `renders/cgm-leftovers`, git-ignored). Edge
  detail levels were rejected (2026-12-09).
- What decoding and encoding still need from the kernel: `DECODING_NEEDS.md`.
