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
- CATIA reader: faces the kernel fails on and faces the reader skips (code 28: a hyperbola-like p-curve whose parameter
  is not established; code 60: a planar surface with frames and pieces); edge tolerance is not in the IR (agree the
  field with the kernel first); rounded-corner surfaces of the old fixed-width layout (parameter scaling unknown).
- Tests for the CATIA rules that have none yet (point grammar, edge-curve closing ranges, line zero rule, extrusion
  offset, ruled v values, product-file rules).
- Speed: binary DXF decoding grows faster than linear; the 10x target over `tests/fixtures/bench_baseline.tsv`
  (`cadcli benchsuite --check --speedup 10`) is not met.
