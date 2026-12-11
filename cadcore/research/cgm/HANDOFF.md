# CATPart encoder — hand-off (2026-12-11)

Branch `cadcore/catpart-document` (not pushed, not merged).
Last commit `38c375b`. Run everything from `cadcore/`; build dir `build/`.

## Done (commits on the branch, newest first)
- `38c375b` CATMFBRP C++ codec (`src/encode/catpart/mfbrp.*`), `osmx::rename`, `cadcli catpartgen`, OSMX count rules.
- `aeb77f4` OSMX document codec in C++ (`src/encode/catpart/osmx.*`), `cadcli osmxrt`, tests `tests/test_osmx.cpp`.
- `4657931` OSMX semantic layer, Python (`research/cgm/doc/osmx_sem*.py`); `7c 0b` = per-object extension records.
- Earlier: OSMX grammar, CATMFBRP grammar, V5 store writer, CGM writer, `cgmswap`, `restore`.
- Grammar and proof: `research/cgm/CATPART_DOCUMENT.md`; plan: `research/cgm/ENCODER_PLAN.md`.

## Proven (byte-exact decode -> build)
- OSMX: 407/407 corpus CATPrtCont, 406/407 CATProdCont (1 has object kind 8), 202 other containers. 3.3 s whole corpus.
- CATMFBRP: 19/19 datum-solid parts, 78/407 corpus (others = older forms, refused).
- OSMX count after links = id counter (>= max id always; writer writes n for ids 1..n). Link-table count = entries.

## Waiting on the user (CATIA V5R28 is ground truth)
`renders/catpart-test/` at the repository root (git-ignored, local only):
- 1A/2A/3A restored, 1B/2B/3B CGM rewritten in V5R19 varint dialect (older test, no result yet).
- 4A: part/product/solid renamed + solid red via the OSMX codec; 4B: same + stamps +4096.
Ask: opens? new names shown? solid red in design mode? (CGR display mesh keeps its old colour.)

## Next
1. Full CATPart writer from IR: CGM (done) + CATPrtCont/CATProdCont from a datum-solid template built in code with
   neutral names (decision for the user: template in code vs copied sample) + CATMFBRP (faces "1".."n" in shell order)
   + CATBRepModeContainer (slot hash NOT decoded — blocker) + CATSeeBodyCont + CGR tessellation + store.
2. `cadcore::Bytes` output (peer request).
3. Open grammar: OSMX object kinds 3/8, formats < 0xa0; older CATMFBRP forms; CATMFBRP 5th tail record meaning.

## Rules / gotchas
- ctest `-E "perf|speed"`: `corpus` and `roundtrip_corpus_full` fail on main too (not ours).
- Limits: -j4 (user asked 2 workers for processing runs), `ulimit -v 8388608`.
- Private-name commit hook refuses some test strings; use neutral names, never --no-verify.
- Write tool hook refuses worktree files when the shell cwd is outside the worktree: `cd` into it first.
- Never commit sample data. Corpus file lists are not kept: rebuild them from the samples folder (the 19 datum-solid V5R28 parts are the canonical set).
