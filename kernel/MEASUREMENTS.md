# Measurement log and open work notes (moved from README.md, 2026-12-12)

Plan and current open items: ../PLAN.md. Kept here as the measurement record.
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
  Instancing: `brep mesh --instanced` writes a KINS v2 file (format: `KINS2.md`, `meshio/src/kins2.rs`: every part once per detail level,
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


## T3.1 CPU renderer reference benchmark (2026-12-14)

Reference for T3.2-T3.6. Host: Intel(R) Core(TM) i7-8850H CPU @ 2.60GHz, 12 logical cores, Google Chrome 159.0.8154.58 headless, kernel 7.3.0-15-generic, `powersave` governor. 4 render threads pinned to CPUs 2-9 (`taskset`), canvas 3840x2160 opaque, edges and faces on, 30 warm-up frames discarded then 600 measured per scene, 6 fresh browsers per scene (at most 4 scenes per browser: a browser holding all 15 renderers stalled). A run starts only with fewer than 1.5 busy cores over the last 5 s and a package temperature below 65 C, and is discarded if other programs used 1.5 cores or more during it. Recorded runs: busy cores before 0.42-0.71, other programs during 0.27-0.41 cores, package 58-60 C. The 1-minute load average is 9-11 in every recorded run, from the benchmark itself (4 workers plus the browser), so it is recorded but cannot be the gate; the instantaneous busy cores are.

Reproduce: `kernel/tools/cpu_bench_runs.py --runs 6 --out results.json` (phases: `--profile`; one scene: `--meshes NAME.kin2`). Scenes are named by triangle count (full mesh, drawn level). No 208k scene exists in the corpus.

Frame ms, median over 6 runs (min-max, spread = (max-min)/median). Total = render + copy-out + putImageData. Each run's statistic is the median of its 600 frames; "p25" uses the lower quartile of the frames, which noise only inflates.

| scene | total, median | total, p25 | render, median | copy-out | putImageData |
|---|---|---|---|---|---|
| 1,388,874 (level 1: 99,072) | 51.7 (49.7-52.1, 4.6 %) | 44.7 (41.8-45.5, 8.4 %) | 43.9 (41.4-44.3, 6.6 %) | 4.4 | 2.8 |
| 144,054 (level 2: 40,990) | 39.4 (38.5-40.5, 5.0 %) | 33.1 (32.6-33.8, 3.6 %) | 30.9 (29.6-31.4, 5.7 %) | 5.1 | 2.9 |
| 66,376 (level 1: 31,810) | 22.6 (22.0-22.8, 3.5 %) | 20.1 (19.6-20.4, 4.0 %) | 14.0 (13.4-14.2, 5.9 %) | 4.7 | 2.9 |
| 12,784 (level 1: 6,622) | 22.6 (22.3-23.4, 5.0 %) | 20.2 (20.0-20.6, 3.0 %) | 15.1 (15.0-15.7, 4.4 %) | 4.3 | 2.7 |
| 7,858 (level 2: 5,060) | 15.1 (14.8-15.2, 2.7 %) | 12.6 (12.5-12.8, 2.2 %) | 5.4 (5.3-5.6, 4.1 %) | 5.2 | 3.2 |
| 4,074 (level 2: 2,542) | 20.5 (20.0-20.8, 3.7 %) | 18.0 (17.6-18.3, 3.7 %) | 12.0 (11.7-12.2, 4.6 %) | 4.9 | 2.9 |
| 4,678 (level 2: 2,338) | 29.4 (27.7-30.4, 9.2 %) | 25.1 (23.8-25.5, 6.6 %) | 21.3 (19.8-21.8, 9.5 %) | 4.9 | 2.9 |
| 6,150 (level 1: 1,812) | 16.2 (15.9-16.8, 5.6 %) | 14.0 (13.8-14.6, 5.9 %) | 7.0 (6.5-7.3, 12.4 %) | 5.1 | 3.0 |
| 2,992 (level 2: 1,784) | 21.5 (21.0-22.6, 7.4 %) | 18.8 (18.5-19.4, 4.7 %) | 13.1 (12.8-13.4, 5.0 %) | 4.8 | 2.9 |
| 2,554 (level 1: 1,168) | 16.6 (16.3-16.8, 3.0 %) | 14.4 (14.1-14.5, 2.6 %) | 7.7 (7.4-7.8, 5.6 %) | 4.9 | 3.0 |
| 1,158 (level 2: 664) | 21.3 (21.2-22.6, 6.4 %) | 18.6 (18.2-19.8, 8.2 %) | 12.3 (12.1-13.5, 11.3 %) | 5.0 | 3.0 |
| 910 (level 2: 574) | 16.6 (16.4-16.8, 2.5 %) | 14.4 (14.1-14.8, 4.9 %) | 7.3 (7.2-7.4, 3.3 %) | 4.9 | 3.0 |
| 860 (level 1: 564) | 20.5 (20.4-21.6, 6.0 %) | 18.5 (18.0-19.2, 6.5 %) | 11.9 (11.5-12.2, 5.6 %) | 4.9 | 3.0 |
| 744 (level 1: 440) | 17.1 (16.8-17.8, 5.7 %) | 14.9 (14.7-15.3, 4.1 %) | 8.2 (7.8-8.4, 7.7 %) | 5.0 | 3.1 |
| 648 (level 1: 250) | 19.5 (19.0-19.7, 3.2 %) | 17.0 (16.6-17.2, 3.0 %) | 10.8 (10.3-11.0, 6.0 %) | 4.9 | 3.1 |

Spread: 7 of 15 scenes are below 5 % on the total median, the worst is 9.2 %; the criterion is NOT met everywhere. Causes found: (1) thread scheduling and the desktop's other processes (a camera recorder, compositor and a second browser run all the time; unpinned, spreads were 5-10 %, pinning to 8 CPUs gave 1-4 % in a short test); (2) thermal state: runs that started at 94-97 C package temperature were 20-50 % slower, which is why runs now wait below 65 C; (3) per-frame jitter of 11-44 ms around a 19 ms median (a slow frame about every fourth) with frequency scaling under `powersave`, so a 600-frame median still moves 2-3 % between browsers; (4) first-frame warm-up is removed by the 30 discarded frames. Over four earlier cool runs (not in the table) the spread was at most 5.3 %; a machine with a fixed-frequency governor and no desktop would likely reach the target, which was not possible here. Compare a change against the spread of its scene, not against 5 %.

Single-thread phase profile (ms, median of 5 runs, 100 frames; the edges figure is full draw minus draw without edges, so it is the noisiest, 1-36 % spread):

| scene | bin | triangle setup | shade | edges |
|---|---|---|---|---|
| 1,388,874 (level 1: 99,072) | 16.9 | 40.8 | 15.4 | 21.1 |
| 144,054 (level 2: 40,990) | 10.1 | 25.0 | 9.8 | 11.9 |
| 66,376 (level 1: 31,810) | 2.8 | 14.1 | 12.0 | 0.0 |
| 12,784 (level 1: 6,622) | 1.6 | 19.1 | 11.4 | 3.3 |
| 7,858 (level 2: 5,060) | 0.4 | 4.9 | 4.3 | 0.0 |
| 4,074 (level 2: 2,542) | 0.3 | 10.2 | 17.9 | 0.0 |
| 4,678 (level 2: 2,338) | 0.6 | 19.9 | 30.4 | 1.2 |
| 6,150 (level 1: 1,812) | 0.2 | 6.2 | 7.6 | 0.0 |
| 2,992 (level 2: 1,784) | 0.2 | 10.2 | 22.9 | 0.0 |
| 2,554 (level 1: 1,168) | 0.1 | 6.6 | 9.9 | 0.0 |
| 1,158 (level 2: 664) | 0.1 | 9.4 | 22.5 | 0.0 |
| 910 (level 2: 574) | 0.1 | 5.9 | 9.2 | 0.0 |
| 860 (level 1: 564) | 0.1 | 8.3 | 18.2 | 0.0 |
| 744 (level 1: 440) | 0.1 | 7.0 | 14.8 | 0.0 |
| 648 (level 1: 250) | 0.0 | 8.2 | 22.0 | 0.0 |

Small scenes at 4K are dominated by triangle setup plus shade and by the fixed copy-out (4.3-5.3 ms) and putImageData (2.7-3.2 ms), not by triangle count.

## T3.2 binning: findings (2026-12-14, native, one thread, 3840x2160, edges on; no renderer change kept)

Measured with `kcore/examples/raster_bench` (`HASHES=file` now hashes colour, depth and triangle id of 6 views; `EDGES=0` bins without edges; `VISCOUNT=1` counts the triangle ids that reach the frame).
- The 99k scene (level 1 of the 1.39M-triangle instanced scene) bins in 10.5 ms: 9.7 ms for triangles, about 1 ms for the 898k edge segments. A line-level profile of the triangle part: vertex transform and cache 50 %, tile bucketing (`finish_bins`) 22 %, record set-up (normals, planes, write) 23 %.
- Per view only about 25k of the 99k triangles become records (cluster and back-face culling) and 1.5k-3.8k distinct triangles own a pixel; the records overlap 3.6 tiles each (84-103k triangle-tile pairs).
- Tried: an occlusion map per chunk (8x8-pixel blocks, raised by records that cover a block completely, tested against each cluster's sphere before its triangles are processed; conservative margins; all 34 hash files identical: 15 scenes x 2 sizes plus the baked path of the two instanced scenes). It rejects only 4-25 % of the clusters (fully covered blocks are about 6 % of the screen: the visible surface is made of small triangles) and costs more than it saves (99k scene bin 11.2 -> 12.8 ms, 144k scene 6.4 -> 8.3 ms, small scenes +1-1.5 ms). Reverted.
- Binning clusters instead of triangles in the tile lists can only remove the bucketing share (22 % of bin: about 2 ms on one thread, about 0.5 ms of a 4-thread frame of 52 ms), below the 5 % spread of the scene.

## T3.3 triangle setup: findings (2026-12-14, native, one thread, 3840x2160; no renderer change kept)

Line-level profile of the triangle phase on the 99k scene (`FULL=96`, sampler `PROF`, debug line tables): about 55 % of the samples are the 4-pixel group loop of `small` (already SSE2 here and simd128 in the WASM build: `wasm/build.sh` has `+simd128`; coverage is i32 edge functions, exact), about 30 % is per-pair setup (`tri` prefix: block-depth test, `plane_max`; `small` prologue: f64 edge functions at the first pixel, one division, plane steps), the rest is block refresh. Pairs are 3.6 per record, so setup runs 3.6 times per triangle.
- Tried (all 34 hash files identical, colour, depth and id): `plane_max` and `small` shared their identical f64 work (edge functions at the first pixel, 1/area, vertex depths over the area) instead of computing it twice. Triangle phase, best of 15, three alternating runs: 14.78/15.00/14.98 ms before, 15.23/15.21/15.61 after (99k scene); 9.75-9.83 vs 9.84-10.00 (66k scene); 8.54-8.69 vs 8.90-9.01 (12.8k scene). Slower by 2-4 % (the shared values stay live across the early-out and cost registers), so reverted.
- Not done: f32 setup. The f64 part is about a third of the setup share, i.e. under 10 % of the triangle phase (about 1 ms of a 4-thread frame of 52 ms), below the scene's 5 % spread, and f32 edge functions cannot be exact at 1/16 pixel over a tile (they are already integers where it matters).


## T3.4 edge pixels: findings (2026-12-14, native, one thread, 3840x2160; no renderer change kept)

Edge phase of the 99k scene (`FULL=48`, line profile; counters in a throw-away build): per view 67k segments land in tiles (of 898k in the part files), about 4 pixels each, 250k pixel tests; 36 % pass the biased depth test and are drawn, 64 % go on to `depth_slope` (four neighbour reads) and only 2.5 % of those pass. Time is spread evenly: per-pixel arithmetic and `ffloor` about half of `draw_seg`, the depth test and slope the rest; there is no single waste, and the f32 per-pixel math is already the same in every lane. Replacing it by SIMD groups would save at most a quarter of the phase (about 1 ms of a 52 ms 4-thread frame), under the scene's spread; a segment-level hidden test is blocked by `depth_slope` (a hidden pixel can still be drawn where the surface is steep, so no depth bound short of reading the neighbours is safe). Nothing kept.

## T3.5 background flags and stripe present (2026-12-14)

- Kept: per-tile background flags (`Frame::clean`, one byte per tile, `raster_draw` takes the pointer, raster.js zeroes the flags when size, buffer, depth mode or background colours change). A tile with nothing to draw keeps its pixels when the last frame left it plain background. Native check (`CLEANCHECK=1`, 18 frames of changing views into one buffer against fresh buffers): 0 pixels differ on four scenes; 66-87 % of the tiles are skipped. All 34 frame-hash files (colour, depth, id) unchanged; `present_test.html` also compares frames with a fresh renderer after size changes.
- Result in the browser, `cpu_bench_runs.py --runs 6` (image present, as the T3.1 reference), median total ms T3.1 -> now: 99k scene 51.7 -> 50.9, 144k 39.4 -> 37.1, 66k 22.6 -> 20.0, the 15 scenes -0.7 to -2.9 ms (-1.6 % to -19 %); 8 of 15 are outside both runs' spreads, the other 7 have the same sign but spreads of 8-20 % in this run (one recorded run had 1.09 cores used by other programs). An interleaved 5-run A/B of the previous commit against this one on six scenes (same session) gives the same 0.2-2.2 ms.
- Stripe present (`stripeCanvases`, `setPresent`): fixed so that it works at all and for any size. The worker blocked in `Atomics.wait` forever, so the browser never showed the worker canvases (a worker's canvas is committed only when its task ends); workers with a stripe now wait with `Atomics.waitAsync`. Frame size may change between frames (geometry in the control block, stripes of ceil(h / threads) rows, unused canvases hidden); `present_test.html` reads the stacked canvases back and finds them pixel-identical to the frame for 640x480, 801x517, 333x77, 97x3, 1000x701.
- Stripes are NOT the default: with the canvases really presented they are 0.4-3.9 ms faster on small scenes (Screw-size 10.2 against 14.1 ms, 19.2 against 21.1 for the 66k scene) but 0.9-5 ms slower on the large ones (99k scene 58.1 against 53.2 ms, 144k 34.8 against 33.9, 12.8k 24.4 against 21.7): the four workers' puts compete with drawing and the compositor. The earlier "1-3 ms" figure did not include presenting the canvases. Selectable with `present=stripes` (cpu_bench) or `--present stripes` (cpu_bench_runs); decision for the user.
