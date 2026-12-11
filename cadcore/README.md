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

Result 2026-12-09 (this machine, shared, load 3-7; sums over the files both versions decode; x = old/new, wall | CPU,
1 and 4 threads; noise = largest round-to-round spread of a side's CPU sum; catproduct, drc, dxf, stl from a 5-round run):

| format | x 1T wall / CPU | x 4T wall / CPU | noise |
|---|---|---|---|
| decode catpart (1,259) | 1.07 / 1.07 | 1.05 / 1.05 | 1-4% |
| decode catproduct (349) | 1.01 / 1.01 | 0.98 / 0.99 | 43-45% |
| decode 3dxml | 1.19 / 1.19 | 1.21 / 1.22 | 10-15% |
| decode stl | 1.14 / 1.14 | 1.36 / 1.27 | 56-67% |
| decode gltf | 1.21 / 1.21 | 1.31 / 1.16 | 51-65% |
| decode glb | 1.25 / 1.24 | 1.35 / 1.29 | 3-10% |
| decode obj | 1.49 / 1.48 | 2.29 / 1.22 | 38-47% |
| decode dxf | 1.34 / 1.34 | 1.35 / 1.21 | 10-12% |
| decode ply | 1.14 / 1.14 | 1.49 / 1.37 | 27-68% |
| decode off | 1.19 / 1.19 | 1.20 / 1.27 | 29-31% |
| decode 3mf | 1.36 / 1.36 | 1.24 / 1.18 | 4-12% |
| decode drc | 1.04 / 1.04 | 0.96 / 0.96 | 15% |
| decode cgr | 1.14 / 1.14 | 1.14 / 1.14 | 2% |
| encode stl binary / ascii | 1.32 / 1.71 | 1.28 / 1.80 (CPU 1.18 / 1.80) | 5-12% |
| encode obj | 1.69 / 1.69 | 1.71 / 1.63 | 8-9% |
| encode ply binary-le / -be / ascii | 1.43 / 1.37 / 1.48 | 1.65 / 1.61 / 1.29 (CPU 1.30 / 1.27 / 1.31) | 7-15% |
| encode off binary / ascii | 1.37 / 1.50 | 1.57 / 1.46 (CPU 1.25 / 1.48) | 6-8% |

Below 1.0 only inside the noise: catproduct 4T (the host's file read of a 283 MB linked part dominates) and drc 4T (the
Draco decoder is single-threaded; 1T and 4T run the same code, the gap is drift between runs).
Encoders: old = `562d90c`; new outputs are larger where per-triangle normals split vertices (PLY binary 79 -> 94 MB,
OFF binary 101 -> 117 MB). Causes fixed in this round:
- Float text: own shortest round-trip printing (Schubfach), 8 digits at once, recent floats' text cached per thread.
- Encoders: merge sizes every array once and uses a single unchanged mesh in place; output bytes (`cadcore::Bytes`)
  are not zero-filled before being written.
- STL decode: binary in one pass, ASCII keywords compared in place. OBJ decode: raw-pointer scan, parallel pieces
  applied in file order (same result for any thread count).
- DXF: parallel group read only above 2.4 ms of estimated work (small files cost CPU without wall gain).
- CGR: no second store parse in format detection; facet references read per list.
- Draco: bit runs read 64 bits at a time, rANS lookup table reused per thread, division by shift and mask.
- CATIA store: zero fill skipped 8 bytes at a time; CATProduct application containers listed only when needed.
Open: OBJ 4T CPU is above 1T CPU (parallel pieces); the serial apply stage (`Builder::local` about half) is the lever.
