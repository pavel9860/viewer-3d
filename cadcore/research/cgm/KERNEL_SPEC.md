# Newer IR kinds (cadcore -> kernel)

cadcore emits all of these by default (kernel support confirmed 2026-11-27). The IR layout is unchanged (CGMIR v2): each
surface is `kind, id, n, f64 p[n]`.

## 9: revolution (CGM class 211)

```
p = o[3] X[3] Y[3] Z[3] k | profile
p(t, s) = o + Rot_Z(s / k) (C(t) - o)
Rot_Z turns X toward Y about the axis through o along Z: with w = C(t) - o, x = w.X, y = w.Y, z = w.Z, a = s / k:
p = o + (x cos a - y sin a) X + (x sin a + y cos a) Y + z Z
```

- `t` is the profile's own parameter, which is the **first** coordinate of the face's p-curves on this surface.
  `s` is the second coordinate.
- The profile is `p[13]` followed by its data:
  - `1, pcurve`: an IR p-curve index. C is that p-curve evaluated on its surface (like the extrusion's profile).
  - `2, o[3], d[3]`: a 3D line, C(t) = o + t d.
  - `3, degree, nk, knots[nk], np, rational, poles[np][3], weights[np if rational]`: a 3D B-spline. The
    knots are expanded (already repeated by multiplicity).
- Evidence (research scripts, ground truth = CATIA's stored tessellation):
  - The axis is Z. On CAAGsiStartVolume, 288 stored vertices lie on the surface with axis Z and none with
    axis X or Y.
  - The rotation from the profile equals s / k, in the X→Y sense. On PINZA_DERECHA, the stored vertices
    cover 0.0067..1.7568 rad against s/k = 0..1.7568. Cilindro Cabeca, Tibia and assembly A part-8568 agree.
  - On hair-dryer, the shared edges between pairs of 211 surfaces agree to 2.5e-14.
  - Every partial turn in the corpus starts at a multiple of 2π (or at 0). An origin offset is therefore
    indistinguishable from the data, and it does not affect full turns.

## 10: fillet (CGM class 216, rolling ball)

```
p = n | knots[n] | P[n][10] | D1[n][10] | D2[n][10] | u0 u1 v0 v1
section(u): 10 values (p1[3] p2[3] c[3] th) interpolated by the C2 quintic Hermite of P, D1, D2 over the
            knots, the same basis as PcHermite (h0..h5 in cgm.rs PCurve::uv)
p(u, v) = c + (sin(th - f) (p1 - c) + sin f (p2 - c)) / sin th,   f = th (v - v0) / (v1 - v0)
```

- p1 and p2 are the contact points and c is the centre; |p1 - c| = |p2 - c| = r. th is the arc angle.
- v = v0 is on p1 and v = v1 is on p2. cadcore writes (v0, v1) = (0, rho), rho the fillet's v scale (the radius on
  constant fillets; FINDINGS.md, Status 2026-12-07). A face may reach past them (v < 0 or v > rho, up to 2 rho in the
  corpus): the formula then gives the same circle's extension, which the kernel should evaluate.
- The face's p-curves are on a 241 carrier, whose parameters are the fillet's (cadcore resolves carriers).
- Evidence:
  - On plug.CATPart, every fillet has between 93 and 109 stored vertices on its surface (tolerance 1e-4 of
    the part's size).
  - Fillet points along each constant-v edge lie on the neighbouring plane or cylinder within 3.8e-6, and
    the swapped orientation (1 - v) fails.
  - Between knots, |p1 - c| and |p2 - c| agree, and the p1-c-p2 angle matches th, to 1.6e-5.
- f is linear in v: on 3 fillets whose faces cross v (2 variable-radius fillets of a 2011Spring part, one V5R12 fillet),
  the neighbouring faces' points lie on the section circle at angle th v / rho (ratio 1.000 to 3 decimals).

## P-curve kind 4: B-spline (CGM class 170, compact code 33)

```
p = degree nk | knots[nk] | np rational | poles[np][2] | weights[np if rational]
(u, v)(t) = sum_i N_i,degree(t) P_i        (rational: sum w_i N_i P_i / sum w_i N_i)
```

- The knots are expanded (already repeated by multiplicity), so nk = np + degree + 1. Every corpus
  instance is non-rational. The flag is there so the layout matches the 3D B-spline profile of kind 9.
- t is the knot parameter. Coedge ranges lie in [knots[degree], knots[nk - degree - 1]], which need
  not start at 0. 59 coedges go past it by less than 1e-3 of the range (vertex tolerance), so
  evaluate slightly past the ends by extending the end spans, not by clamping.
- Revolution (kind 9) profiles of form 1 may now point at a kind-4 p-curve.
- Evidence: on 34 parts, edges whose other coedge decodes meet within 3.3e-15 of the part size (one
  edge excepted, an open line-parameter case in cadcore; FINDINGS.md).

## 11: ruled two-curve surface (CGM class 243, and 251 through its 243)

```
p = n | knots[n] | P[n][6] | D1[n][6] | D2[n][6] | u0 u1 v0 v1
(A, B)(u): the 6 values (A[3] B[3]) by the C2 quintic Hermite of P, D1, D2 over the knots (as kind 10)
p(u, v) = A(u) + v (B(u) - A(u))
```

- The face p-curves use these (u, v) directly. v often runs past [0, 1] (boxes [-1, 2], [-2, 2],
  [-4.5, 1]), so the surface extends linearly.
- Evidence: stored-mesh vertices lie on these surfaces (6 parts, ground truth = CATIA's stored
  tessellation); p-curve line ends land on stored vertices within 2e-8; coedges meet their
  neighbours within 1.1e-7 (4 parts, all three stored forms).

## 12: extrusion of a 3D curve (CGM class 210 whose profile is a 3D curve)

```
p = d[3] | profile          p(u, v) = C(u) + v d
```

- profile: as kind 9's, form 2 (3D line) or form 3 (3D B-spline, knots expanded); u is the curve's
  parameter (the knot parameter for form 3).
- Evidence: on assembly A part-9e0a, 398 of 401 coedges meet their neighbours within 1e-4. The other 3 have
  vertex parameters that come through an edge-curve table map (map 5) and are off; that is open in
  cadcore, not in the surface.

## P-curve kind 5: expression (CGM class 155)

```
p = t0 t1 a b | node(u) | node(v)
node = code nvals vals[nvals] nkids node[nkids]
```

(u, v)(t) are the two expressions. Leaves read the curve parameter t:

| code | vals | kids | value |
|---|---|---|---|
| 1 | 3 | 0 | v0 + v1 t + v2 t^2 |
| 2 | 4 | 0 | v3 + v0 cos(v1 - v2 t) |
| 3 | 0 | 2 | k0 / k1 |
| 4 | 3 | n | v0 k0 + v1 k1 + v2 (n = 2 in the corpus) |
| 7 | 5 | 0 | v4 + v0 atan(v1 cos(v2 t + v3)) |

- t0 t1 is the curve's range (coedge ranges lie in it). a b are kept as stored (not used).
- Evidence: on all 35 parts that have them, the 816 checkable coedges on these curves meet their
  neighbours within 9.5e-6 of the part size; sphere curves match the projected neighbour edges;
  stored-mesh vertices lie on them (cadcore FINDINGS.md).

## Surface kind 13: affine copy (CGM compact code 61)

```
p = base M[9] d[3]        point = M base(u, v) + d   (M row by row)
```

`base` is a surface index; the parameters are the base's. The kernel evaluates it (`CgmAffine` in `kernel/brep/src/cgm.rs`,
M row by row, exact derivatives). Copies of ruled surfaces (243) are written as the moved
surface (kind 11) and need nothing new. Open point: whether the stored matrix is row or column major (the off-diagonal
ones of the corpus are symmetric).

# Proposed (2026-12-06; not implemented, the kernel session decides)

Four IR additions the decoder has evidence for. Nothing is written until the kernel agrees; until then the faces are
written as before (tori), or skipped with the reason (bent planes, extrusions of hyperbolas).

## P1. Edge tolerance (needs a layout change)

Kernel decision (2026-12-07, implemented in the kernel's reader): no version change. After `skipped` an optional tagged
section `"TOLS"`, `u32 n`, `{ u32 edge, f64 tol }[n]`, edges strictly increasing, tol finite >= 0; nothing may follow it.
An IR without it is unchanged v2. cadcore's v2 reader must accept the section before cadcore writes it.

- Field: `f64 tol` per edge, the largest tolerance of the edge curve's map records (the f64 after `a0 a1` in every
  191-193 record; 0 for edges without an edge curve).
- Position: a table after `skipped`: `u32 n, { u32 edge, f64 tol }[n]`, listing edges with tol > 0 only. cadcore's v2 reader rejects trailing bytes, so the magic's version byte goes to 4
  ("v2 with tolerances"; 3 stays the 3D-geometry proposal below). cadcore writes v2 when n = 0.
- Kernel use: a face whose p-curve image is off its partner by up to `tol` is consistent (no "boundary off the shared
  edge points"); tolerant strips narrower than tol are real geometry.
- Evidence: 2015Fall part, 30 faces (57 messages): interior deviation equals the stored tolerance (0.040-0.057);
  another part 5 faces, stored 0.0048. Bent planes (code 60, below): on all 20 records the partner coedges' deviation
  from the decoded surface equals the stored tolerance of their edge curve (7e-6, 2.5e-5, 1.4e-4, 3.1e-4, 3.8e-4; plane
  lines 1e-14).

## P2. Torus parameter scales (no layout change)

Kernel decision (2026-12-07, implemented): accepted as below; the kernel reads su sv when n = 16.

- Surface kind 4 with n = 16: `o X Y Z R r su sv`, a = u / su, b = v / sv (n = 14 stays a = u / R, b = v / r).
- The kernel's reader accepts n >= 14 today (`need(14)`) and would ignore su sv: it must read them before cadcore writes them.
- cadcore writes n = 16 only when (su, sv) != (R, r): the 56 carriers of offset surfaces (CGM 204 field 22-23); they are
  written now as the offset of the base (same surface, checked point for point to 5e-8), with a warning.

## P3. Plane bent about its normal (CGM compact code 60; new surface kind 14)

```
p = base | A[12] | B[12] | R          A, B: X[3] Y[3] Z[3] o[3], applied as o + x X + y Y + z Z
q = A(base(u, v)); rho = hypot(q.x, q.y), phi = atan2(q.y, q.x); p = B(rho, R phi, q.z)
```

- The face's (u, v) are those of the bent shape in the base plane's parameters; the point is the unbent one (a sheet-metal
  bend's flat pattern): A moves the base into the bend frame (axis = its z, through its origin), the polar map unrolls
  radius rho at angle phi to (rho, R phi), B places the result. R is the stored neutral radius (11 in all records).
- Evidence (no stored tessellation: all 36 faces are in bodies CATIA does not show): grammar consumed exactly on all 20
  records (2 parts, 2015Fall); every partner coedge (plane lines, NURBS lines, Hermite p-curves on offsets) lies on the
  decoded surface within its edge's stored tolerance (P1). The constants pi, 1, 2, pi, 1 and the four ints 1 are the same
  in all records; their role is not established, so cadcore would require them as stored.

Kernel decision (2026-12-07, implemented): accepted as below; `p` is 26 values (base index, A, B, R), R nonzero, any
other count is an error. The kernel reads and evaluates it (exact derivatives); the IR writer never writes it (a kernel
surface without a closed form is fitted by a B-spline, as for kind 13).

## P4. Hyperbola p-curve (CGM 154 / compact code 28; new p-curve kind 6)

```
p = c[2] X[2] Y[2] a b        (u, v) = c + a sqrt(1 + (t / b)^2) X + t Y
```

- Now written as a rational quadratic (exact; coedge parameters mapped to its parameter). That fails for extrusions of a
  hyperbola (26 faces, 7 parts): their face p-curves (Hermite, oblique lines) use the hyperbola's own t, so the profile
  must keep it. With kind 6 both are written directly.
- Evidence: CATIA's stored tessellation, see FINDINGS.md (Status 2026-12-06).

Kernel decision (2026-12-07, implemented): accepted as below; 8 values, b nonzero, any other count is an error.

# IR v3 (proposal): 3D vertices, 3D edge curves, optional p-curves

Not implemented. Why: STEP, IGES, SAT, Parasolid and OCCT BREP give edges as 3D curves between 3D vertices; p-curves
are optional (STEP: `PCURVE` in 246 of 555 corpus files; Parasolid: none; 3DM and OCCT BREP: both).
The v2 IR has only p-curves and a vertex count. Backward compatible: a model without 3D geometry is
written as v2, byte for byte as now; a v3 reader reads v2; a v2 reader rejects v3 by its magic.

## File layout

Magic `"CGMIR\0\0\3"`, then the v2 body unchanged (counts, surfaces, pcurves, edges, coedges, loops,
faces, shells, bodies, skipped), then the extension, so the v2 prefix parses the same:

```
u32 ncurves, u32 nvertices
curves   { u32 kind id n, f64 p[n] }
vertices { f64 x y z }[nvertices]                      one per vertex index of the edges
edgegeo  { u32 curve, f64 t0 t1, i32 sense }[nedges]   in edge order; curve = 0xffffffff: none
```

- `coedges.pcurve = 0xffffffff`: the coedge has no p-curve. The kernel takes its parameter range from the
  edge (t0, t1 in the edge curve's parameter; sense as in v2) and projects the 3D curve onto the face's
  surface (closest point on the surface kind, tracked along the curve; seam and pole handling as for
  p-curves). A coedge with a p-curve keeps v2 semantics; the 3D curve then only serves as the shared
  geometry of the edge (the kernel compares the two).
- An edge with `curve = none` and v0 == v1 is a degenerate (point) edge (poles of spheres and cones).
- `sense` of an edge: +1 the curve runs from v0 to v1 (t0 at v0), -1 it is reversed (t0 at v1).
- Coedge `sense` and loop order are as in v2.

## 3D curve kinds

```
1 line      o[3] d[3]                       p = o + t d
2 circle    c[3] X[3] Y[3] r                p = c + r (cos(t) X + sin(t) Y)        t in radians
3 ellipse   c[3] X[3] Y[3] a b              p = c + a cos(t) X + b sin(t) Y
4 nurbs     degree nk knots[nk] np rational poles[np][3] [weights[np]]            knots expanded
5 polyline  n points[n][3]                  t = index (linear in between)
```

Parabolas and hyperbolas are written as rational quadratics (kind 4), exactly. Offset curves and curves
the format defines by a procedure are sampled to kind 5 or 4 and reported in `warnings`.

## Surfaces from STEP / IGES (no new kind needed)

- STEP cylinder, cone, sphere and torus use angle parameters: kind 2 with su = 1, kind 3 with k = 1, kind 4
  as is; the STEP cone's v (along the axis) becomes the generatrix parameter, v' = v / cos(a) (the
  decoder converts any given p-curves).
- `SURFACE_OF_REVOLUTION` and `SURFACE_OF_LINEAR_EXTRUSION` map to kinds 9 and 12; their 3D profile curves
  (circle, ellipse, B-spline) become profile form 3 (NURBS, exact for conics). `OFFSET_SURFACE` to kind 8.
- IGES 128 / 120 / 122 / 190 to 198 and the OCCT, SAT, Parasolid analytic surfaces map the same way. Surfaces
  with no kind (bounded composite surfaces, swept surfaces by guide) are skipped with the reason.

Who needs it and what is missing: `kernel/DECODING_NEEDS.md`. STEP is read in the kernel and does not use v3.
