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
  What keeps the frame over 16.6 ms: the draw phase (triangles + shading + edge pixels, about 75 ms of thread time for the
  99k assembly, shading about 30 percent), and for small meshes the full-screen shading and background of 8.3M pixels.
  Not done: instancing (the mesh file bakes every instance into one triangle column, so it needs a new part + transform
  format, writer and renderer changes together), a cheaper reciprocal square root (changes pixels). Browser (headless Chrome,
  software canvas): render 6-10 ms but copy-out 4-7 ms + putImageData 4-6 ms; an opaque canvas (`alpha: false`, the default
  of `cpu_bench`; `setPresent(canvases, ctxOptions)`) looked cheaper in putImageData in runs on a loaded machine, to be
  repeated on a quiet one; `desynchronized` and `ImageBitmapRenderingContext` did not help; a copy-free present is
  impossible without WebGL (ImageData cannot wrap shared wasm memory).
- Tessellation: edges are sampled 10x finer than faces by default (`tess::Opts::edge_ratio` 0.1): 2-3x the triangles.
- Waiting for the user: faces that fail after triangulation still emit triangles; presenting the CPU frame through a
  WebGL texture is not approved; the user judges colours, edges, the preview UI and the detail levels.
- What decoding and encoding still need from the kernel: `DECODING_NEEDS.md`.
