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

`Num` (f64; its dimension is static, see Dimensions), `Vec3`, `Bool`, `List`, `Sketch` (planar profile: an outer loop of
lines/arcs and holes, brep's `Profile`), `Solid` (an `Arc<brep::Body>` plus its content key), `Edges` / `Faces` (selections
of one solid, resolved through provenance and geometry), `Mesh`. All immutable; `Arc` sharing; no interior mutability.

### Language (sketch)

Expression language with `let`, functions, pipes and comprehensions. No statements with effects.

```
let plate = box(40, 40, 4)
let holes = for i in 0..4, j in 0..4 -> cylinder(r: 1.5, h: 10, at: [-15 + 10 * i, -15 + 10 * j, 0])
let drilled = plate |> cut(holes)
let rims = select_edges(drilled, created_by: "boolean", curve: "circle", normal: [0, 0, 1])
let part = drilled |> fillet(edges: rims, r: 0.3)
assert count(rims) == 16
assert valid(part)
export part
```
(`fk ops` lists every op with its signature and result.)

#### Conventions (read first)

- Units mm and radians; write `90deg` for degrees. z is up.
- **`at` is the centre** of `box`, `cylinder`, `cone`, `torus` and `sphere` (not a corner); `h` is the full height, centred
  on `at` along `axis`. A box from the origin to (80, 50, 6) is `box(80, 50, 6, at: [40, 25, 3])`.
- Sketch planes and their 2D axes: `on: "xy"` points are (x, y), normal +z; `"yz"`: (y, z), normal +x; `"zx"`: (z, x),
  normal +y. `origin` moves the plane; `extrude` goes along the normal.
- A full `revolve` is built from quarter turns: each profile segment gives 4 faces (count features with selections, not
  with `faces(...)`). `faces(s)` and `edges(s)` are counts; `select_faces`/`select_edges` are selections, `count(sel)` their size.
- `center(s)` is the centre of the bounding box, not the centroid.
- `a ~ b ± t`: `t` is absolute, in `a`'s unit, and works on numbers and vectors elementwise (`size(p) ~ [80, 50, 6] ± 1e-6`,
  `bbox(p) ~ [[0, 0, 0], [80, 50, 6]] ± 1e-6`). `volume` is exact (integrated along the exact boundary curves): about
  1e-12 relative for faces on planes, cylinders, cones, spheres and tori, so a hand-derived volume can be asserted with
  `± 1e-9 * V`; on B-spline faces it follows the face's own tolerance, so use about `1e-6 * V` there.
- A fillet removes material on a convex edge and adds it on a concave one.
- `created_by: "boolean"` selects the edges a boolean created (intersection curves); a boolean creates no faces of its own (the
  walls of a hole are faces of the tool solid, `created_by: "base"`).
- Solids may touch or overlap along faces (stacked coaxial cylinders, a box on a box, a peg flush with a plate, a tool sharing a face with the
  base): `union`, `cut` and `intersect` handle faces on the same plane, sphere, cylinder, cone or torus. Known limit: coincident faces of
  B-spline, extruded or revolved surfaces (not elementary) are not detected; such a result is right only where the neighbouring faces cross
  them transversally, else the boolean fails with `E_BOOLEAN ... unclassified regions`.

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
expr    = "for" NAME "in" range { "," NAME "in" range } "->" expr
        | "if" expr "then" expr "else" expr                 (* the else branch extends as far right as possible *)
        | pipe ;
pipe    = or { "|>" NAME [ "(" args ")" ] } ;                (* a |> f(k: v)  ==  f(a, k: v) *)
or      = and { "or" and } ;  and = not { "and" not } ;  not = "not" not | cmp ;
cmp     = range [ ("<"|"<="|">"|">="|"=="|"!=") range ] ;   (* no chains: `a < b < c` is an error, write `a < b and b < c` *)
range   = add [ ".." add ] ;                                 (* integers a .. b-1, constant bounds *)
add     = mul { ("+"|"-") mul } ;  mul = unary { ("*"|"/") unary } ;  unary = "-" unary | primary ;
primary = NUMBER [UNIT] | STRING | "true" | "false" | NAME [ "(" args ")" ] | "[" [ expr { "," expr } ] "]" | "(" expr ")" ;
args    = [ arg { "," arg } ] ;  arg = [ NAME ":" ] expr ;   (* positional first, then keywords *)
UNIT    = "mm" | "cm" | "m" | "in" | "deg" | "rad" ;
```

`if` as an operand of `or`/`and`/`+` needs parentheses. A chain of operators (`a + b + c ...`, `x |> f |> g ...`) counts as
nesting (limit 128), because the tree is as deep as the chain is long.

Vectors are lists of numbers (`[x, y, z]`, elementwise `+`/`-`, scalar `*`/`/`). `pi` is predefined (a plain number). User
functions are inlined at each call and see only their parameters and top-level names; they cannot recurse. Constant
expressions (arithmetic, logic, ranges, comprehension bounds, `sqrt abs floor sin cos min max get`) fold at lowering; only
solid-dependent work becomes graph nodes. Every solid bound by `let`/`export` gets hidden metrics nodes (faces, edges,
volume, bbox, valid) that share keys with the same calls written in the document. The op table is `fk/src/ops.rs` (`OPS`).

#### Dimensions (`src/units.rs`, checked at lowering)

A number has a dimension: exponents of length (mm) and angle (rad). Literals: `5mm 2cm 1m 3in` are lengths, `90deg 1.5rad`
angles, `5` is *plain*. `volume(x)` is mm³, `area(x)` mm², `size`/`center`/`bbox` lengths, counts plain.
- `+ - < <= > >= == !=`: equal dimensions; a plain number adopts the other side's (`5mm + 3` is a length). Otherwise
  `E_UNIT` ("cannot add length (mm) and angle (rad)") with the unit hint.
- `*` adds exponents, `/` subtracts (`mm * mm` is an area, `volume / area` a length); `sqrt` halves (odd exponents are an error).
- A parameter accepts its own dimension or a plain number. **A plain number is mm where a length is expected and radians
  where an angle is expected** (as `sin`, `cos` and `pi` already assume). Because an LLM most often means degrees, a bare
  literal beyond two turns in an angle parameter (`angle: 90`) is refused (`E_UNIT`, "write 90deg"); computed plain numbers
  (`pi / 2`, `6`) pass as radians.
- `if` branches, list elements and `~ ±` operands must unify; a list is all lengths or all angles.
- The report adds `"unit"` to a number binding with a dimension.
- A failure is reported once, at its root; an assert whose value depends on it is listed with `"blocked": true` and no
  diagnostic of its own. `fk run FILE --json --brief` leaves out the per-binding entries (exports, asserts, diagnostics, stats stay).

#### Logic

`not a`, `a and b`, `a or b`, `if c then a else b`; conditions must be bool. `a and b` is `if a then b else false` and
`a or b` is `if a then true else b`. Both branches are always lowered, so type and unit errors are found in either.
- Constant condition: folds at lowering to the chosen branch. The other branch leaves no node in the graph and an error of
  constant folding inside it (`1 / 0`) is not an error, so `if n > 0 then 1 / n else 0` is a guard.
- Run-time condition (it depends on a solid): an `If` node `[cond, then, else]`. Nodes lowered inside a branch carry
  `guards = [(cond, value)]`; the evaluator does not compute a node whose guard is not met (it is a poisoned `E_SKIP` value that
  nothing reports; `Evaluation.skipped` counts them) and `If` reads only the taken branch. Guards are part of the node key, so a
  node used inside and outside a branch exists twice and the outside one is always computed.

#### Sketches (`src/sketch.rs`)

A `Sketch` is brep's `Profile` (a plane frame, an outer loop of lines and arcs, holes) plus a flag `closed`. Placement is a
parameter of every constructor: `on: "xy" | "yz" | "zx"` (the cyclic pairs, normals +z, +x, +y) and `origin: vec3`; 2D points are
relative to it.
```
rect(w, h, at: [0, 0], on: "xy", origin: [0, 0, 0])         circle(r, at: [0, 0], on:, origin:)
polygon(points: [[x, y], ...], on:, origin:)                 (* at least 3 points *)
path(start: [x, y], on:, origin:) |> line_to([x, y]) |> arc_to([x, y], center: [x, y], dir: "ccw" | "cw") |> ... |> close()
subtract(sketch, holes)         (* holes: a closed sketch or a list; same `on` and `origin` as the outer sketch *)
extrude(sketch, h:, dir: [0, 0, 0])                          (* `dir` zero = the plane normal; h is the distance along it, may be negative *)
revolve(sketch, axis_dir: vec3, axis_origin: [0, 0, 0], angle: 2 pi)   (* axis in the sketch plane; angle in (0, 2 pi] *)
area(sketch)                                                 (* exact: loop areas with arc segments, minus holes *)
```
Why a pipe chain for paths: a path is drawn in order and each step is one plain call with keyword arguments, so no list of
mixed segment records is needed (lists hold one kind of value) and an LLM can emit it step by step. An open path (before
`close()`) can only be extended; `extrude`/`revolve`/`subtract` need a closed one. `close()` adds the line back to the start unless
the path already ends there. A full circle is a one-arc path (`arc_to` to the start point) or `circle`. Arc ends must lie on one
circle about `center` to 1e-9 relative (`E_SKETCH` lists both distances). `MakeError` from brep (self-intersecting loop, hole
outside, axis crossing the profile, ...) is `E_MAKE` with brep's message.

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
normal: vec3, direction: vec3)` returns the used edges of `s` that pass every filter (`normal`: the edge bounds a planar face whose
outward normal points that way; `direction`: the edge is straight and parallel to the vector, either sense; `[0, 0, 0]` =
any, for both). `select_edges(plate, direction: [0, 0, 1])` gives the vertical edges of a box, so its 4 corners are rounded
with one `fillet`. Full circles (cylinder rims, hole rims) have a seam: on a z-axis primitive it is a straight edge at
angle 0, the +x side, ending on the circles there. `nearest_edge` at a point on the seam is a tie (an error): query the
opposite side, e.g. `[-r, 0, z]`. `nearest_edge(s, to: p)` returns the single closest edge
(a tie is an error). `count(e)` gives the size. `fillet(s, edges: e, r)` and `chamfer(s, edges: e, d)` take a
selection of the same solid. Empty, ambiguous or foreign selections are errors whose message lists what the solid has.

### Face selections (implemented)

`select_faces(s, created_by: "any"|"base"|"boolean"|"fillet"|"chamfer", surface: "any"|"plane"|"cylinder"|"cone"|"sphere"|"torus"|"other",
normal: vec3)` returns the faces of `s` that pass every filter (`surface` is the analytic type; `other` = extrusion, revolution,
B-spline, blend surfaces; `normal` matches planar faces whose outward normal points that way, never a curved face).
`nearest_face(s, to: p)` returns the face closest to `p` (the foot of the perpendicular when it lies inside the face, else the
nearest boundary edge; a tie is an error). `count(sel)` works for edges and faces. `edges_of(faces)` is the set of edges bounding
the faces (outer and inner loops, each once) as an edge selection of the same solid, so `fillet(s, edges: edges_of(top), r)` works.
Empty, ambiguous or foreign selections are errors whose message lists what the solid has (counts by origin and by surface).
`created_by` uses the same provenance rule as edges; faces of a boolean result carry `src = input face + 1`, so only `base`
(primitives, sketches) and the blend origins distinguish faces (see Limitations).

### Geometry as text (implemented)

`fk describe FILE [--section x|y|z=V]...` prints each exported solid for a reader without images (`fk/src/describe.rs`):
faces grouped by analytic surface into features (planes with outward normal, offset, extent, area and openings;
holes, bosses, fillets, cones, spheres and tori with axis, diameter or radius, position, extent and swept angle;
how each end of a hole is closed, open or by a floor), then exact plane sections (lines, arcs, circles, loop areas).
Measured with LLM judges (Sonnet; 10 parts, a correct and a one-defect version each, 20 verdicts per form):
global metrics (volume, box, counts) 15/20 correct, 5 of 10 defects found (misplaced, mirrored and resized features
keep the volume); `describe` 20/20 and 10/10; `describe` + mid-plane sections 20/20; metrics + 4-view images 19/20
(missed a 2 mm hole shift) at 1.6x the tokens and 2.3x the time. Creating 6 parts from specs, agents with and without
`describe` were both 6/6 correct; `describe` is what lets an agent check positions and sides that a volume cannot.
`fk compare A.fk B.fk` gives the volumes of A - B and B - A (0 and 0: the same solid); it fails on solids with
tangent contact (a known kernel limit). `fk mesh FILE --out DIR` writes the exported
solids for `web/view.html`.

### Limitations

- `created_by: "boolean"` matches no face: brep gives every face of a boolean result `Origin { OP_BOOLEAN, src: input face index + 1 }`
  (`brep/src/boolean.rs:718`) while the rule for "boolean" is `src == 0` (the rule for edges, `select.rs` `born`). Faces made by `extrude`/`revolve`/primitives are `base`.
- `volume` on B-spline faces is accurate to the face's tolerance only (about 1e-6 relative), not to 1e-12.
- `area(sketch)` uses the platform `atan2` for arc sweeps (not the own math), so its last bits may differ across platforms.
- An invalid sketch (self-intersecting polygon, hole touching the outline) is only detected at `extrude`/`revolve`, because
  brep's `Profile::check` is private (`brep/src/make.rs:267`); `revolve` rejects holes (`make.rs:431`).
