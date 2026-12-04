# cadcore: hand-off (2026-12-04)

Temporary. Delete it, and commit the deletion, once a session has continued from it.
Part, project and archive names are left out on purpose. They must stay out of commits, code and docs (the git hooks
enforce it, never use `--no-verify`). Find cases by symptom, or by the neutral keys in the local sample manifest.

## Where things are
- `origin/main` = `09ac6b3`: the CATIA reader work below, tested.
- Local `main` adds 117 kernel commits (`e46a653`, from the kernel session) and this hand-off. **Not pushed**: the
  user decides.
- Branch `cadcore/cgm-interval`: the same reader work on top of `kernel/next`. Kept for its history; do not merge it,
  `main` already has its content.
- What the kernel still needs: `kernel/DECODING_NEEDS.md` (the one list; the kernel session owns it).
- IR formats the kernel reads: `research/cgm/KERNEL_SPEC.md`. Older decoder evidence: `research/cgm/FINDINGS.md`.

## Rules (the user's)
- Search, study and test; never speculate. A grammar rule must explain every sample, never one file.
- Fix root causes. No workarounds, no per-file rules.
- Zero loss: anything not decoded is an explicit warning or skip reason.
- Ground truth: byte-exact grammar, the writer's own exports, or the user. Closure and areas are only indicators.
  The user judges visuals.
- Own code only. Modular code, tests in seconds, low memory.
- At most 4 workers; every run under `ulimit -v 8388608`.
- Never edit `kernel/` code: the kernel sessions own it. Put needs in `kernel/DECODING_NEEDS.md`.
- Keep messages to the user short and plain. Use Sonnet agents except for hard tasks.

## CATIA reader: state (all 1,602 local parts, measured with `kernel/tools/cgm_corpus.py`)
| | at the start (2026-12-02) | now |
|---|---|---|
| Faces skipped by the reader | 2,669 | 71 |
| Faces that fail to mesh | 3,354 | 381 (old kernel; the new kernel was not measured) |
| Parts with no bad face | 1,269 | 1,523 |
| Valid CATIA files that do not open | 19 | 0 |
| Parts without exact geometry read | 56 | 26 (24 have no geometry stored, 2 are not CATIA files) |

### Rules found (each checked on every sample; details in the commit messages)
- **Container:** segments may lie after the catalog; live sections come from the `Indexe` tree (word 1, next /
  previous ring, children); the geometry stream can sit inside its section.
- **Product files:** one SPEC grammar for all versions. The head byte of a relation block says which fields follow;
  chunks end with a name or `fe`; keyed and indirect lists; version 26 adds a name and a tag per list item.
- **Ellipse p-curves:** angle = t / sqrt(a^2 + b^2), written as an exact expression. Confirmed on stored section points.
- **Points (2012+):** the code fields are bits 4-5, 2-3, 0-1 for curves 1, 2, 3 (a shared pair uses 2-3); further
  curves have a code byte each. A stored value has a segment int unless a curve of the group is a line or circle.
- **Edge curves (2012+):** start / end of an edge curve is its closing range; x bits 0 / 1 take it from the first
  curve; header bit 1 means the identity has no stored range. The old range heuristics and the whole-period rule are gone.
- **Lines:** values left out are the stored box on planes and cylinders, and 0 on every other surface.
- **Surfaces:** extrusions and revolutions store their own boxes; an extrusion stores an offset between its u and the
  profile's parameter; ruled surfaces store the v values at their two curves.
- **Other:** 4-byte compact integers (`10 xx xx xx xx`); 3D circles and ellipses as curves on their own plane;
  3D Hermite profiles as exact degree-5 B-splines; affine copies of surfaces (code 61, IR kind 13).
- **Old fixed-width layout (CXR4/5, CGA-V2):** 21-byte record headers, the varint bodies with u32 counts. The
  earliest release (V2R1) lists edge ends inside loops and has its own edge-curve form (one sample only).

### Open
1. **The kernel's 9 failing faces** (its 422-part run, see `kernel/DECODING_NEEDS.md`). One is the reader's: an edge
   with t0 == t1 between vertices that are apart. Rerun all 1,602 parts with the new kernel first, then trace each.
2. **Edge tolerance:** the IR has no tolerance field (5 faces). Agree the field with the kernel session first.
3. **71 skipped faces:** code 60 (36 faces, 2 parts: a planar surface with frames and pieces, not understood),
   code 28 (33 faces: a hyperbola-like p-curve; its parameter is not established, do not guess), 2 single cases.
4. **Not traced:** 57 failing faces in one very large part; about 36 in some 15 parts; 21 in two old-layout parts
   (rounded-corner surfaces whose parameter scaling is unknown).
5. **Tests to add:** product-file rules, the point grammar, edge-curve closing ranges, the line zero rule, the
   extrusion offset, ruled v values (only fixed-width, affine copy and the NURBS/line case have tests).

## Tests and speed
- `ctest -E "perf|speed"`: about 3 minutes, all pass. The full encode/decode round trip takes 73-160 s (load dependent).
- Speed tests fit growth to one thread's CPU time (not wall time) and retry only when a limit is missed.
- **Known failure:** binary DXF decoding grows faster than linear (exponent 1.30-1.36, limit 1.3). Not traced.
- **10x speed target:** not met. Not re-measured after the CATIA decode speed-up (3x faster, half the memory).

## How to build, test and measure
```bash
cmake -S cadcore -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
ninja -C build -j4
ctest --test-dir build -E "perf|speed"          # everything but timing
ctest --test-dir build -L perf                  # timing
build/cadcli cgm PART.CATPart OUT.cgmir         # exact geometry to IR, with skip reasons
build/cadcli cgmrec PART.CATPart --raw          # every CGM record, decoded and raw
python3 -I kernel/tools/cgm_corpus.py run LIST --cadcli build/cadcli --cgm KERNEL_CGM --out RUN --ir IRDIR -j 3
python3 -I kernel/tools/cgm_corpus.py diff OLD_RUN NEW_RUN    # no part may get worse
```
Keep IR files out of `/tmp` when it is memory-backed (a full run writes about 300 MB).
