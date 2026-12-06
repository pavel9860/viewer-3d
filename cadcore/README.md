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
- CATIA reader (all 1,602 local parts, 2026-12-04: 85 kernel failure messages, 71 faces skipped with a reason). Decoder
  cases still open are listed in `research/cgm/FINDINGS.md` (Status 2026-12-04): V5R12 circle p-curves on NURBS
  surfaces, edges carrying two 3D curves, a map-5 value against a direct one, one cylinder offset whose two faces
  contradict the carrier rule. Skipped: code 28 (a hyperbola-like p-curve, scale not established), code 60 (not
  studied), two single cases. Edge tolerance and torus scales need IR fields agreed with the kernel
  (`../kernel/DECODING_NEEDS.md`).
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
