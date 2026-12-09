# cadcore

C++ format decoders and mesh encoders, and the `cadcli` tool. CATIA V5 exact geometry (CGMGeom) is decoded to the
flat IR the kernel reads (`research/cgm/KERNEL_SPEC.md`); older decoder evidence is in `research/cgm/FINDINGS.md`.
What the kernel still needs from decoding: `../kernel/DECODING_NEEDS.md`.

## Build, test, measure
```bash
cmake -S cadcore -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
ninja -C build -j4
ctest --test-dir build -E "perf|speed"          # everything but timing (about 3 minutes)
ctest --test-dir build -L perf                  # timing: growth fitted to one thread's CPU time
build/cadcli cgm PART.CATPart OUT.cgmir         # exact geometry to IR, with skip reasons
build/cadcli cgmrec PART.CATPart --raw          # every CGM record, decoded and raw
python3 -I kernel/tools/cgm_corpus.py run LIST --cadcli build/cadcli --cgm KERNEL_CGM --out RUN --ir IRDIR -j 3
python3 -I kernel/tools/cgm_corpus.py diff OLD_RUN NEW_RUN    # no part may get worse
```
At most 4 workers; heavy runs under `ulimit -v 8388608`. Keep IR files off a memory-backed `/tmp` (a full run writes
about 300 MB).

## Open work
- CATIA reader (1,561 local parts with a B-rep, 2026-12-10: 0 failed or skipped faces, 0 open mesh edges). Open decoder cases
  (`research/cgm/FINDINGS.md`, Status 2026-12-10): V5R12 circle p-curves on NURBS surfaces (12 in the corpus, parameter box
  as wide as the knot range, so the centre's origin is not established); kind 13 matrix order (no asymmetric matrix).
- Encoders (2026-12-09): 3mf, cgr, drc (edgebreaker, sequential, lossless), dxf (ascii, binary), gltf (gltf, glb),
  obj, off, ply, stl and 3dxml (xml, uvr) pass the full corpus round trip (`roundtrip_corpus --full`, 0 failures);
  every loss is declared in `tests/support/loss_model.cpp`. Not started: CATPart and CATProduct writers. Open:
  - Nothing written by cgr or 3dxml has been opened in CATIA. Fixed, documented values stand in for what a scene does
    not determine (time stamps, root storage name, node ids, one segment per stream, one group level).
  - 3dxml/uvr omits the SurfacicReps stream (CATIA analytic B-rep data, not derivable from a mesh); 3dxml/xml loses
    body kind (the corpus has only `solid="1"`, so its meaning is not established; a CATIA export of a solid and a
    surface-only part would settle it).
  - drc: no texture coordinates (the scene decoder does not read them); no kd-tree, predictive or valence encodings.
  - The `perf` test misses throughput floors when run beside other test binaries; run it alone.
- Speed: the 10x target over the first cadcore commit is not met (see "Speed baseline").

## Speed baseline
`tests/fixtures/bench_baseline.tsv` holds the decode times of commit `774acb4` (2026-11-23 10:28, the first
cadcore commit: the closest to the 2026-11-22 baseline date; encoders first exist in `562d90c`, 2026-11-28),
keyed by file content, with the calibration time of the machine. It is made by
```bash
python3 -I cadcore/tools/bench_old_new.py --samples SAMPLES --work SCRATCH --build build --rounds 3 \
    --write-baseline cadcore/tests/fixtures/bench_baseline.tsv
```
which builds the old library from `git archive` in SCRATCH, compiles `tools/benchsuite.cpp` (public API only)
against it, and runs it and the current `cadcli benchsuite` on every sample file, old and new alternating per
64 MB chunk for 3 rounds (decode, and with `--encode` every encoder on the STL/OBJ/PLY/OFF files), 1 and 4
threads; it prints per format the old and new sums of the minimum wall and CPU times and the round-to-round
spread. Check the current build against it: `cadcli benchsuite SAMPLES --check --speedup 10` (from the repo root).

Result 2026-12-07 (this machine, shared, load ~10; sums over the files both versions decode; x = old/new, min CPU time,
1 and 4 threads; noise = largest round-to-round spread of a side's CPU sum):

| format | old ms 1T | new ms 1T | x 1T | old ms 4T | new ms 4T | x 4T | noise |
|---|---|---|---|---|---|---|---|
| decode catpart (1259) | 317 | 344 | 0.92 | 346 | 379 | 0.91 | 7% |
| decode catproduct (349) | 922 | 941 | 0.98 | 1053 | 1089 | 0.97 | 3% |
| decode 3dxml (4) | 40 | 37 | 1.09 | 42 | 39 | 1.08 | 9% |
| decode stl (74) | 78 | 108 | 0.72 | 83 | 113 | 0.73 | 29% |
| decode gltf (194) | 148 | 107 | 1.39 | 149 | 107 | 1.39 | 6% |
| decode glb (39) | 61 | 55 | 1.11 | 63 | 57 | 1.11 | 12% |
| decode obj (100) | 31 | 41 | 0.77 | 31 | 41 | 0.77 | 4% |
| decode dxf (223) | 162 | 131 | 1.23 | 156 | 176 | 0.89 | 7% |
| decode ply (53) | 143 | 141 | 1.01 | 180 | 167 | 1.08 | 11% |
| decode off (23) | 66 | 70 | 0.95 | 74 | 77 | 0.95 | 39% |
| decode 3mf (85) | 462 | 361 | 1.28 | 595 | 526 | 1.13 | 22% |
| decode drc (25) | 24 | 24 | 1.02 | 25 | 23 | 1.09 | 18% |
| decode cgr (24) | 5.7 | 5.9 | 0.96 | 5.6 | 5.8 | 0.96 | 7% |
| encode stl binary / ascii | 51 / 829 | 44 / 838 | 1.16 / 0.99 | 57 / 844 | 54 / 884 | 1.06 / 0.96 | 3-14% |
| encode obj | 406 | 666 | 0.61 | 470 | 741 | 0.63 | 13% |
| encode ply binary-le / ascii | 30 / 448 | 34 / 693 | 0.87 / 0.65 | 40 / 509 | 46 / 759 | 0.86 / 0.67 | 9% |
| encode off binary / ascii | 33 / 515 | 37 / 805 | 0.90 / 0.64 | 44 / 550 | 50 / 899 | 0.88 / 0.61 | 16% |

Encoders: old = `562d90c`, input = the 250 STL/OBJ/PLY/OFF files decoded by each version (the new scenes carry
normals: OBJ output 145 -> 195 MB, PLY ASCII 147 -> 186 MB). The 4-thread wall times are lower (e.g. OBJ encode
173 -> 284 ms) but the ratios are the same. Where the time goes, measured:
- Binary STL is memory-bound in the old version (in + out bytes at 7-11 GB/s; this machine: 11 GB/s read, 24 GB/s
  copy on one thread). The new one also writes the facet normal per vertex (84 instead of 48 output bytes per
  triangle), and glibc then returns the freed larger blocks to the kernel after every decode: 150k page faults
  instead of 8k over the 17 binary files; with `GLIBC_TUNABLES=glibc.malloc.trim_threshold=4000000000:glibc.malloc.mmap_threshold=4000000000`
  new 5.1 ms vs old 2.9 ms (plain: 13.4 vs 2.9).
- CATPart: the 322 parts without stored tessellation cost 12 -> 35 ms: the warning frames the whole CGMGeom stream
  to count faces and bodies (`exact_brep_only`, CGM framing). Tessellated parts: the decoder is unchanged.
- CATProduct: the linked parts. The largest product (459 ms CPU, one thread) loads a 283 MB part that decodes in
  148 ms alone; the rest is the host's file read (kernel time, not sampled by gprof).
- OBJ (gprof, one thread): number parsing 35 %, statement loop 33 %, Builder::local 18 % (vertex dedup per
  (position, normal) pair since normals were added); one thread only (no parallel parse).
- ASCII parsing and printing (STL, OFF, PLY, OBJ, DXF): per-byte compute (number parsing about 30 ns per value),
  not bandwidth; an 8-digits-at-once number parser measured no gain (interleaved A/B within noise) and was dropped.
