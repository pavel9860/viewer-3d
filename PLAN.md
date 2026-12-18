# Plan: browser CAD viewer (CATIA V5-like), ready for editing later

Status: 2026-12-18. This is the one plan. The per-folder READMEs describe how to build and run; open items live here only.

## 1. Scope

**Now:** a full CAD viewer that runs in the browser with no server: open every decoded format (CATIA V5, STEP, mesh
formats), show it at 60 fps at 3840x2160 on the CPU, and give a CATIA V5 user interface (P3 level: specification tree,
compass, render styles, selection, measuring, sections).

**Later (keep the seams, build nothing):** editing and saving. One common model; formats are converted to it and written
back from it (`§4`). The viewer already loads the three things editing needs: feature tree (read-only), exact geometry,
stored tessellation.

**Not now:** the functional kernel `fk` (kept, frozen), IR v3 formats (IGES, SAT, Parasolid, 3DM), CATPart writer, DWG.

## 2. Architecture decisions

| # | Decision | Why (fact) |
|---|---|---|
| D1 | Everything runs in the browser in WASM: cadcore (decoders), brep (STEP reader, CGM to B-rep, tessellation, picking and measuring), kcore (renderer). `serve.py` becomes a development tool only. | Today only kcore is in WASM (`kernel/wasm/src/lib.rs`); `cadcore/CMakeLists.txt:125` names `wasm/bindings.cpp`, which does not exist; the viewer converts through native `cadcli` / `brep` (`kernel/web/serve.py`). |
| D2 | One worker pool in the page: 4 workers on shared memory, used by all three modules. | Three pools today: `cadcore/src/core/parallel.cpp`, `brep/src/par.rs` (`std::thread`, not available in WASM), `raster.js` workers. |
| D3 | One scene model (cadcore `Scene`/`Node`: tree, placements, properties, warnings) for every format; brep's assembly output fills the same model. | Two models today: cadcore `Scene` and `brep/src/assembly.rs` tree JSON. |
| D4 | One display format, KINS v2, made in memory in the browser (and as an optional cache file). `.mesh` is dropped. | `.mesh` is KINS with one instance; written twice (C++ `cadcli.cpp:271`, Rust `mesh_file.rs`). KINS: 34 B per triangle + 12 B per vertex, uncompressed, no chunk table; the renderer widens it to `Float64Array` (`raster.js:240, 420`). |
| D5 | Display source per part: stored tessellation when the file has one (fast); exact B-rep (CGM IR or STEP through brep) when it does not, and on demand for face/edge picking and measuring. | CATIA parts carry both; 1,561 corpus parts mesh from CGM with 0 failed faces; the viewer path today ignores the exact path. |
| D6 | Stable ids from the file on every displayed face and edge (CGM id, STEP `#id`), kept through tessellation, picking and the tree. | The seam for editing (§4) and for measuring; the face id column exists, the source id is not carried to the page. |
| D7 | Both renderers stay for now (user decision 2026-12-12): WebGL (`gl.js`) drives the UI; the CPU renderer keeps its goal (60 fps at 3840x2160). Every display feature is specified once (look constants in `look.js`, frame-hash tests) and implemented in both. | WebGL measured 2026-12-12 (headless Chrome, Intel UHD 630, 3840x2073, load 5.8, meshes without edges): GPU 3.7 ms (7.9k triangles), 10.7 ms (66k), 10.7 ms (223k); the page frame 28-45 ms, cause not found (T3.0). The CPU renderer holds 4 workers that decoding and meshing also need. |
| D8 | Crate split: `brep` = geometry, topology, operations, tessellation; `step` (p21, step*, units, style, tessellated, report, step_write, step_ent); `cgmir` (cgm*, roundtrip); `meshio` (KINS); `kcore` math used by brep. | 6.5k of brep's 15.3k lines are file I/O; brep calls platform `sin`/`cos` 42 times each while kcore has its own math for bit-identical native/WASM results. |
| D9 | `fk` frozen: stays in the workspace, its tests keep running, no new work. | User decision 2026-12-11 (future LLM integration). |
| D10 | Determinism: a frame and a decode give the same bits on 1 and 4 workers and native vs WASM; checked by hashes in tests. | Exists for the renderer (`raster_bench HASHES`) and cadcore threads 1 vs 6; not for brep in WASM. |
| D11 | Standard libraries are allowed freely: the C and C++ standard libraries (glibc, libstdc++, libc++ and Emscripten's runtime), Rust `core`/`alloc`/`std`, and the browser's built-in APIs. No other third-party code is compiled or linked. | User decision 2026-12-12. |

## 3. Current state (measured, 2026-12-11/12)

| Part | State |
|---|---|
| Decoders (cadcore, C++, 27k lines) | 12 mesh formats + CATPart/CATProduct/CGR/3DXML decode; encoders round-trip the corpus with 0 failures; CATIA OSMX feature-tree containers decode and rebuild byte-exact (407/407 CATPrtCont). 10x speed goal not met (CATPart/CATProduct 1.5-2.5x, PLY 3.5-6x after the 2026-12-11 round; most others about 1x). |
| Exact CATIA geometry | 1,561 parts: 0 failed faces, 0 open mesh edges. Two readings unproved (circle p-curve frame on NURBS, kind 13 matrix order). |
| B-rep kernel (Rust, no dependencies) | STEP reader (parallel), validator, SSI, booleans, fillets, tessellation, STEP writer; native only. |
| Renderer (CPU) | Quiet machine, native, 4 threads, 3840x2160: 7k triangles 6.2 ms, 99k + 898k edge segments 17.8 ms (goal 16.6), 208k 28.5 ms, 1.39M 36.4 ms. Browser 4-thread timing on a quiet machine not done. |
| UI (`preview.js`) | CATIA-like menus, spec tree, compass, triad, render styles, hide/show, tree selection, PNG. No 3D picking, no measuring, no sections, no properties. |
| Tests | Rust 371 tests, 35 s (2026-12-16: 387, 0 failing; CI runs on PR #2). cadcore fast labels pass (about 35 s). Failing: `step_p21` corpus test (stale local list, `unwrap` instead of skip), cadcore `corpus` (15 CATParts overwritten 2026-12-09, need the user's backup), `preview_test` "middle click recentres". No CI. |
| Repository | 8 branches, 4 worktrees; 7 branches left unmerged (superseded or WIP). |

## 4. Seam for editing (design only; nothing is built now)

All formats convert to one common model; no operation is written per format. Industry practice is the same: imports are
translated to the system's own model and arrive without history; foreign geometry is edited by direct operations that the
system records as its own features.

| Layer | Content | Now |
|---|---|---|
| Document | immutable snapshots, a change = a new version | brep `Body` copy-on-write arenas exist |
| History | own features (sketch, pad, boolean, fillet, direct edits) | not built |
| Results | exact bodies and mesh bodies side by side | exact only |
| Attributes | names, colours, layers, PMI per body/face/edge; stable ids | colours; D6 |
| Assembly | D3 | |
| Source link | per entity: format, source ids, undecoded bytes, so unchanged entities are written back byte-for-byte | OSMX and CGM codecs round-trip; not linked to entities |

What the viewer must keep for this: D3, D5, D6, and the CATIA feature tree read (T6.3).

## 5. Tasks

Each task: what, then **done when**. Phases run in order; tasks inside a phase are independent unless noted.

### Phase 0: clean-up and guardrails
- T0.1 Delete unmerged superseded branches and the 4 worktrees after checking each holds nothing unmerged and needed
  (`kernel/tess-fix`, `cadcore/cgm-faces`, `wip/*`). **Done when** `git branch` lists main and live work only.
  Status 2026-12-18: done. Only `main` remains; no worktrees.
- T0.2 Root: delete `gmon.out`; add `Testing/` to `.gitignore` (ctest writes it at the root). **Done when** `git status` is clean after a test run.
  Status 2026-12-18: done (`.gitignore` already had `Testing/` and `gmon.out`).
- T0.3 Docs: `FORMAT_COVERAGE.md` (dated 2026-11-22: says STEP not started, CATPart B-rep gap) regenerated from
  `SAMPLES.md` data and the current decoders; `kernel/README.md` "Open work" (measurement log) reduced to a pointer here;
  `fk/ARCHITECTURE.md` stale reference `boolean.rs:718`. **Done when** no doc contradicts the code.
  Status 2026-12-18: done (41c9f75): `fk/ARCHITECTURE.md` and `FORMAT_COVERAGE.md` references match the code.
- T0.4 Retire `catia/` (Python tessellation decoder, superseded by cadcore): move what is still research into
  `cadcore/research/`, delete the rest. **Done when** nothing imports it and its unit tests are ported or dropped.
  Status 2026-12-18: done (47cbc05; notes f9d0e44): `catia/` lives in `cadcore/research/catv5_py`, nothing imports it.
- T0.5 Fix the failing tests: `step_p21` skips missing files; the local STEP list rebuilt; `roundtrip_corpus_full` within
  8 GB (stream the 30 MB DXF case) and the 6 "unreferenced-polylines" DXFs; `preview_test` middle click. **Done when** all
  suites pass except the 15 overwritten CATParts (U5).
  Status 2026-12-18: done. Rasterizer usize underflow (dddc71d); `step_p21` skips missing files; `roundtrip_corpus_full` within memory (earlier a446763, a137f1f); 6 XCLIP DXFs: unreachable block nodes dropped (cf88efd); `preview_test` middle click not reproducible.
- T0.6 CI (GitHub Actions, no samples): `cargo test --workspace`, `ctest -L fast`, clippy, rustfmt, clang-format check,
  `private_guard`, WASM builds. **Done when** a pull request shows green checks in under 10 minutes.
  Status 2026-12-18: done. All 5 jobs green on push and PR (rust with clippy `-D warnings`, cadcore with a sample-free build, wasm and cadcore-wasm with identity tests and size budgets, python), about 3 min. rustfmt and clang-format are not steps (rustfmt would reformat ~3000 places: decision open).

### Phase 1: everything in the browser (D1, D2)
- T1.1 cadcore WASM: write `cadcore/wasm/bindings.cpp` (decode bytes -> Scene in shared memory, no copies; linked files
  through a resolver callback). Toolchain: Emscripten (user decision 2026-12-12; no rewrite). **Done when** every corpus file decodes in WASM with output equal to
  native (scene hash) and warnings equal.
- T1.2 brep WASM: `par.rs` backend on the page's workers (shared memory, atomics, as `kernel/wasm/build.sh` does for kcore).
  **Done when** STEP import and CGM-to-mesh run in the page and body hashes (`examples/body_hash`) equal native.
- T1.3 brep uses kcore math (D8, D10). **Done when** native and WASM give identical body and mesh hashes on the STEP and
  CGM corpus, and the speed check (T7.4) shows no loss.
- T1.4 One worker pool for all modules (D2): a scheduler in JS that owns 4 workers; decode, mesh and render jobs share it.
  **Done when** a CATProduct opens with decode, meshing and first frame overlapping, and at most 4 threads exist.
- T1.5 File access: drag and drop, `<input>` files and folders, File System Access API for folders (CATProduct links);
  no upload anywhere. **Done when** a CATProduct opened from a folder resolves its parts locally.
- T1.6 `serve.py` reduced to static serving with COOP/COEP (development). **Done when** the viewer works from any static host.

### Phase 2: data path and display format (D3, D4, D5, D6)
- T2.1 Crate split (D8) with no behaviour change. **Done when** every body hash and frame hash is unchanged.
- T2.2 One scene model (D3): brep assembly output written into the cadcore-shaped scene (shared layout, both languages read
  it). **Done when** STEP and CATProduct trees come through one code path to the page.
- T2.3 KINS v2 (D4): positions quantized per part box, normals per vertex where smooth (octahedral), meshopt-coded indices
  (own codec in cadcore), chunk table per part and level, edges and face ids per part, stable source ids (D6). Measure size
  and decode time against KINS v1 on the corpus before switching. **Done when** v2 is smaller and decodes faster on the
  corpus, frames equal v1 within the declared quantization, and `.mesh` readers and writers are removed (both languages).
  Status (stage C): v2 is written by both languages (`.kin2`), read on demand per chunk; `.mesh` readers/writers removed; v2 is 0.32x of v1 in size, normals within 1.02 deg, positions within box diagonal/131070; open time is NOT faster than v1 (flat +10-60 %, first frame of KINS 1.0: 38 vs 8 ms), so the 'decodes faster' clause and the pixel-level frame comparison await the user (U3 constants provisional).
- T2.4 Renderer reads f32 (no `Float64Array` widening). **Done when** memory per triangle in the page drops and frame hashes
  are equal or the difference is declared and accepted.
- T2.5 Streaming: show the tree and coarse levels first, refine per chunk. **Done when** the first frame of the largest
  assembly appears before all parts are decoded.
- T2.6 Display source per part (D5): stored tessellation first; CGM/STEP exact path when absent; exact B-rep kept in the
  page for picking and measuring. **Done when** B-rep-only CATParts display in the viewer (today: warning only).
- T2.7 Tessellation density: `tess::Opts::edge_ratio` 0.1 gives 2-3x the triangles; choose by measured visual error (U3).
  Status: options only, defaults unchanged (U3 open). `brep::tess::Density {sag_rel, edge_ratio}` (defaults 1e-3 / 0.1; CGM parts use 1e-3 / 1.0 as `cgmir::view::DENSITY`); CLI `brep mesh C --edge-ratio R --quality`, `cgm --sag S --edge-ratio R --quality` print one JSON line of triangles, time, max and 99th-percentile deviation (fractions of the diagonal) and normal deviation; kbrep `set_density(sag_rel, edge_ratio)` and the pool jobs `view-step` / `view-decode` params `sagRel`, `edgeRatio` (absent: the defaults). The measured table is in the T2.7 report, not here.

### Phase 3: renderer at 60 fps 3840x2160 (D7)
- T3.0 WebGL page frame: find where the 25 ms outside the GPU go (measured with `fps.html`, since removed (T7.6): `preview.html?url=...&bench=1` takes the same figures: GPU 3.7-10.7 ms, frame 28-45 ms); test the Nvidia GPU and meshes with edges; quiet machine. **Done when** the WebGL page holds <= 16.6 ms on every corpus scene, or the remaining cost is named and measured.
- T3.0b Instanced WebGL draws for KINS (today WebGL expands instances).
  Status: `gl.js` draws an instanced file from one geometry per part and level (`drawElementsInstanced`, per-placement matrix and first face id as instanced attributes, face colours from a palette texture, hide/select by regrouping the placements), nothing is expanded for drawing; `gl_instanced_test.html` compares it with the expanded path (`?expand=1`, kept for that test) pixel by pixel.
- T3.1 Quiet-machine browser benchmark (4 workers, `cpu_bench`), the reference for every later change. **Done when** a
  table per corpus scene exists with run-to-run spread below 5 %.
- T3.2 Binning (about 27 % of the 99k frame): bin clusters, not triangles. T3.3 Triangle setup (`small`, f64 per-triangle
  setup) in f32 where exact coverage allows. T3.4 Edge pixels (about 17 %). T3.5 Background and copy-out (memory bound):
  clear only tiles touched last frame; present as stripes (fastest measured: 1-3 ms under one opaque canvas) per U4.
  Status 2026-12-14: T3.4 nothing kept (no single waste, any gain under the spread); T3.5 per-tile background flags kept (1.6-2.9 ms per frame, see MEASUREMENTS.md), stripe present fixed (workers wait asynchronously, any frame size) but not the default: slower on large scenes, decision with the user.
  **Done when** 99k + edges <= 16.6 ms in the browser, frame hashes unchanged (or the pixel change approved).
- T3.6 Large scenes (1.39M, 208k): per-instance level of detail by screen size, occlusion by the previous frame's depth.
  **Done when** every corpus scene stays <= 16.6 ms while navigating, full detail on release.
- T3.7 Picking from the renderer's id buffer (`KEEP_DEPTH` frame has triangle ids): instance, face, edge, vertex under the
  cursor in under 1 ms.
  Status 2026-12-15: done as an API (`kernel/web/pick.js`, `renderer.pick(frame, cam, x, y)`): instance, face, file triangle, point, nearest vertex, nearest B-rep edge of the picked face (exact file edge index) within a radius; 1-50 us per pick. The id buffer holds triangle ids only (edges are drawn into the colour), so edge and vertex come from the picked triangle's record data. Not wired into the WebGL UI (it needs the CPU renderer's frame; `preview.js` draws with `gl.js`). Tests: `web/pick_test.mjs` (Node, synthetic), `web/pick_test.html` (renderer).

### Phase 4: CATIA V5-like UI (P3)
Each item: matches CATIA V5 behaviour; screenshots reviewed by the user (U6) once per group.
- T4.1 Shell: menu bar (Start, File, Edit, View, Insert, Tools, Window, Help), toolbars docked right and bottom, status
  bar with prompts, workbench name, keyboard shortcuts.
  Status 2026-12-16: done. Menu bar Start/File/Edit/View/Insert/Tools/Window/Help: every item works or is shown disabled (`preview_test` clicks every item with and without a file and checks a state change or the disabled look; two crashes on an empty page fixed: Esc and the Edit menu with no file). Toolbars: bottom (navigation, views, render mode) and right (section, hide/show, swap, selection filter and trap, drop-downs open to the left). Status bar: prompt of the active command (pan, rotate, zoom area, normal view, traps, section pick/move) in `#cmd`, message, statistics, workbench name `Viewer`. Help > Shortcuts (key `?`) lists every key from one table (`SHORTCUTS`); new Ctrl+A select all. Long menus scroll. Limits: one workbench only (Start lists the others disabled); Window has no multi-document functions; Insert is disabled (viewer).
- T4.2 Specification tree: product / part / body / geometrical set nodes, expand/collapse, tree zoom and pan, sync with
  3D selection both ways, show/hide, hidden-space swap, properties (name, file, release, warnings).
  Status 2026-12-16: done. Row icons by kind: product, part, body, geometrical set (own line icons; the kind comes from the node's `kind`/`type` property when a writer gives one, else the root and branches are products, leaves parts, a lone mesh a body; no writer emits body or geometrical set yet, T6.3). Expand/collapse by caret or double click, View > Specification tree: Expand first/second/all levels, Collapse tree, tree menu Expand all below / Collapse below. Tree zoom: Ctrl + wheel or View menu (50-300 %), pan: middle-button drag or scroll. Show/hide, View > Hide/Show and Swap visible space (picture changes, show restores the exact bytes). Edit > Properties (and tree menu) on a node: name, type, path, file, release/format, instances, triangles, visibility, file properties, warnings, plus colour and transparency.
- T4.3 Navigation: CATIA mouse (exists, `nav.js`), compass (drag to rotate, snap to planes), axis triad, standard views,
  normal view on a picked face, fit all, zoom area, animated view changes.
  Status 2026-12-16: done. `nav.js` gains `viewAlong`, `nearAxis`, `rotateAbout`, `zoomRect`, `slerpR`, `lerpView`, `ease`. Compass (`preview.js`): click an axis tip = view along it, click one of the three plane squares = view normal to that plane (from the side the camera is on), drag a tip = turn about that world axis, drag elsewhere on it = free turn, a drag ending within 5 degrees of an axis snaps to that view. Standard views (iso, front, back, top, bottom, left, right): View menu, keys 1-7, toolbar Isometric button and Quick View list. Normal View (N, toolbar) on a picked face uses the picked triangle's normal; Zoom Area (Z, View menu, toolbar): one-shot, drag a rectangle with the left button, Esc cancels. View changes (standard views, fit all, normal view, zoom area, compass, zoom to selection) are animated: 300 ms, smoothstep, quaternion slerp, any mouse or wheel input ends it, View > Animate view changes (or `?anim=0`) turns it off; a hidden page gets no animation frames, so a timer finishes it at the target. Checks: `nav_test.html` (end cameras, viewAlong, nearAxis, rotateAbout, zoomRect, lerp), `preview_test.html` (standard views exact, menus and toolbar, fit all contains the scene box, zoom area frames the rectangle, normal view along the face normal, compass tips/planes/drag/snap, animation ends exactly at the target and lasts about 300 ms, can be switched off). Limits: normal view uses the triangle's normal (flat shading normal), not the B-rep surface normal at a curved point; a selected face cannot yet be the normal-view target (pick under the cursor only); the compass cannot be moved or attached to a part axis system; the standard views use the world axes (z up), not a part's own axis system.
- T4.4 Render styles (exist) plus transparency, per-instance colour override, material colours from the file.
  Status 2026-12-16: done. Render styles unchanged (picture byte for byte the same with nothing set). `gl.js`: per-instance colour override and opacity (`style` option of `drawView`: r, g, b (r < 0: none), opacity per tree instance; per placement in the instance buffer), the file's face colours (`COLR`, read by `kins2.readColors`; r | g << 8 | b << 16 | alpha << 24, alpha 0: none; a texture for instanced scenes, a vertex attribute for single-part files; alpha of the file colour is the face's opacity). Order of strength: instance override, file colour, hue (Faces) or part colour. Transparency: opaque pass first (translucent fragments discarded, edges always opaque so they stay correct behind and in front of translucent faces), then the translucent placements sorted back to front by their box centre, depth tested not written, alpha blended, a closed shell's back faces first. `preview.js`: Edit > Properties... (Alt+Enter; colour, transparency; OK, Reset), Edit > Reset colour and transparency, tree context menu Properties / Reset, View > Colours from the file; `setLook`, `resetLook` on `__app`. The id pass draws translucent instances like opaque ones, so hover, click, box selection and the selection colour work on them. Checks in `preview_test.html` (override colour in pixels, other instances unchanged, reset restores the original bytes, dialog, translucent instance shows what is behind it and keeps its edges, two translucent instances, hover/click/highlight on a translucent instance, file colours used / switched off / overridden / translucent; a COLR section is added to the test meshes in the page). Limits: order is per placement (not per triangle): two interleaved or intersecting translucent instances, or one non-convex translucent shell seen from inside, blend in the wrong order in places; edges of a translucent instance are drawn opaque (CATIA dims them); a translucent instance still hides what is behind it from hover and click; the CPU renderer (`raster.js`, used by tests and benchmarks) ignores override, opacity and file colours; the override is not saved with saved views or in the file; no test mesh in the repository carries `COLR`, the tests add one.
- T4.5 Selection: pre-highlight on hover, click, Ctrl/Shift, box and trap selection, selection filter (instance, face,
  edge, vertex), "Clear selection".
  Status 2026-12-16: done. `kernel/web/selection.js` + a WebGL id pass in `gl.js` (`drawIds`: global face id into an R32UI target, same vertices, matrices, culling and depth as the picture; read per pixel through a pixel-pack buffer and fence, so hover never waits for the GPU; rectangles read in bands). Hover pre-highlight (instance: the owner's faces; face: the face by a range/texture test in the shader; edge, vertex: overlay canvas), click, Ctrl toggles, Shift adds, box (Shift + drag, or plain left drag when "left drag rotates" is off) and trap selection (Edit > Selection trap or toolbar: rectangle, polygon with double click or Enter, freehand), filter instance/face/edge/vertex (Edit menu, toolbar), Esc / Edit > Clear selection clears all kinds. Tree sync both ways (3D selection marks and reveals the row; a selected face/edge/vertex marks its owner row lighter; row click, Ctrl toggles, Shift adds). Edges and vertices come from pick.js (the file's edge table; `pickFace`, `faceTriangleAt`, `placement` added there: WebGL 2 has no primitive id, so the triangle is found inside the face). Picture unchanged with nothing selected (checked byte for byte). Checks in `preview_test.html` (id pass vs CPU pick, hover, click/Ctrl/Shift, box, polygon, filters, clear, tree). Limits: box/trap select what is visible in the shape (intersecting, not "inside only"); edge/vertex hover needs the pointer within 6 px of an edge of the face under it; vertices are B-rep edge ends (mesh corners only for parts without edges); selected edges and vertices are overlay lines drawn over everything; face/edge/vertex selections are not hidden by Hide; hover is off while the full mesh loads (click falls back to the old ray pick); a hidden browser pane gets no animation frames, so the tests drive the hover step directly.
- T4.6 Measure: Measure Between and Measure Item (distance, angle, radius, diameter, length, area, volume, centre of
  gravity, bounding box): exact on B-rep (in-page brep), else on the mesh with the error shown.
- T4.7 Sections: clipping plane by compass or picked face, capped sections, section curves.
  Status 2026-12-16: done (WebGL page). Plane in the page's unit sphere (`S.section`: n, d; the side n points to is cut away): standard plane through the model's middle (panel XY/XZ/YZ, Tools > Sectioning, toolbar drop-down, Alt + click on a compass plane square), on a picked face (through the picked point, face normal; the plane starts on the face, move it inward), moved by the offset field (file units), +/- steps or Move (mouse drag along the normal), flipped, switched off. `gl.js`: the CLIP variants of the programs discard beyond the plane in camera space (edges too; compiled only when a section is on, so the picture without a section runs the unchanged shaders and is byte for byte the same); caps by stencil (clipped triangles counted back up / front down, then a quad on the plane where nonzero, depth tested, colour per placement: override, file colour, hue or part colour, lit; one shared pass above 1500 placements near the plane); section curves cut on the CPU from the drawn level's triangles (budget 6M triangles per recompute, `sectionInfo().incomplete`), cached per plane, level and layout. The id pass is cut the same way and caps write id 0 (not pickable), so hover and click ignore what is cut away; the CPU pick (normal view, recentre, face pick) skips triangles whose middle is beyond the plane. Limits: caps only for closed parts (open shells: curves only; the assembly sample has none closed), translucent instances get no cap, caps are not highlighted, edge and vertex filters may still find the clipped part of an edge of a visible face, a section forces level 0 (full mesh) while moving.
- T4.8 Notes and warnings panel (every decoder loss shown, never silent), file info, timings.
  Status 2026-12-16: done. Panel in `preview.html`/`preview.js` (View: File > Notes and file information, key I; opens by itself when there are warnings): file and node warnings (`Node.warnings`, validated by `scene.js`, listed with the node path), file info (format, unit, size, triangle/instance/part/node/edge counts), timings (read, decode, parse, first frame, all detail loaded). Checks in `preview_test.html`. Limit: no decoder writes per-node warnings yet.
- T4.9 Capture: PNG at any resolution, saved views (camera bookmarks).
  Status 2026-12-16: done. `gl.js capture()` draws offscreen into a 4x multisampled renderbuffer in tiles (GPU limit, max 4096), File > Save picture...; saved views (camera and render style) per file name in localStorage (View > Saved Views...). Checks in `preview_test.html` (size, PNG, tiled = single pass, restore = same camera). Limits: the picture has no compass/triad; a picture narrower than the window keeps the window's width; views are not shared across file names.
- T4.10 Feature tree read-only (needs T6.3): CATIA features listed under each part as CATIA shows them.

### Phase 5: formats for the viewer
- T5.1 Every format in `SAMPLES.md` that decodes in cadcore opens in the viewer with tree, colours, warnings. **Done when**
  a corpus run in headless Chrome opens every file with 0 failures and warnings equal to native.
- T5.2 CGR links from CATProducts (`_Shapes`) resolved. T5.3 glTF normals and UVs carried into the scene.
  Status 2026-12-18: T5.2 done (e7135bd): `_Shapes` link indices matched in order to the CGRs saved in the same session (root storage id counter); unmatched links warned; confirmed on one product only, fragile. T5.3 done (1bc2c20): glTF TEXCOORD_0 and Draco NORMAL/TEXCOORD_0 read; UVs kept in the Scene only (no place in KINS2); `view_mesh` writes file normals for every format (byte-identical to the Rust writer).
- T5.4 CATDrawing (16 samples, not started): only if the user wants 2D (U7).

### Phase 6: preparation for editing (no editing)
- T6.1 Source ids end to end (D6): from file to tree, picking and measuring.
- T6.2 Exact model kept per part in the page (copy-on-write `Body`), addressed by source ids.
- T6.3 CATIA feature tree semantics: OSMX objects to feature records (type, name, parameters, parent/child), from the
  Python semantic layer (`cadcore/research/cgm/doc/`) into C++. **Done when** the tree of every corpus part lists the same
  features as CATIA (ground truth: user's CATIA screenshots, U6).
  Status 2026-12-16: first stage done (read-only records). `cadcore/src/formats/catia/features.cpp` turns the OSMX `CATPrtCont` of a part into `Scene::part_features` (type = class, name, parameters with values and units, `_FtrList` parent/child, other links, extension entries); an undecodable container is read as an outline with `unknown <kind>` records, `complete: false`. Written as the optional `features` field of the part's node in the tree JSON (layout in `kernel/KINS2.md`). `cadcore/tools/feature_compare.py` against the Python layer: 370 of 370 parts it decodes identical (records and parameters). Not read: 255 of 745 corpus parts without an OSMX CATPrtCont (SPEC/OSMN/OSMB, no container), 120 outlines only. Open: CATIA's own tree (U6 screenshots), which objects CATIA hides, features of products' parts, WASM bindings of `features`.
- T6.4 CATIA shown-body rule (CATSeeBodyCont) used for which body is displayed.
  Status 2026-12-18: T6.4 done (24bff7b): bodies in CATSeeBodyCont lists 0-2, solids and sheets, never reference planes; 489 of 494 mixed CATParts match the stored mesh area within 5 %. Follow-ups 4556cca: crossing splits capped at 4 levels (a part looped forever, now 24 s); 3 CGM compact record forms accepted (2 parts had skipped faces).

### Phase 7: tests and code quality
- T7.1 Test layout: unit tests next to the code; corpus tests labelled and skipped (never panicking) without samples;
  browser tests in one headless-Chrome runner (`preview_test`, `render_test`, `nav_test`, `index.html` merged into one
  harness with a JSON result). Default run under 2 minutes (`ctest -L fast`, `cargo test`, browser smoke).
- T7.2 Identity tests: native vs WASM hashes (decode, body, mesh, frame); 1 vs 4 workers; KINS v1 vs v2 frames.
  Status 2026-12-18: done (3a52bfe): `kernel/cli/tests/identity.rs` (synthetic bodies incl. torus, 1 vs 4 workers, raster chunks), `kernel/wasm*/identity.mjs`, `cadcore/tools/identity_vectors.sh` + `cadcore/wasm/identity.mjs` (90 generated parts, 181 checks); run in CI. Not covered: the page worker pool; KINS v1 vs v2 (v1 removed).
- T7.3 UI tests: every menu command, tree sync, selection, measure values against exact answers on generated parts
  (`cadcore/testgen`), sections.
- T7.4 Speed checks in CI: per-phase budgets (decode per MB, mesh per face, frame per scene) with the load-aware budgets of
  `testkit`; a change that is slower fails. Baselines re-measured on a quiet host only.
- T7.5 Smell checks: extend `cadcore/tests/tools/dup_detect.py` to Rust and JS; line width 120 enforced (773 Rust lines over 160 today);
  clippy `-D warnings`; clang-tidy; no new dependencies (Cargo.lock / CMake checked).
  Status 2026-12-18: Rust part done (1670ded): clippy clean under `-D warnings` (~204 sites; scoped allows with reasons where a fix changes NaN handling or hot loops). JS dup detection and the 120-column limit not done.
- T7.6 Unnecessary machinery: remove or merge, each with a measured reason:
  - 11 pages in `kernel/web` -> one app page + one test harness (+ `cpu_bench`).
    Status 2026-12-16, web part: 6 pages removed (`mesh.html`, `view.html`, `shot.html`, `lod_compare.html`, `bench.html`, `fps.html`: the old orbit viewers and their benchmarks, superseded by `preview.html` with `?bench=1` and by `cpu_bench.html`; 18 `.html` pages -> 12, 325 lines) and the code only they used: `gl.js` `draw` (orbit-angle entry), `raster.js` `meshFromColumns` and `heapBytes`, `kins2.js` `decodeFile` and `setDecoder`, six unused icons and `icons.names`, two unused test variables. Kept on purpose: the test pages (merging them into one harness is not done: each runs alone in under a minute, one page fails loud on its own), `cpu_bench.html`, `index.html` (WASM tests, `arch_bench`), `?expand=1` and the stripe present (U9, U4), exports used only by tests (`createLodRenderer`, `DIRS`, `readColumns`, ...). `kernel/fk` (`fk mesh`, ARCHITECTURE.md) still names `web/view.html` and `.mesh` output: stale, not a web file.
  - two `.mesh` writers -> none (T2.3); two CGMIR codecs (C++ and Rust) -> keep, cross-checked by one shared test vector set.
  - `brep::fxhash` vs `kcore` hash -> one (done 1670ded: `kcore::fxhash`, one mixing function, hashes unchanged; `BREP_DEBUG`/`BREP_FACE` off in WASM).
  - three thread pools -> one per language, one in the page (D2).
  - two renderers kept (D7): one look specification, one picking interface, frame comparison between them in the browser tests.
  - environment-variable debug switches (`BREP_DEBUG`, `BREP_FACE`) -> keep, but not in WASM builds.
- T7.7 WASM size budget per module, checked in CI.
  Status 2026-12-18: done (5eb4930): `tools/wasm_budgets.tsv` (recorded +10 %), `tools/check_wasm_size.py`, CI after the builds. `cadcore.wasm` is at 98 % of its budget after T6.3.

## 6. Decisions waiting for the user
- U3 Visual error allowed for tessellation (edge density, T2.7) and quantization (T2.3). **Closed (user, 2026-12-13): keep the current settings for both (tessellation sag 1e-3 with edge_ratio 0.1 for STEP and 1.0 for CGM parts; quantization 16/12 bits).**
  Quantization decided 2026-12-13: keep 16-bit positions, 12-bit normals, 1 deg split (provisional, named constants in KINS2). Tessellation still open: T2.7 measured, proposal sag_rel 1e-3 with edge_ratio 0.3.
- U4 Present by stripes (four canvases) as the default; cheaper reciprocal square root (changes pixels); WebGL texture present (not approved so far).
- U5 Restore the 15 overwritten CATParts from backup.
- U6 Visual reviews: UI groups (Phase 4), CATIA feature trees (T6.3), smooth-edge intensity, renders in `renders/` (cgm-faces, cgm-edges, cgm-leftovers).
- U7 2D drawings (CATDrawing, DXF view) in scope or not.
- U8 CATPart encoder: CATIA test files waiting in `renders/catpart-test/` (open? names shown? solid red?), template in code vs copied sample. Paused while the viewer is the scope.
- U9 Keep or remove `?expand=1` in `gl.js` (~10 lines, reference path for `gl_instanced_test`); stripe present as default or not (faster on small scenes, slower on large).
- U10 T3.6 changes output (LOD, occlusion): approve the pixel difference before it starts.

## 7. Working rules and baseline (from the hand-off of 2026-12-15)

Open beyond the task list (2026-12-18): T6.3 decode cost: `cadcli scenehash` over 1579 files 3 s -> 14 s since features are decoded for every CATPart (not profiled; viewer load likely slower too); T4.10 needs a CATIA hide filter and the U6 screenshots; features not read for SPEC/OSMN/OSMB parts (255) or parts reached through CATProducts; CGM crossing-split depth cap is a guard (chain order inconsistent between segments); 3 CGM record forms accepted without known meaning; `gl_instanced_test` allows 12 pixels per frame (depth ties, f32 vs f64 placement); one folded flat STEP sheet still has open edges; 2 CATParts: one too large, two agree only at finer sag.
Earlier notes: T0.5 `preview_test` middle click not reproducible (2026-12-16: 4/4 pass in the in-app browser; headless Chrome never loads the part, so it cannot run preview_test); T3.7 pick is wired into the WebGL UI by T4.5 (id pass) but returns file face/edge indices, not D6 source ids; STEP tessellation fixed in 0e2fdb4 (wrapping loops, sphere poles, spline end gaps; 23 of 118 meshes improved); remaining: two closed non-periodic B-spline surfaces, one torus, one input with open edges/flipped corners, one hitting the triangle budget (in progress); 2 of 35 mixed CATParts disagree between stored mesh and B-rep area; T3.0 Done-when needs a headed run on a quiet host (Nvidia driver broken here); T2.3 "decodes faster" unmet.

Baseline failures (not regressions): `cargo test` none (2026-12-18: 403 passed); `ctest` `corpus` (15 overwritten CATParts, U5) and `perf` (timing under load); `render_test` time budgets on a loaded host. Node tests (`files_test`, `pool_test`, `scene_test`, `pick_test`) use git-ignored fixtures in `kernel/web/fixtures/` and `kernel/web/meshes/`. CI green on `main` (2026-12-16).

Rules:
- Push to `main` is allowed (2026-12-16); no tags. Agents: max 16 GB RAM and 6 workers in total (`systemd-run --user --scope -p MemoryMax=...`), temp files only in their own scratch folder, deleted when done.
- Test server: `PORT=18431 python3 kernel/web/serve.py`, stop with `fuser -k 18431/tcp` (never `pkill -f`; port 8765 is another project). Browser tests: `preview_test.html`, `files_ui_test.html`, `present_test.html`, `gl_instanced_test.html`, `pick_test.html`.
- Emscripten 7.0.0 in `~/emsdk` (`source ~/emsdk/emsdk_env.sh`); rebuild the git-ignored WASM outputs (`web/k.wasm`, `kbrep.wasm`, `cadcore.wasm`, `cadcore.js`) after pulling.
- `tools/private_guard.py` (git hooks) refuses sample and file names in commits: use neutral names.
- Benchmarks only on a quiet host (`cpu_bench_runs.py` gating); a gain under the scene's spread is not a gain. Frame-hash check: `raster_bench` with `HASHES`.
- Never write the Claude memory directory; decisions go here.
- Not verified: files over the parity size limits (1 MB cadcore, 3 MB STEP, 600 KB CGM), real OS drag-and-drop and folder dialog, clippy/rustfmt/clang-format in CI.
