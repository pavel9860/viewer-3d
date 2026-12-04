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
- Speed: the 10x target over `tests/fixtures/bench_baseline.tsv` is not met (best: CATProduct 7.5x; most formats 1-4.6x;
  OBJ 0.9x). Check: `cadcli benchsuite SAMPLES --check tests/fixtures/bench_baseline.tsv --speedup 10`. The baseline
  table's date is not recorded: it was taken from a local table dated 2026-11-28, converted to content-hash keys.
