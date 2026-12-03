# cadcore: hand-off (2026-11-29)

Temporary. Delete it, and commit the deletion, once a session has continued from it. It replaces
`research/cgm/HANDOFF.md`. Part, project and archive names are left out on purpose, and must stay out of
commits, code and docs. Find cases by symptom, or by the neutral keys in the local sample manifest.

## Where the work is
- **Branch `integration`**: everything below, consolidated on top of `main`. It fast-forwards from `main`
  and is **not pushed**. The user decides when to push.
  - The build is clean.
  - `cadcore_tests`: 113 cases, 119,968 assertions, all pass.
  - `ctest -L "fast|smell"` passes.
  - No names or local paths appear in its diff or commit messages.
- **Branch `wip/step-part21`**: an ISO 10303-21 lexer/parser, about 660 lines, untested. Superseded: STEP is
  read in the kernel (see "Next work" 2).
- **Branch `wip/mesh-decoders-lossless`**: OBJ and PLY decoder fixes in progress (normals, per-mesh vertex
  colours, PLY edge colours). They are not verified on the corpus yet, and not merged.
- **Git history:** it was rewritten on 2026-11-28 to remove the user's names, and `origin/main` was
  force-pushed. The local branch `backup/pre-scrub-main` still holds the old history: **never push it**. The
  old-to-new commit map is in `.git/scrub-commit-map.txt`.
- **Local only, gitignored:**
  - `samples/local_tests.tsv`: the neutral test key -> sample path table;
  - `samples/local/`: expected outlines, the assembly occurrence tables, and `bench_baseline.tsv`, keyed by
    content hash.
  - Corpus tests SKIP without them; `--require-samples` makes that a failure.

## Rules (the user's)
- Search, study and test; never speculate. Use published specs. Every grammar rule must explain every
  corpus instance; never fit a rule to one sample.
- Fix root causes, no workarounds.
- Zero loss: anything not decoded is an explicit warning, never silent.
- Ground truth is only byte-exact grammar, the writer's own exports, or user confirmation. Closure, areas
  and other parsers are indicators. The user judges visuals.
- Own code only, no third-party code. Modular code, tests in seconds.
- At most 4 workers, and every run under `ulimit -v 8388608`.
- The repo is public: no sample data, names or local paths.
- Never edit `kernel/`: the kernel sessions own it. If the IR needs something, list it in
  `kernel/DECODING_NEEDS.md` and specify it in
  `research/cgm/KERNEL_SPEC.md`.
- Speed target: decoding and encoding 10x over the 2026-11-22 baseline, with measured multi-threading.
  Remove unnecessary machinery and repeated code.

## What was done (in `integration`)
### Decoding (CGMGeom)
- **NURBS (231) trailing block:** decoded. Its parameter box replaces the knot range for derived values; the
  rule holds in all 7,066 records.
- **Packed rational weights (2015+):** feature byte 4 bit 3 selects them. Row tags: 0 plain, 2 repeat, 1/5
  mirror mask; 316 of the 354 records use tags 0-2. Still open: tag-5 rows with unstored weights (32
  surfaces in 7 parts), which raise an explicit `Ir::warnings` entry.
- **Results:**
  - Faces decoded: 539,523 -> 539,604, with no file losing any.
  - Kernel, on the 16 changed parts: 150 fewer failed faces and 1,204 fewer open edges, with no part worse.
- **API:** `include/cadcore/brep.hpp`; `cgm::Ir` is now `brep::Model`. The IR v3 proposal (3D vertices,
  3D edge curves, optional p-curves) is in `KERNEL_SPEC.md`. The kernel does not read v3 yet.
- **CATPart Scene warning:** "exact B-rep only: N faces in M bodies; decode with decode_brep".
- **Limits:** derived from the record length; there are no unstated constants.
- **Removed:** the unused `pending_kinds` option and `--pending`.
- **Open items 3 and 4:** see `research/cgm/FINDINGS.md`.
  - Item 3 (half-circle points resolving to one end): the mechanism is found, but no field selects the
    encoding. All three candidate rules made some parts worse, so it is stopped; affected coedges raise a
    warning.
  - Item 4 (zero-length coedges): these are genuine degenerate edges, which the kernel has to treat as such.

### Encoding
- **API:** `include/cadcore/encode.hpp`, with `Encoder`, variants, an `EncodeResult` holding files and an
  explicit loss list, and `EncodeError`.
- **Encoders and their round trips.** These are exact corpus round trips with zero tolerance:
  - STL binary/ASCII: 62/66 and 65/66;
  - OBJ+MTL: 98/98;
  - PLY ASCII/LE/BE: 48/48 each;
  - OFF ASCII/binary: 21/21 and 19/21.
  - Every mismatch is a reported loss, except one known decoder gap: ASCII OFF folds a single colour run into
    `Mesh::color`.
- **Numbers:** float text via `std::to_chars`. A transform with a negative determinant reverses the
  winding when it is baked, the same as in `compare.hpp`.
- **Speed:** output identical on 1 and N threads. Throughput against the old testgen writers: binary
  formats 6-15x, text formats 1.7-3.9x. `cadcli convert` and `cadcli roundtrip`.
- **STL decoder:** now reads facet normals.

### Tests
- **Harness:** labels (unit, grammar, corpus, fuzz, perf, speed, smell, roundtrip), `--filter`,
  `--timeout`, `--threads`, `--require-samples`, and SKIP reporting. Tests are globbed: a new
  `tests/test_*.cpp` needs no CMake edit.
- **One Scene comparator:** `src/core/scene_compare` (`cadcore::compare`), with per-format capability
  presets. It is used by the tests, `round_trip` and cadcli; the encoders' own copy is removed.
- **Round-trip runner:** `tests/support/roundtrip` (encode, losses, decode, preserved, repeat, threads,
  stable).
- **Thread identity:** 1 vs 6 threads give identical decodes.
- **Fuzzing:** DXF, zip/DEFLATE, JSON, XML, 3MF, glTF and the CATIA streams. Also meshopt spec cases.
- **IR contract:** `validate_serialized_ir`, plus a synthetic unit-cube IR the Rust side can read
  (`build/tests/out/synthetic_cube.cgmir`).
- **Smell checks:**
  - `tests/tools/dup_detect.py`: ctest `smell_duplicates` fails on a new near-duplicate block (9 remain).
  - `tests/tools/coverage.sh`: line coverage, 81.6%.

### Quality and speed
- **Benchmark:** `cadcli benchsuite` stores a machine calibration with the baseline, shows 1- and 4-thread
  columns, and keys baseline lines by content hash. `cadcli hash` prints those keys.
- **Fixes:**
  - JSON strings are views of the source: embedded glTF 3.5-6x faster.
  - DXF: 8-byte line scan, integer fast path, ACI table, and one internal `ParseAbort` instead of `throw 0`.
  - XML: no entity pass for values without '&'.
  - 3MF: attributes read in one pass.
  - inflate: three literals per refill, short-match copy, and one match decoder shared by the fast and
    checked loops.
  - zip: a name index (was quadratic).
- **Threading:** `CADCORE_THREADS` is honoured by the library, and one cost model (`pieces_for`) sets how
  work is split.
- **Every change:** Scene hashes are identical on all 2,578 corpus files, at 1 and 4 threads.
- **Not timed:** the shared inflate match decoder (the last commit). The inflate tests pass.

## Speed status: the 10x target is NOT met
Speed-up against the 2026-11-22 baseline, measured on a quiet machine before the threading cost model.
Columns are 1 thread / 4 threads:
- CATProduct 3.9 / 5.9
- 3MF 2.2 / 2.7
- STL 1.1 / 1.9
- PLY 0.9 / 1.7
- CATPart 1.7 / 1.7
- glTF 1.2 / 1.7
- OFF 0.8 / 1.4
- GLB 0.7 / 1.1
- DXF, OBJ, 3DXML and Draco: about 0.8 / 0.8

What this means:
- The baseline had no calibration line, so the formats below 1x may be machine drift or code regression.
  That is unresolved.
- Next step: build the rewritten 2026-11-22 commit (`git log --until=2026-11-23`) and run it interleaved
  against HEAD, A/B. Re-record the calibrated baseline in `samples/local/`.
- Then, per format: a design that reaches 10x, or a measured bound. Candidates:
  - OBJ, parallel index resolution;
  - DXF, parallel document build;
  - Draco, attributes in parallel;
  - 3MF/3DXML, inflate across entries plus streaming XML;
  - CATPart, parallel face lists;
  - per-file fixed costs.
- An earlier two-phase OBJ attempt was reverted (+7% with 6 threads, -58% with 1). Study why first.

## Next work, in priority order
1. **CGM, the kernel session's ranked list.** Measure with `kernel/tools/cgm_corpus.py run|sum|diff`. No
   part may get worse in failed faces or open edges.
   1. 3,287 faces in 173 parts: "boundary off the shared edge points". The causes are p-curve ranges and
      boxes, and wrong arc halves.
   2. 980 faces "boundary segments lost" plus 545 faces "triangles do not cover the UV area": crossing
      p-curves.
   3. New class: torus p-curve u values many periods outside the surface period, with gaps that are not
      whole periods (looks like a unit/scale mismatch, for example 100*pi).
   4. 101 faces with NURBS weight <= 0, 24 faces with non-finite parameters, 6 faces outside the domain.
   5. 2,661 faces skipped by the decoder. 64 parts have no IR: 29 are the fixed-width dialect, and 28 have no
      error message (give them one).
2. **Exact-geometry formats.** Decided by the user on 2026-12-02: **STEP is read in the kernel**
   (`kernel/brep`: `p21.rs`, `step.rs`), not in cadcore. `wip/step-part21` is superseded; do not continue it.
   - `decode_brep`, `brep::encode` and `brep::decode_binary` are implemented for CATPart / CATProduct and
     CGMIR v2 (`src/brep/brep.cpp`, `tests/test_brep.cpp`); v3 fails with an explicit Unsupported error.
     Other exact formats are not decoded. CGM decoder state and evidence: `research/cgm/INTERVAL_PROGRESS.md`.
   - What the kernel needs (STEP, IR v3, writers) is listed in `kernel/DECODING_NEEDS.md`.
   - Then OCCT BREP and FCStd, IGES, Parasolid X_T (519 samples), IFC.
3. **Lossless mesh decoders:** finish `wip/mesh-decoders-lossless`, then:
   - the OFF colour-run form;
   - OBJ points;
   - Scene UV sets, Material/Texture tables and metadata (approved: additive, defaults unchanged);
   - glTF carrying normals, UVs and materials;
   - the glTF/GLB encoder;
   - an own DEFLATE encoder and zip writer under `src/codec`;
   - the 3MF encoder;
   - the CATIA writers (CGR, 3DXML, CATPart tessellation, CATProduct), verified byte-exactly by our own
     decoders.
4. **Remaining quality items:**
   - `throw 0` in the 2011 edge-curve search (`cgm_compact.cpp`): use `ParseAbort`;
   - the speculative double parse in `catpart.cpp` (find the selecting field);
   - the version-9 rule in `catproduct.cpp`;
   - one bounds-checked byte reader for the CATIA cursors (`In`, `Cur`, the tessellation `Reader`), measured;
   - `-Wconversion` and `option(CADCORE_TSAN)`;
   - dead functions (gltf base64 / `geometry_supported` / `appearance_only`, threedxml groups/material):
     confirm with coverage, then remove;
   - replace the testgen STL/OBJ/PLY/OFF writers and `zipwriter` with the encoders;
   - stale statements in `FORMAT_COVERAGE.md` and `README.md`: test counts, corpus counts, the speed claims,
     "STEP in cadcore", and the missing `cadcore/README`;
   - the missing `wasm/bindings.cpp` that the EMSCRIPTEN CMake block references.

## How to build, test and measure
```bash
cmake -S cadcore -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
ninja -C build -j4
build/tests/cadcore_tests                       # or: ctest --test-dir build -L fast
ctest --test-dir build -L perf                  # timing; quiet machine
build/cadcli benchsuite DIRS --check            # default baseline samples/local/bench_baseline.tsv
build/cadcli roundtrip DIRS --threads 4         # encoder round trips over a corpus
build/cadcli cgm PART.CATPart OUT.cgmir         # B-rep IR, with warnings
```
