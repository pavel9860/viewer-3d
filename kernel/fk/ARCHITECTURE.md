# fk: a pure functional modelling kernel for LLM-driven CAD

Status: design, 2026-11-27. Built on `brep` (exact geometry, topology, booleans, import, tessellation).

## Goals

1. **Pure.** Every modelling operation is a function `inputs × params → Result<Body, Diag>`. No hidden state, no
   global document, no mutation of inputs. Same inputs give the same bits on any thread count and on native and
   WASM.
2. **Written by an LLM.** A small text language describes a part as an expression graph. The kernel answers with
   structured, machine-readable results (metrics, validity, errors with source spans) so the model can check its
   own work and repair it in a loop.
3. **Fast.** 10x the reference kernels (OCCT first; Manifold and Truck as further baselines) on the suite in
   `kernel/bench/CASES.md`, measured, never estimated.
4. **Parallel.** Two levels: independent graph nodes run at the same time; inside an operation, per face pair /
   per face / per entity work runs on a persistent pool. At most 4 workers on this machine.

## What the earlier spikes established (kernel/spike/bench.rs, real.rs)

| Finding | Consequence |
|---|---|
| Platform `sin` differs from the own one in some results out of 1M | own math (`kcore`) on every path whose bits feed a hash |
| Chunked copy-on-write arenas: a clone shares chunks, an edit copies one | bodies are values; versions share memory; safe across threads |
| Incremental recompute of a 50-feature chain: only downstream features recompute | memo by content key is the edit model |
| Index-based naming is silently wrong after edits; provenance naming never is (it flags ambiguous/missing) | selectors resolve through provenance (`Origin`) and geometry, never through indices |
| Worker transfer: shared handle ≪ copy ≪ serialize | WASM workers share memory (atomics); no serialization between nodes |
| Content hashing at GB/s | hashing every node's result is affordable |

## Layers

```
            text (LLM)                        Rust / WASM callers
                │                                     │
  fk::lang   lexer → parser → AST with spans → resolve + type check
                │
  fk::graph  AST → op DAG; node key = hash(op, params, input keys)
                │
  fk::eval   scheduler: ready nodes in parallel; memo table key → Arc<Value>;
             errors are values (a failed node poisons only its dependants)
                │
  fk::ops    pure op table: name, signature, fn(&[Value], &Params, &Ctx) -> Result<Value, Diag>
                │
  brep       geometry, topology, boolean, step, tess, check (exact predicates, COW arenas)
                │
  fk::report JSON: per binding metrics (volume, area, bbox, counts, valid), diagnostics, timings
```

### Values

`Num` (f64 with a unit dimension), `Vec3`, `Bool`, `List`, `Sketch` (planar profile: loops of lines/arcs/splines),
`Solid` (an `Arc<brep::Body>` plus its content key), `Sel` (a selection of faces/edges of one solid, resolved
through provenance), `Mesh`. All immutable; `Arc` sharing; no interior mutability.

### Language (sketch)

Expression language with `let`, functions, pipes and comprehensions. No statements with effects.

```
let plate = box(100, 100, 5)
let holes = for i in 0..8, j in 0..8 -> cylinder(r: 2, h: 10, at: grid(i, j, pitch: 12.5, origin: [-43.75, -43.75, 0]))
let part  = plate |> cut(holes) |> fillet(edges(created_by: cut, on: top), r: 0.5)
assert volume(part) ~ 49997.4 ± 1
export part
```

Design rules taken from the research and from KCL / CadQuery practice:
- One way to write each thing; keyword arguments for every parameter after the first (LLMs get positional
  argument order wrong); units explicit or mm by default.
- A comprehension of tools fed to one boolean is one batch operation (`cut(list)`), not a fold: this is both
  the clearest text and the fastest evaluation (one arrangement instead of N).
- Selectors by meaning (`created_by`, `on: top`, `normal: +z`, `nearest: [x, y, z]`, `of: holes`), never by
  index; an ambiguous or empty selection is an error with the candidates listed.
- `assert` turns the design intent into executable checks (the CADTESTS / CADSmith closed loop: kernel metrics
  fed back to the model raised IoU from 0.81 to 0.96 in CADSmith).
- Every error carries a span, a code, the values involved and, where possible, the nearest valid alternative.

#### Implemented grammar (crate `fk`, `src/lang/parse.rs`)

```
program = { item } ;
item    = "let" NAME "=" expr | "fn" NAME "(" [ NAME { "," NAME } ] ")" "=" expr
        | "assert" expr [ "~" add ( "±" | "+/-" ) add ] | "export" expr ;
expr    = "for" NAME "in" range { "," NAME "in" range } "->" expr | pipe ;
pipe    = cmp { "|>" NAME [ "(" args ")" ] } ;        (* a |> f(k: v)  ==  f(a, k: v) *)
cmp     = range [ ("<"|"<="|">"|">="|"=="|"!=") range ] ;
range   = add [ ".." add ] ;                           (* integers a .. b-1, constant bounds *)
add     = mul { ("+"|"-") mul } ;  mul = unary { ("*"|"/") unary } ;  unary = "-" unary | primary ;
primary = NUMBER [unit] | STRING | "true" | "false" | NAME [ "(" args ")" ] | "[" [ expr { "," expr } ] "]" | "(" expr ")" ;
args    = [ arg { "," arg } ] ;  arg = [ NAME ":" ] expr ;   (* positional first, then keywords *)
```

Units `mm` (default), `cm`, `m`, `in` scale lengths to mm; `deg`, `rad` give radians. `#` and `//` start comments.
Vectors are lists of numbers (`[x, y, z]`, elementwise `+`/`-`, scalar `*`/`/`). `pi` is predefined. User functions are
inlined at each call and see only their parameters and top-level names; they cannot recurse. Constant expressions
(arithmetic, ranges, comprehension bounds, `sqrt abs floor sin cos min max get`) fold at lowering; only solid-dependent
work becomes graph nodes. Every solid bound by `let`/`export` gets hidden metrics nodes (faces, edges, volume, bbox,
valid) that share keys with the same calls written in the document. The op table is `fk/src/ops.rs` (`OPS`).

### Evaluation

- Node key = 128-bit hash of (op id, canonical params, input keys). Equal subgraphs are computed once (common
  subexpressions across a document and across edits).
- Memo table survives between evaluations: an edit re-evaluates only nodes whose key changed. Old entries are
  dropped by generation (bounded memory).
- Scheduler: topological order, ready set run on the persistent pool; ops themselves may use the same pool
  (nested parallel map). Results are placed by node index, so output order never depends on timing.
- Determinism test: every corpus document evaluated at 1 and 4 workers must give identical result hashes.

### Speed: where the 10x has to come from

Measured before choosing (see `kernel/bench/`):
- **Import**: `brep::step` parses 27 MB in 2.7 s (10 MB/s, one thread, string-keyed hash maps). Plan: a
  parallel Part-21 reader (split at statement ends, typed entity table indexed by id, interned type names),
  then parallel face construction.
- **Booleans**: batch tools (one arrangement per face for all tools), broad phase on a BVH of face boxes so
  only overlapping face pairs reach SSI, analytic-analytic intersections in closed form.
- **Thread pool**: `brep::par::map` spawns threads on every call; a persistent pool removes that cost from
  small operations (primitives, small booleans) where it dominates.
- **Memo**: repeated subgraphs and edits cost a lookup.

### Blends

Constant-radius fillets and equal-distance chamfers on edges between two faces: rolling-ball surface (the CGM
fillet surface in `brep::cgm` already evaluates a rolling-ball section), trimming of the two support faces by the
contact curves, corner patches where three blends meet. Analytic cases (plane-plane: cylinder; plane-cylinder:
torus) produce analytic surfaces.

## Ownership

`brep` is shared with the "CAD kernel development" session. This work adds the `fk` crate and touches brep only
in agreed files (primitives, STEP reader, batch booleans, thread pool), rebased on that session's commits.

## Tests

- Unit tests per module (lexer, parser, each op's signature and errors).
- Op tests against closed-form volumes/areas (the bench cases double as correctness tests).
- Property tests: random documents (generated from the grammar) evaluated twice → same hashes; at 1 and 4
  workers → same hashes.
- Benchmarks: `kernel/bench` runs our kernel and the references on the same cases; a regression check fails a
  case that loses its measured speed-up.

### Edge selections (implemented)

`select_edges(s, created_by: "any"|"base"|"boolean"|"fillet"|"chamfer", curve: "any"|"line"|"circle"|"other",
normal: vec3)` returns the used edges of `s` that pass every filter (`normal`: the edge bounds a planar face whose
outward normal points that way; `[0, 0, 0]` = any face). `nearest_edge(s, to: p)` returns the single closest edge
(a tie is an error). `count(e)` gives the size. `fillet(s, edges: e, r)` and `chamfer(s, edges: e, d)` take a
selection of the same solid. Empty, ambiguous or foreign selections are errors whose message lists what the solid has.
