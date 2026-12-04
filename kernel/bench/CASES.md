# Kernel benchmark suite

Every kernel (ours and the references) runs the same cases with the same parameters. Units: mm. Each case is
timed as the minimum and the median of `reps` runs after one warm-up run, at 1 and at 4 threads where the kernel has
a parallel switch. The reference kernels run in their own processes and are never linked into our code.

## Output

One TSV row per (kernel, case, threads), columns:

```
kernel  case  threads  reps  ms_min  ms_median  faces  tris  volume  volume_exact  area  valid  note
```

- `volume_exact`: the closed-form value where one exists (formulas below), else empty.
- `valid`: the kernel's own validity check of the result (OCCT: `BRepCheck_Analyzer.IsValid()`; Manifold: status
  OK; ours: `check::check` with 0 violations), plus a closed mesh for tessellation cases.
- `note`: `unsupported` when the kernel has no such operation; the error text when it fails.

## Cases

Primitives (time = building `count` bodies, each a separate solid):

| case | parameters | volume_exact |
|---|---|---|
| `prim_box` | count 1000, box 10 x 20 x 30 centred at the origin | 6000 |
| `prim_cyl` | count 1000, r 5, height 20, axis z, centred | π·25·20 |
| `prim_sphere` | count 1000, r 5 | 4/3·π·125 |
| `prim_cone` | count 1000, r1 5, r2 2, height 10 | π·10/3·(25+10+4) |
| `prim_torus` | count 1000, R 10, r 2 | 2π²·10·4 |

Booleans (time = the operation only, inputs prebuilt; volume_exact of the result):

| case | parameters | volume_exact |
|---|---|---|
| `bool_box_cyl` | box 20³ centred; cylinder r 4, height 30 along z, centred; A − B | 8000 − π·16·20 |
| `bool_sphere_box` | sphere r 10; box 14³ centred; A ∩ B | none (measured) |
| `bool_tee` | cylinder r 5, height 40 along x; cylinder r 5, height 40 along y; both centred; A ∪ B | 2·π·25·40 − 16/3·125 |
| `bool_torus_box` | torus R 10 r 2 axis z; box with x in [0, 20], y, z in [−20, 20]; A − B | π²·10·4 (half torus) |
| `bool_plate_N` (N = 4, 8, 16) | plate 100 x 100 x 5 centred; N² cylinders r 2, height 10 along z at x, y = −50 + (i + 0.5)·100/N; plate minus all, one tool at a time (fold) | 100·100·5 − N²·π·4·5 |
| `bool_plate_N_batch` | same, one operation with all N² tools (the kernel's multi-tool API, or a union of the tools first, timed together) | same |

Blends (time = the operation only):

| case | parameters | volume_exact |
|---|---|---|
| `fillet_box` | box 20³, all 12 edges, r 2 | (a−2r)³ + 6r(a−2r)² + 3π r²(a−2r) + 4/3·π r³, a = 20 |
| `chamfer_box` | box 20³, all 12 edges, distance 2 | (a−2d)³ + 6d(a−2d)² + 6d²(a−2d) + 2d³ = 7568 when the three chamfer planes meet in one corner point (kernels that add a corner patch differ) |
| `fillet_plate_holes` | `bool_plate_8` result, fillet the 64 top hole edges r 0.5 | none (measured) |

Import and tessellation (CATIA STEP exports listed in `BREP_STEP_LIST` or `kernel/data/catia_steps.tsv`, a local file, not committed):

| case | parameters |
|---|---|
| `step_import:<file>` | read and convert to a B-rep (time from file bytes to shapes) |
| `tess:<file>` | mesh the imported shapes, absolute chord (linear deflection) 0.01 mm, angular deflection 0.5 rad; tris = triangle count |
| `tess_sphere` | sphere r 10, chord 0.001 |

Notes:
- Tessellation outputs differ between meshers; compare time, triangle count and the measured deviation, not
  triangles alone.
