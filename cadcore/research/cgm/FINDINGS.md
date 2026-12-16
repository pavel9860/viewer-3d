# CGMGeom decode — findings so far (paused 2026-11-23)
Prototypes copied (uncommitted) to cadcore/research/cgm/spike/.
Framing (verified corpus-wide, 1,534 streams):
- varint dialect V5R8–R19 (480): header `01|u32 len, u32 strlen+ver, root-id varints, 17 xx`; dir `e5 0d 06 01 00 u32 level u32 size`;
  record `e5 0d|0f fl u16 type u32 len u32 id [i16 if 0f] body[len]`; chains exactly to dir size; then trailer (tolerances, levels). Big-endian variant: lead byte 00 (CXR6 Unix, 2 files).
- compact dialect 2009Fall+ (1,022): dir `a8 06 7a u32 level u32 size`; record `m fl type8 len id`, m high nibble b→len 1B, a→len 4B; low nibble = lenw+idw. Type byte is per-file (not global); body int/double compression differs 2009Fall (old varints) / 2011 / 2012+. Not decoded yet.
- fixed dialect CXR4/5, CGA-V2R4 (30): `u32 id, u16 type, b3 00, u32 0, u32 len, body`, fixed-width fields.
Varint ints: byte>=0x80 → value&0x7f; else bits3–6 = presence mask of bytes 0–3 (`30 84 02`=0x028400). R8–R10/CXR: some counts are raw i32.
Every record body starts with a ref list (count + refs); all refs resolve.
Types (varint dialect): 500 body→525→513→520 shell→512 face(surface, loops 521)→521 loop = (pcurve, edge511)* + surface + i16 senses;
511 edge = [edgecurve 191/192/193, v0, v1, pt14, pt14]+flag; 510 vertex→13→14 (point on curves: n×(f64 param,i32)), 10 3D point, 12 point on surface.
Surfaces: 200 plane (origin,U,V,2 scales,uv box; 6-bit zero-mask form when len%8==1), 201 cylinder (o,X,Y,r,u0,u1,v0,v1,s1,s2[,x]; u=arc length, θ=u/r), 204 sphere?, 202/203 cone/torus?, 212/214/216/231/241/242/244 TBD.
P-curves: 150 line (o2,d2,t0,t1; old form 8 doubles), 151 circle (c2, 2×i32, r, t0, t1, scale, offset; θ=(t-off)/(r·s)), 160 nurbs TBD.
Edge curve 192 payload: varint n, i16 flags, [t0,t1,tol], per extra pcurve: flag1 identity [b0,b1,tol], flag2 linear [b0,b1,s,off] (t0=s·t1+off), flag4 table [b0,b1, N, N params, N params]; then [c0,c1,tol]+4 bytes — parser still fails on many (ecfail).
B-rep-only parts: 319 (cadcli): 227 varint, 56 compact, 30 fixed, 6 no CGM stream.
Next: finish 192/193 grammar, remaining surfaces/pcurves, then C++ module + cadcli + kernel import.

## Status 2026-11-23 (second pass)
Implemented: cadcore `src/formats/catia/cgm.{hpp,cpp}` (location, framing varint+compact),
`cgm_model.{hpp,cpp}` (varint-dialect decode to the flat IR; grammar in its header), `cadcli cgm`;
kernel `cgmir/src/cgm.rs`, `cgm_mesh.rs`, bin `cgm` (`cli/src/bin/cgm.rs`). Check: `research/cgm/compare_tess.py`.
Facts established (corpus-verified):
- Edge-curve maps (191/192/193): all 71,407 parse exactly; maps nest.
- Cylinder/sphere/torus/circle parameters are arc lengths; the trailing "offset" double is only a
  reference parameter (0 mismatches over all old-dialect vertices).
- 160 = C2 quintic Hermite p-curve; 231 = NURBS surface; 212/241 resolve to their carrier.
- Loop: senses at i16 index 3+3j; the stored senses chain up to one global sign per loop.
- Orientation: outward normal = -(shell sense) * (Su x Sv); the face record's i16 does not enter.
Results vs CATIA's stored tessellation (old dialect, parts with all faces decoded): 150/192 closed
and within 1% volume, 16 more within 5%.
Open: which body CATIA shows (needs the feature tree -> CGM body link; header roots only partly
identify it); surfaces 202, 210, 211, 214, 216 (fillet), 242, 244; p-curves 152, 155, 170;
compact dialect bodies (56 B-rep-only parts); fixed dialect framing (30); sheet-only parts.

## Status 2026-11-25
- Shown bodies: the part's CATSeeBodyCont (u32-counted id lists, 3 or 5 lists in all 1,500 parts
  that have one) lists the CGM bodies CATIA displays: lists 0 and 1 (5-list form: origin planes +
  results in list 0; 3-list form: results in list 1, planes in list 2). IR v2 has a body table
  (bodies share unchanged shells across versions).
- Shown bodies, corrected 2026-12-16 (494 CATParts with a stored tessellation and a B-rep, area of the displayed shells against the
  stored mesh, within 5 %: 471 with lists 0 and 1 and no reference planes, 489 with the rule below): CATIA displays the solids AND the sheets
  of the bodies in lists 0, 1 and 2 (3-list form: list 1 solids, list 2 sheets; 5-list form: list 0); lists 3 and 4 and bodies only named
  by the header roots are history. Reference planes (origin planes, axis-system planes: sheets of plane faces 1e6 to 2e7 across, always
  listed) are not drawn. The 5 left are not shown-body cases: two have
  faces the decoder skips (14 and 2: 22 % under, none meshed), one is too large to mesh here (202 solids), one agrees at a finer sag
  (area 201884 at 1e-4 of the diagonal against the stored 201921; 190885 at 1e-3: the thread ripples are under the sag), one has a
  stored mesh of 272 triangles (exact area 58.3, stored 54.5: the stored mesh is the coarse one). Implemented as
  `cgmir::cgm_mesh::displayed_shells`.
- New surfaces: cone 202 (angle u/su, slant v), extrusion 210 (profile p-curve + direction),
  offset 214 (refs[1] base + d along unit(Su x Sv); all 614 checked points), 242/244 carriers.
- Compact dialect: type codes are one fixed enumeration (cgm.cpp compact_class). 2009Fall bodies
  keep varint reference lists but pack scalars (ints as (v << 2) | 1 bytes, masked doubles);
  2011+ pack further. Not decoded.
- vs stored tessellation (old dialect): 171 of 192 fully decoded parts closed and within 1%.
- B-rep-only: 134 closed solids, 21 open (216 fillet, 155 composite p-curve, 211, 251, 152, 170),
  71 without a solid (surface parts; sheets not shown), 90 not meshed (compact dialect 55, fixed
  dialect 28, no CGM stream located 5, damaged store 2).

## Compact dialect bodies (2011+), in progress
Spike: `spike/cpt.py` (records, ids), `cgraph.py` (reference graph), `pairs.py` / `pairs2.py`
(old <-> compact record pairs of the same part saved by two releases).
- Signed integer (ids, references, small fields): first byte b, low 2 bits:
  01 -> +(b >> 2); 11 -> -((b >> 2) + 1); 00 -> (b >> 2) bytes follow, little-endian, positive;
  10 -> the same, negative (-v - 1).
- Record ids: the id field holds the delta from the previous record's id (1 = `05`); monotone in
  940 of 957 streams (17 to check); 91 id fields carry extra bytes after the delta.
- References: the signed difference self - target (`03` = next record, `05` = previous).
- Variable-length reference lists keep a varint count (0x80 | n); fixed-arity records omit it.
- Two families. Levels 79/80 (2011Spring): ids equal the old releases' ids, so 14 parts pair
  record by record with their V5R15-R17 saves (`pairs.pkl`). Levels 74-78, 81 (2012-2017, all of the
  user's own parts): ids renumbered and records reordered, pairing needs content matching.
- 2011Spring findings: edge (94) = v0, v1, p0, p1 references + flag (its edge curve is dropped;
  the edge curve (36) gains a reference to its edge after its p-curve list); vertex (93) = one
  reference + flag; point (6) = count + references, then per curve f64 parameter and a small int
  (the old i32); line p-curve (24) = surface reference, form int (0 general: 6 f64; 1 vertical:
  x t0 t1; 2 horizontal: y t0 t1); edge-curve maps: flag as small int, zero tolerances and the
  4 closing bytes dropped.
- 2012+: line p-curves use other form codes (1, 2, 8, 13, 72, 136, ...) with 0-5 f64; point
  parameters that equal a curve end become 1-byte codes (0x84 / 0x88 seen).
- 2012+ pairing by content (`spike/pairs3.py`: a compact record is the old record of the same
  class whose 8-byte doubles it contains): of the 7 parts saved both ways, 6 have both files here,
  giving 4,174 line p-curves, 1,215 planes, 615 cylinders, 386 Hermite p-curves (points and
  topology carry no doubles; they must pair through references next).
- 2012+ line p-curve (24) after its surface reference: a flag byte. Bit 0: d = (0, 1), stores
  o.x t0 t1 (o.y = 0); bit 1: d = (1, 0), stores o.y t0 t1 (o.x = 0); bit 6: d = (0, -1);
  bit 7: d = (-1, 0); bit 3: symmetric range, only t0 stored (t1 = -t0); with no direction bit
  the direction is stored. Bits 2 and 4 make values derived, not stored (form 6 keeps only the
  range length pi/4; form 17 stores 1.646, 2.646 for o.y 1.646, range [0, 0.785]); not solved.

## Status 2026-11-25 (compact bodies, 2011Spring family decoded)
Implemented: `cgm_compact.{hpp,cpp}` (compact record -> canonical varint-dialect record; grammar in
its header), `compact_layout`, compact ids delta-decoded in `frame`, `Stream.features`; the decoder
runs unchanged on canonical records. Reference transcoder: `spike/c11.py`.
- The stream header's bytes after the second version string are per-file features, not the
  directory level: `bf 77`, `b5 77`, `b5 75` (2011Spring), `06 b5 75 ..` (2011Fall), `08 b5 75 ..`
  (2012-2022, GUIDs follow). Byte 0 bit 3: small integers as compact signed integers (else raw
  i16 / i32 of the varint dialect); byte 1 bit 1: edges drop their edge-curve reference.
- Only `bf 77` parts have old twins (14, id-paired): every paired record of the decoded classes
  transcodes byte-exact (topology, points, edge curves, lines, circles, Hermite, planes,
  cylinders, cones, spheres, tori). `b5 75` / `b5 77`: grammar-exact over the corpus.
- Class codes (from reference arity vs the old classes): 2 = 10, 4 = 12, 14 = 100, 26 = 152,
  29 = 155, 35 = 191 (not 193), 37 = 193, 41 = 202, 44 = 210, 45 = 211, 46 = 212, 48 = 214,
  50 = 216, 52 = 231, 55 = 241, 56 = 242, 57 = 243, 59 = 244, 64 = 251.
- Knot vectors: deg, n, form byte (4: field x = 0; 0: x follows), knots, 1 = standard
  multiplicities (ends deg + 1, interior deg - 2: holds for every NURBS of degree 3 and 5 and the
  quintic Hermite curves). NURBS: then rational, poles, weights, a 152/154-byte block.
- Objects of one class can use two layouts in one file (circles with / without the two i32;
  edge-curve map 1 with / without its identity range): the record length decides, exactly one
  layout fits every instance. Edge curves may list their curves twice (A B A B, header 08, 264
  records): the second copy shares the maps. Loop blocks follow any non-zero closing i16 (1 in
  compact streams, 3 in the varint dialect).
- Results (292 2011Spring compact parts): 82,509 of 86,340 faces decode (95.6%); the rest are
  classes the varint-dialect decoder lacks too (216, 211, 243 surfaces; 152, 155, 170 p-curves;
  codes 33, 28, 22, 16). vs stored tessellation: 209 complete parts, 120 closed within 1%, 54 more
  within 5%. Old dialect unchanged (172 closed within 1% of 218 complete).
- Compact integer, corrected: first byte b, low bits 00/10: n = bits 2-3 bytes follow and b's high
  nibble tops the value (v = (b >> 4) << 8n | bytes). The old reading (n = b >> 2) only held for
  b < 0x10; the 2-byte plane headers (`b4 d4`, `e4 59`, `d4 ed`, ...) are this form.
- 2012+ (`08 b5 75`) decoded (cgm_compact.hpp has the grammar): topology as 2011 with compact
  integers and the edge-curve reference kept; values that equal parameters of other records are
  omitted, resolved in passes (surface boxes, p-curve ranges, edge-curve ranges, points).
  Verified by closure on the first streams: every p-curve pair of an edge curve meets in 3D (2,058
  checks, 0 apart) and every vertex parameter lands on all its curves (1,386 checks, 0 apart).
  - plane: compact-integer header v (bits above) then the stored doubles.
  - line: flag byte (directions in bits 0, 1, 6, 7; +directions store [c, t0, t1], bit 4: c = box
    start of the other parameter, bit 2: t0 = box start, bit 3: t1 = box end or -t0; -directions and
    general lines store the range first, then o (and d)).
  - edge curve: byte 0x80 | maps << 2 | bit 0 / bit 1: the closing range's start / end equal the first range's;
    for one curve with map 0 or 1 the first range is the p-curve's own range.
  - point: code byte; bit 7: refs 0 and 1 share the parameter; bits 2-3: refs[0] at the start (2)
    or end (1) of its edge curve's range, or a stored f64 (0). The other refs' fields are skipped
    (their parameters follow from the edge-curve maps); the trailing int's presence depends on the
    curve classes (not needed by the decoder).
  - knot vectors: form-byte bit 3 omits the multiplicity byte (standard multiplicities).
  - surface boxes: cylinder u0 u1 v0 v1; cone the same after its scalars; sphere and torus store
    angles (scaled by r / R to the arc-length parameters); NURBS knot ends; carriers their first
    reference's, offsets their base's; extrusions u = the profile's range, v from the payload.
- Edge-curve byte x = 0x80 | map count << 2 | closing bits (no separate count in 2012+).
- Open (2012+): classes 152,
  155, 251 and code 16 (as in the varint dialect), the meaning of line bit 5 on +directions.
- 2012+ fixes found by meshing (an edge's coedges / loops in UV, not covered by the closure checks):
  map-1 edge curves with two curves take b0 / b1 from a0 / a1 by the x bits (the single-curve rule
  applies only to one-curve edge curves); point start / end codes use the edge curve's range, or the
  first curve's range when that is the infinite default; points keep every ref whose code is start
  / end; general and -direction lines: bit 2 = range derived (stored: origin [and direction]), bits
  4 / 5 = origin on the box start / end of the other parameter.
- Results 2012+ (657 streams, vs stored tessellation): 514 parts fully decoded; 187 closed within
  1%, 128 more within 5%, 199 off. Open lead: a full circle split into two edges on one edge curve,
  where an "end" code resolves to the full range end for the first half. 2011Spring and the varint
  dialect unchanged (120 / 172 within 1%).
- B-rep-only compact parts (55): the 14 of the 2011Spring family decode completely but hold no solid
  (9 only the origin planes, the rest sheets); the 30 of 2012+ decode (meshes as above); 11 are 2009Fall (bodies not decoded).
- Points (14), all dialects: per curve (f64 offset, i32 segment number). The parameter is the start of
  that segment plus the offset; on a Hermite p-curve segment s starts at knot[s + x - 1], x being the
  knot vector's third int (0, or negative on curves trimmed from a longer one: -7 seen), and an edge
  curve's parameter is its first curve's. Segment 1 on every other curve. Ignoring the segment cut
  Hermite edges short (40 of 148 stored vertices off the surfaces on one part, hex-nut chamfers on
  others). Corpus vs stored tessellation: within 1% 484 -> 501, off 240 -> 226, open edges -1348;
  31 partial parts gain open edges while their stored vertices now lie on the surfaces (mesher).
- Volume vs stored tessellation is biased by CATIA's coarse mesh (a 10-gon around a cylinder: +6.9%;
  thin walls: up to 10%). Stored vertices lying on the decoded surfaces is the sharper check: of 49
  meshing 2011Spring parts marked off, 40 had every stored vertex on the surfaces.

## 2011Fall compact layout (feature bytes 06 b5 75)
- The 2011Spring body grammar, with compact integers and edges keeping their edge-curve reference;
  no derived values (those start with 08, 2012+). Of the 8 layout combinations, only this one decodes
  any face: all faces of the 4 distinct parts (8 files) decode, with no skipped records.
- vs stored tessellation: all 4 are closed (no open edges), and every stored vertex is within 1.4e-4 of
  our mesh (well under 1e-3 of the diagonal). The volume differences (0.02% to 3.4%) come from
  CATIA's coarse stored mesh.

## 2009Fall compact layout (directory levels 83-85)
- Bodies use the varint dialect's grammar: references are varint counts and absolute varint ids.
  Header feature byte 0 is `0b` (bit 3: scalar integers as compact signed integers) or `01` (raw
  i16 / i32, as in the varint dialect). This is the same bit as in 2011Spring. 63 of 65 parts are
  `0b`; 2 are `01`. The ±1 sequences of shells and loops are raw i16 in both forms.
- Class differences from the varint dialect:
  - Lines take an int form (0 general, 1 / 2 axis-parallel, as in 2011Spring).
  - Hermite curves: after the value count, compact streams repeat the knot vector's fifth field. That
    field is b, the number of knots before parameter 0. After t0 t1 comes an int −2.
  - Edge curves end with an i32. Edge curves that list their curves twice (A B A B) add two ints
    (not decoded).
  - Loops always carry the closing int c; c ≠ 0 adds the 73-byte block (4 f64, 4 ints, u8, 24 bytes).
- Every record of the corpus's 65 2009Fall parts (219,050) is consumed exactly by this grammar.
  Records of 4 parts saved by V5R10 / V5R17 show the same structure. The twins were edited between
  saves, so their doubles differ in low bits and pairing is not byte-exact.
- Results: 9,955 of 11,107 faces decode. The rest are classes not decoded in any dialect (211, 216,
  251, code 33). vs stored tessellation: 41 complete parts (25 within 1%, 9 within 5%), 13 partial,
  11 without a stored mesh. On 39 parts every stored vertex lies on our surfaces. Polia inferior's far
  vertices lie on its 6 skipped fillet (216) faces.

## Classes 211 (revolution) and 216 (fillet) — decoded, pending kernel support (KERNEL_SPEC.md)
- 211: refs the profile (edge curve, p-curve, 100 3D line or 130 3D B-spline). Then o X Y Z (12 f64), box
  (4 f64), two ints, k, 3 f64, int, f64. The last f64 is the middle of the s range, where full turns are
  split into two faces. p(t, s) = o + Rot_Z(s/k)(C(t) - o).
- 216: int n, knot vector (degree 5), n sections of 10 values (p1, p2, centre, angle) with their first and
  second derivatives, then a tail starting with the box u0 u1 v0 v1. The face is the circular arc p1→p2
  around the centre; v = v0 is at p1 and v = v1 is at p2.
- Knot vectors in all compact layouts may list their multiplicities. In raw-integer streams the list
  follows a 0 byte; in compact streams it follows directly; a 1 byte means standard multiplicities.
- 130 (3D B-spline curve, varint): knot vector, i16 rational, poles[3], [weights], tail. 100 (3D line):
  o d, 1.0, t0 t1.
- 170 = compact code 33 (B-spline p-curve, non-rational, 2D poles). Varint dialect: refs, i16 0, knot
  vector, poles, tail i16 1, i16 b (n - 1 in 492 of 495), f64 0 L s 0, u8 c. 2009Fall and 2011Spring
  add a closing int -2 (and c != 0 adds a few bytes, 3 records, kept raw). 2012+ packs it as form
  byte 0x1e, f64 L (= the knot range's length), knot vector, poles; the tail is implied. All 31,249
  code-33 records of the corpus fit (30,732 packed, 495 2011Spring, 22 2009Fall), plus the 24 varint
  ones. Edge-curve maps use the knot parameter (asma part-8568: map ranges equal the knot ranges).
- Point parameters on B-splines are offsets within a knot segment, and segment 1 starts at the first
  knot (or knot x + 1 when the knot vector's x field is set, as for Hermite curves), not at 0: on assembly A
  part-8568, 1,054 of 1,685 B-spline coedges fell outside their knots with a 0 start. With the rule,
  31,417 of 31,500 coedges lie in their knot ranges. 59 of the rest are past it by less than 1e-3 of
  the range (vertex tolerance). 24 in two wheel part parts come from line edge curves with a map 3,
  where a stored point parameter 3.0 lies on a line whose range is [-19.09, -16.09]: it reads as an
  offset from the range start, unlike the 98k+ absolute cases in the varint dialect (open).
- 3D check (indicator): on edges with a second, decodable p-curve, the two curves meet within 3.3e-15
  of the part size, except that one wheel part edge.
- 243 = two 3D curves A, B as one C2 quintic Hermite of 6 values (A[3] B[3]): the 216 layout with
  6 values per section (int n, knot vector of degree 5, P D1 D2 [n][6], box u0 u1 v0 v1, 0, ~1).
  The surface is ruled, p(u, v) = A(u) + v (B(u) - A(u)): it puts about twice as many stored-mesh
  vertices on the surfaces as reading B as a direction (6 parts, ground truth = CATIA's stored
  tessellation), and no 243 has zero hits. v boxes run past [0, 1] ([-1, 2], [-2, 2], [-4.5, 1]).
- 251 = refs (243, guide p-curve), int 1, f64 t0 t1 (the guide's range or the 243's knot range), 0,
  1, then a few ints and optional end data (point + direction, 6 f64; not decoded). Its faces'
  p-curves use the 243's own (u, v): p-curve line ends land on stored-mesh vertices within 2e-8 with
  u taken as is (4 parts), not with u shifted by t0. Compact layouts keep 251's body as written.
- Results (243 / 251 as IR kind 11, [newer kinds, now always emitted] only): all 765 243 and 793 251 records of the 40
  parts that have them transcode; with [newer kinds, now always emitted] no face is skipped for them. Coedges on them meet
  their neighbours within 1.1e-7 (4 parts). Default 477,491 -> 477,502 (11 faces in Guntle whose
  p-curves needed the 251 box); [newer kinds, now always emitted] 484,640 -> 485,920 faces, complete parts 1,062 -> 1,088.
  No part loses faces. One Guntle edge (sphere / cone, 2.9e-3) is as at HEAD.
- 2017Fall+ loop blocks (521, closing c != 0) omit the 4 ints: 4 f64, u8, 24 bytes (6 f32) follow the
  closing int (the record length decides; 2014/2015 streams keep the ints, mostly 1 1 1 1). 2018Fall+
  Hermite curves (160) end with a byte 0 after the closing -2 (all 1,281 instances in 5 parts).
- Fillets (216) give their carriers (241) the fillet's box u0 u1 v0 v1 (as 243 does for 251).
- Code 22 = class 130 (3D B-spline curve, no references): knot vector, int rational, poles[3],
  [weights], the 170 tail. It is the profile of extrusions (210) in 2015Fall parts; those emit as
  IR kind 12 (d[3] | profile, [newer kinds, now always emitted]). Unbounded extrusions (stored v range the infinite
  default) have no established v start: v = 0 (the profile) fits parts 32.x.x (edges within 8e-6) but
  not assembly A part-9e0a (offsets about 1 along d), so no box is set and derived values on them stay
  unresolved (before, the ±1e7 default was used silently). Open. On assembly A part-9e0a, 398 of 401
  extrusion coedges meet their neighbours; 3 get vertex parameters through a table map (map 5) that
  disagree with the stored ones (open).
- 3D curves (100-149) transcode in the first pass (extrusion boxes need their ranges).
- Results (these, HEAD 58c629b -> now): default 477,502 -> 479,480 faces, 1,011 -> 1,027 complete;
  [newer kinds, now always emitted] 485,920 -> 488,806, 1,088 -> 1,109 complete; no part loses faces. On the parts that
  gained default faces, coedges meet within 1e-4 everywhere except 2 project F part-5f03 edges, as at
  HEAD.
- 155 = expression p-curve: refs (surface), f64 t0 t1 a b, then the u and v expressions as item trees
  in prefix order, functions of the curve parameter t. Varint item: i16 code, [codes 1 and 4: i16
  inputs, i16 0], f64 values, child items; compact: u8 0x41, int code, [codes 1 and 4: varint input
  count], values, children. Codes: 1 = v0 + v1 t + v2 t^2 (v2 = 0 in all 850); 2 = v3 + v0 cos(v1 -
  v2 t); 3 = child0 / child1; 4 = v0 child0 + v1 child1 + v2 (v2 = 0 in all 28); 7 = v4 + v0
  atan(v1 cos(v2 t + v3)). Curves of a plane or cone section (cosine ratios), on cylinders (u = t)
  and on spheres (latitude by arctangent). All 884 records of the corpus consume exactly (688
  2011Spring, 92 2012+, 104 varint).
- Evidence: code 7 puts the projected neighbour edges on spheres exactly (ExternalFoam, ground
  truth = the decoded neighbour lines). Code 4's operand order puts 214 stored-mesh vertices on the
  curves against 115 for the other order (project C part-24d4). The sign of code 2 and the quotient of
  code 3 follow from pairs of 155 curves on one edge (plane vs cylinder, plane vs cone): with them all
  16 Jack_Frame and 8 Kinematics edges meet within 3e-16, the other readings miss every one. On all
  35 parts, the 816 checkable edges on 155 curves meet their neighbours within 9.5e-6. Varint parts
  have no stored tessellation, so codes 2 and 3 rest on that consistency only.
- 2012+ points (14) with a stored parameter (code 0) also store the int segment after it, unless the
  curves sharing the parameter include a line or circle (all such records of the corpus fit). Before,
  segment 1 was assumed: vertex parameters on Hermite curves fell outside their knots (part-2402: 627 of
  2,263 fillet line coedges; the kernel failed 546 faces there, 29 after). part-6141 and the Cap-EL
  parts' NURBS boundaries now lie in their knot ranges.
- 2012+ lines along an axis (+u / +v): flag bit 3 means t1 = the surface box's end, also when t0 is
  stored (not -t0, which left the box in 5,168 of 7,172 such lines).
- 2012+ points whose refs 0 and 1 share the parameter (bit 7) with a derived start / end: the start /
  end is the second curve's, the edge curve's parameter its image through that curve's map (inverted;
  maps may reverse, s = -1). Exceptions: the edge curve's range is narrower in edge-curve parameters
  (the edge covers part of its first curve), or the second curve's range is the infinite default.
  Kernel on 410 2012+ parts: failed faces 2,903 -> 2,827, open edges 52,940 -> 52,578; 4 parts gain
  1 to 13 open edges. Open: part-3333's slot loops (both points of a half-circle edge resolve to the same
  end) and points whose stored parameter reads as an offset from the edge curve's range start
  (wheel test part); no field found yet that separates offsets from absolute values.
- Kernel check (cadcli + kernel cgm, 144 2012+ parts whose result changed): failed faces 1,528 -> 903,
  open edges 30,028 -> 17,359; one part slightly worse (part-3333: failed 11 -> 13, open 189 -> 186).
  part-a340: failed 3 -> 0, open edges 31 -> 0, volume 49,707 vs stored 50,576; its area stays 1.74x
  stored, nearly all on its 98 NURBS faces, whose meshes lie on the stored surface but cover it about
  twice (trimming, open).
- 2012+ cone boxes for derived values: u = stored angles times su, v starts at the reference value
  (field 20; 0), not the stored v0 (the apex). a motor part: kernel failed faces 530 -> 29, open edges
  6,159 -> 331; 410 2012+ parts: failed 3,539 -> 3,324.
- 2012+ NURBS (231) trailing block, after poles and weights: ints a b c d (read only: (1, nu-1, 1, nv-1)
  in 6,529 of 7,066 records, other counts in the rest), f64 u0 u1 v0 v1 (the box derived lines and
  points use; replaces the knot range), f64 1 0 1 0, u8 x3 (01 01 01; 05 05 01 twice), 8 f64, ints
  ending -2 -2. All 7,066 records of the 2012+ parts contain it (parse anchored on
  the f64 1 0 1 0 run). The box is not the knot range in 6,744 of them (mostly [0, last interval]); it only
  changes IR where derived values use it: 5 of the corpus' parts. Kernel (same binary, same part):
  a 2015 head part: failed faces 96 -> 0, open edges 805 -> 0, volume 1,782 -> 49,934 (stored 50,576);
  a 2015 bunker part: failed 14 -> 0, open 50 -> 0; one part (2013, 134 solids) open edges 499 -> 514; faces decoded per part
  identical on all 1,585 files (539,523). The part whose open edges grew (499 -> 514): kernel gap
  report (BREP_DEBUG=gaps): 3 edges between two surfaces that were off by 2.0e-1 of the diagonal are now
  3.9e-12, one pair 4.2e-1 -> 3.4e-2, all other pairs equal; the open edges are the same 120 edges
  (those bordering faces that are not decoded), only their sampling is finer (tris 6,857 -> 7,782),
  so the count is segments, not new open edges. The six lines that changed lie along u on NURBS whose
  knots run -190..420: box start 0 and the stored end 181.9 both coincide with knot values (0.0 and
  181.929), the knot start (-190.8) is outside the knots. Boxes start at 0 in all 7,066 records.
- 2015+ rational NURBS weights (231; feature byte 4 bit 3: 0x0f from 2015Fall on, 0x07 in 2012Spring..2014Fall,
  which store np plain f64): one row per u pole, each npv weights, by a tag byte: 0 plain (npv f64); 2 the
  previous row; 1 or 5 then a u16 mask m (bit j < npv / 2: weight npv-1-j equals weight j and is not stored),
  tag 5 adds u8 b, u8 0 (b more weights not stored); the f64 that follow are the stored weights in index
  order, npv - popcount(m) - b of them. Evidence: all rational 2015+ records decode and find their block (no
  "trailing block not recognized" warning on the corpus; 316 of the first 354 checked with
  tags 0, 1, 2 only; the others have tag 5 rows, where the count formula holds in every row);
  mirror masks are full (npv 2, 3, 4, 6) in tag 1 rows, and the decoded weights are the
  circle values 1, 0.7071, 1 (and products); the block of every record is then found where the grammar
  puts it (no record falls back to the knot range). Kernel on the 16 parts whose IR changed (same binary):
  failed faces 150 fewer in total, open edges 1,204 fewer, 81 more faces decoded in 5 parts (no part
  worse; one part's volume went from 34 to 189 where the stored part is larger). Open: which weights a
  tag 5 row's b stand for (its listed weights are 1 within 1e-15, or one repeated value, in every
  instance): such a row is set to its first listed weight and reported (Ir::warnings, 32 surfaces in 7
  parts); partial masks (for example 0x8f over 18 weights) occur in tag 5 rows.
- Open item 3 (2012+ half-circle edges whose two points resolve to one end), root cause measured, rule not
  adopted. In a slot's half-circle edge (edge curve of a line and a circle, map 3 with s = -1, edge range
  4.712 .. 9.425 in the line's parameter) the two points are coded 0x24 (refs[0] end of range, refs[1]
  start) and 0x10 (refs[0] stored value 0.0, refs[1] end): the stored value is 0.0 where the point's
  position is the range start, 4.712, so it is an offset from the start of the range the edge covers; the
  derived value on refs[1], mapped back through the edge curve's map, gives 4.712 and is consistent with the
  other point. Same pattern in a second part (stored 3.0 / 0.0 on a range of length 3). Applying "stored =
  offset from the edge range start" to every stored value is wrong (kernel failed faces on the 417 parts
  it changes: 3,998 -> 30,145). Taking the derived value of refs[1] whenever one exists: 143 parts changed,
  failed faces 3,752 -> 3,206 and open edges 62,141 -> 50,789 but 37 of the 143 get worse. Restricted to
  points where the stored value equals the offset (q - extent start) to rounding: 28 parts, 7 better and
  17 worse. No field separates the two encodings yet (the point's code byte is the same), so nothing is
  changed; this stays open.
- Open item 4 (zero UV length between distinct vertices): 1,331 coedges in 63 parts (lines and circles). On the
  four parts with the most (86 edges checked through the kernel's edge evaluation) every one is zero length
  in 3D, first and last point equal to 1e-14: genuine degenerate edges whose end vertices are two ids at one
  position, not collapsed full turns. Not a decoding defect; the kernel (or a vertex merge by position) has to
  treat them as degenerate.
- All newer kinds (4, 5, 9, 10, 11, 12) are emitted by default (kernel support, 2026-11-27); fillet
  edges meet within 1.3e-6 of the part diagonal (kernel BREP_DEBUG=gaps). Default: 479,480 -> 487,731 faces; no part loses faces.
- Results (155 as IR p-curve kind 5, [newer kinds, now always emitted]): 488,806 -> 489,893 faces, 1,109 -> 1,141
  complete parts; default unchanged; no part loses faces.
- Still open: 152 / code 26 (ellipse-like p-curve: c[2], angle, a, b, ..., t0 t1 s), codes 60 / 61 (surfaces
  without old twins), 15 (a 3D curve used as revolution profile).
- Results (B-splines): default mode 477,290 -> 477,491 faces, with no part losing any. The +201 faces in 8 parts
  have vertex parameters taken from B-spline knot ranges; their edges meet within 5.5e-7. With
  [newer kinds, now always emitted]: 478,815 -> 484,640 faces, and 1,047 -> 1,062 complete parts.
- With [newer kinds, now always emitted]: the 108 parts that have 211/216/251 decode 57,211 faces instead of 55,686, and 36 of
  them become complete. The default mode is unchanged across the corpus (477,290 faces).

- Full-period edge curves (2026-12-02). A point's parameter on a circle p-curve is read through the edge curve's map (a0 a1 | b0 b1,
  b = (a - off) / s). When the map is a map 3 whose a-range and b-range both span one whole period of the circle (2 pi r s) the map
  carries no information about the edge's extent, and the mapped end values of the two points are the range ends a0 / a1 (a full
  turn between two distinct vertices, which no edge is). The circle record's own range (its two f64 after the radius, t0 and t1 of
  the arc the edge covers) is then the coedge's interval; which end is which follows from the edge record's one payload byte (bit 0:
  the edge runs along its first curve, bit 1: against it) and the sign of the map's s: the ends keep their order when
  (s > 0) == (bit 0 set). Evidence: 443 coedges (circle p-curves, 35 parts) whose own range gives the right pair; all 443 follow the
  ordering rule (byte 0x21 or 0x01: straight iff s > 0; byte 0x22: straight iff s < 0), measured against the vertices the other
  coedges agree on. Applied only when the decoded interval is a whole turn between two distinct vertices: on the 135 parts with
  disagreeing points 273 coedge ends went from missing their vertex to meeting it, none the other way.
  Generalised (same day): the period of a line p-curve is that of the periodic parameter direction of its surface it runs along
  (cylinder/cone u, sphere u, torus u or v, revolution v), the line records carry their own range too, and the edge curve's first
  curve (its own parameter, extent = first record's a-range) follows the same rule with 'along' = bit 0 of the payload byte.
  Corpus (kernel, failed faces): 874 -> 788, open B-rep edges 4,679 -> 4,497, no part worse; winding faces 440 -> 363.
  The remaining bad coedges (no own-range pair) are open.

## Status 2026-12-04 (all 1,602 local parts, kernel `cgm`)
Faces 545,204; skipped by the decoder 71 -> 71; failed in the kernel 119 -> 85 messages; open mesh edges 2,433 -> 1,321;
parts with no failed or skipped face 1,550 -> 1,555; no part worse. Three rules, each explaining every corpus instance:
- 2012+ Hermite curve (160): the range that points and edge curves use is its knot range, not the stored t0 t1. This was the
  "edge with t0 == t1 between vertices that are apart" (a closed curve shared by two edges). 68 coedges change; 17 bad ones are
  fixed and 51 stay the same in 3D.
- Fixed-width edge-curve tables (map 5): CGA-V2 and CGM-CXR4 store (parameter, image) pairs; CGM-CXR5 and later store all
  parameters, then all images. 38 tables (2 parts) fit only the pair layout; the 7 CXR5 tables and about 517k later ones fit only
  the other.
- Offset surface 214: refs carrier, base; d, an int naming the carrier's class (0 none, 1 cylinder, 2 sphere, 3 torus,
  4 cone, 5 plane, 6 fillet, 8 extrusion; in all 3,641 records), box. The surface is the carrier, in its own parameters;
  class 0 (refs[0] an undecoded record in all 442) is the base offset by d. The curved carriers store parameter fields that
  the decoder used to ignore: a cylinder's s (u = arc length / s; s = 1 on the 72,761 other cylinders stored as f64), a
  cone's v offset (0 on all 12,742 others), a sphere's k (= r on all 3,410 others), a torus's su sv (= R r on all 10,271
  others). Read with them, every carrier whose base is not itself an offset is that base's offset point for point (582
  cylinders, 43 cones, 32 spheres, 56 tori, within 5e-8); a plane carrier may turn its frame (3 of 1,827). CATIA's stored tessellation (faces all of whose coedge ends lie on
  a stored vertex): the rule matches every face the base offset matches (plane 2,148, cylinder 801, cone 48, sphere 24,
  torus 57, fillet 79, extrusion 11, class 0 396) plus 16 plane and 2 fillet faces only it matches; it misses 2 cylinder
  faces of one offset whose stored vertices sit where the old reading (u = arc length * s) puts their ends, while the
  rule's ends agree with the 16-26 other coedge ends at those vertices (that part's stored tessellation lacks most faces).
  Tori are written as the offset of the base (the IR torus has no scales, a kernel need), and so are carriers that do not
  decode (16 extrusions whose profile is an undecoded code-20 record or an edge curve), each with a warning.

Open decoder cases (not decoded; listed so nobody adopts a guess):
- Code 28 (2D conic-like p-curve, 141 records, 33 faces in 7 parts): ref, then 10 f64: centre (2), a 2D frame (cos sin; -sin
  cos), a, b, t0, t1. The layout holds in every record. The parameter scale (e.g. t / sqrt(a^2 + b^2), by analogy with the
  ellipse) is not established by the bytes; the faces keep their skip reason.
- Code 60 (planar surface with frames, 36 faces in 2 parts): not studied further; skip kept.
- (decoded 2026-12-09, see the last Status) V5R12 circle p-curves on a NURBS surface (6 faces, 3 parts): the stored centre (5.1, 5.1) on knots [-5.1, 5.1] gives the right
  ends only when read relative to the knot start. All 24 coedges lie on surfaces with a symmetric domain, so "relative to the
  knot start" and "relative to the domain middle" cannot be told apart. Not adopted.
- 2011Spring: CGM edges shared by faces that carry two different 3D curves (2.7 apart); the stored tessellation follows one of
  them and the failing fillet faces carry the other (4 faces, 1 part). Root cause not found.
- 2009Fall: a point listing an edge curve and its line gives 4797 through the map-5 table but stores 14823 directly on the line
  (2 faces). Preferring direct values corpus-wide makes 114 parts worse, so they are not generally usable.
- One torus face (interior 1.9e-4 off, tolerance unknown) and one revolution face (ends 0.0398 off), in one part stored twice;
  one fillet face (interior 0.31 off, V5R12). Not traced.
- Single skips: "point segment 6 outside curve 309" (V5R15), "range of curve class 0 not available" (2012Spring).

## Status 2026-12-06 (all 1,602 local parts, kernel `cgm`)
Faces 545,204 -> 545,212; skipped by the decoder 71 -> 63; failed in the kernel 85 -> 85 messages; open mesh edges
1,321 -> 1,314; parts with no failed or skipped face 1,555 -> 1,556; no part worse. Census of the compact records that did
not transcode (every part): codes 49 (448), 28 (170), 21 (29), 60 (20), 3, 72, 19, 20, 77, 73, 69, 83, 68 (a few each).
- Code 28 = class 154, hyperbola p-curve: ref (fixed arity), c[2], X[2], Y[2] (det 1 in all), a, b, t0, t1; all 170
  records (14 parts) consume exactly; every one lies on a plane. The parameter is the coordinate along Y:
  (u, v) = c + a sqrt(1 + (t / b)^2) X + t Y. Ground truth, CATIA's stored tessellation (12 parts with a stored mesh):
  of the 171 point parameters (14) on these curves, 61 land on a stored vertex (within 2e-3) under this rule; under
  t = b sinh(t' / k) for k = 1, a, b, sqrt(a^2 + b^2), t = a sinh, or an ellipse reading, at most 6 (near t = 0). Of the 110
  others, 90 are on curves with no stored vertex on their locus (faces not shown) and 20 on curves whose stored vertices
  cover only part of the range, ending at a stored value (the shown edge is shorter). Record ends: 106 of 328 hit under the
  rule, at most 12 otherwise. The IR has no hyperbola: it is written as the rational quadratic of its range (weights
  1, cosh h, 1) and each coedge's parameters are mapped to it (tanh((s - s_mid) / 2) = (2 w - 1) tanh(h / 2), s = asinh(t /
  b)), exact. Extrusions of a hyperbola are skipped with the reason (26 faces, 7 parts): their face p-curves (Hermite,
  oblique lines) use the hyperbola's t, which the rational quadratic cannot keep; written as p-curve kind 6 since 2026-12-08 (KERNEL_SPEC.md).
- Code 21 = class 120, 3D Hermite curve: no refs; knot vector, i16 n (no x field, unlike 160), P D1 [3][n], i16 has2,
  [D2], t0 t1, -2, the 2018Fall+ tail of 160. All 27 records of 2011+ layouts (9 parts, raw and compact integers) consume
  exactly; the 2 of 2009Fall do not (another layout; still reported). It is the profile of an extrusion and the first curve
  of edge curves: the 2012Spring single skip ("range of curve class 0 not available") is decoded.
- Code 60 (class number unknown; 246 here), a plane bent about its normal: counted ref (the base plane), box u0 v0 u1 v1, 4
  ints (1), f64 pi, ints 1 2, f64 R, f64 pi, int 1, frame A (X Y Z o), int 1, frame B, the box again, 4 ints (1). All 20
  records (2 parts, 2015Fall) consume exactly; the constants are the same in all. Geometry: the face's (u, v) are the bent
  shape in the base plane's parameters (its p-curves are arcs about the bend centre); q = A(base(u, v)), (rho, phi) the
  polar coordinates of q.xy, point = B(rho, R phi, q.z) (R = 11, the neutral radius of a 10..12 sheet bend): the flat
  pattern. Evidence: no stored tessellation (all 36 faces are in bodies CATIA does not show); every partner coedge (plane
  lines 1e-14, NURBS lines, Hermite p-curves on offsets: 110 partner curves; 16 coedges whose edge curves nest are not checked) lies on the surface within the stored tolerance of its
  edge curve (7e-6 .. 3.8e-4, equal to it). Written as surface kind 14 since 2026-12-08 (KERNEL_SPEC.md).
- (decoded 2026-12-09, see the last Status) V5R12 circle p-curves on NURBS: the varint NURBS (231) store after their weights 4 i16 and a box (0 10.2 0 10.2 on
  knots -5.1 .. 5.1 here). The box is not the p-curves' space: of the 840 varint NURBS records (117 parts), 89 carry p-curves
  (line ends, Hermite and B-spline poles); none of them lies in the box and outside the knots, and on these surfaces too the lines (u = +-5) and
  Hermite curves (poles -5 .. 5) are in the knots. Only the circles' centres (5.1, 5.1) are off. Circle p-curves on a NURBS
  occur 12 times in the corpus (these 3 parts, 4 each, all on symmetric knots; none in the 2012+ parts), so "relative to
  the knot start" and "relative to the domain middle" still cannot be told apart. Not decoded; skip kept.
- Not traced on 2026-12-06 (unchanged since 2026-12-04): two 3D curves on shared edges (2011Spring, 4 faces), the map-5
  value against the direct one (2009Fall, 2 faces), the torus, revolution and fillet faces, "point segment 6 outside curve
  309" (V5R15), and the 2 code-21 records of 2009Fall (another layout).

## Status 2026-12-07 (all 1,602 local parts, kernel `cgm`, against the 2026-12-06 merge)
Faces 545,212 -> 545,213; skipped by the decoder 63 -> 62; failed in the kernel 85 -> 80 messages; open mesh edges
1,314 -> 1,058; parts with no failed or skipped face 1,556 -> 1,558; no part worse.
- Point segment numbers count from the knot at parameter 0: j = span + (Hermite: a; others: min(a, 0)) + b, b the knot
  vector's 5th field (knots before parameter 0; 0 in all but 7 parts, all Hermite curves: b = 4, 2, -2). On those 7 parts
  17 of the 24 point parameters equal their curve's stored t0 or t1 and all 24 lie in [t0, t1]; without b none equals t0
  or t1 and 12 fall outside. Root cause of two open cases: the V5R15 single skip ("point segment 6 outside curve 309", b
  = -2) and the 2009Fall "map-5 vs direct value" faces (b = 4: the point's direct value on the line was right, its value
  on the Hermite curve was read in the wrong segment; the map-5 table was never at fault). Both decode; 0 failed faces.
- 2009Fall code 21 (3D Hermite): an empty reference list, the 2009Fall knot vector (5 ints), int n (no repeat of b, unlike
  160), P D1 [3][n], i16 has2, [D2], t0 t1, int -2. Both records (one part) consume exactly; t0 t1 equal the knot range.
- Fillet (216) v scale: the 31-byte tail of varint and 2011 streams starts with rho, and the arc angle is th v / rho from
  v = 0 (p1) to v = rho (p2); the box is the face's extent, not the scale. Of the 1,167 fillets with this tail, 1,162 have
  the box [0, rho] (no change); the other 5: 2 variable-radius fillets of a 2011Spring part (box v 0..2 rho; the
  neighbouring faces' points lie on the section circle at angle 2 th at v = 2 rho, ratio 2.000 along both trimming
  curves), 2 small fillets of that part (no face checked against neighbours), and one V5R12 fillet (box -0.7..1.96, rho
  0.7 = r: the neighbours' points at v = 0 and 0.7 are p1 and p2). The IR's (v0, v1) are now (0, rho). Root cause of
  two open cases: the "two 3D curves on shared edges" (2011Spring, 4 faces: the edges were right, the fillet's v scale
  wrong; its 2 plane faces now pass, its 2 fillet faces reach v = 2 rho and fail the kernel's domain check, a kernel need)
  and the V5R12 fillet face (interior 0.31: passes). Other tails (2012+, 27, 47 and 55 bytes) are left as they were: in
  the 55-byte tail the first f64 is not the scale (18 fillets have a box width of 0.25..0.42 of it, and the faces on them
  pass the kernel's shared-edge check with the box as the scale).
- Torus and revolution faces of one 2011Spring part (stored twice): not a decoding error found. In both, CATIA's stored
  Hermite p-curve values (at knots, no interpolation) cross the face's own straight boundary: the torus face's curve
  reaches u = 235.592 against its line u = 235.619 (edge tolerance 8.4e-6), the revolution face's curve v = 184.385
  against its line v = 184.159. The loops self-intersect in CATIA's own parameters; the bytes do not say why.

## Status 2026-12-08 (all 1,683 local parts, 1,657 with an exact B-rep, kernel `cgm` of main, against main)
IR additions written (KERNEL_SPEC.md): the TOLS section (464 edges in the part below), tori with scales (56 carriers of offset
surfaces, no warning), surface kind 14 (bent planes), p-curve kind 6 (hyperbolas).
- Skipped faces 62 -> 0 (36 bent planes, 26 extrusions of hyperbolas): none of them fails in the kernel.
- Kernel failed faces 76 -> 72 (boundary off the shared edge points 5 -> 1); open mesh edges 858 -> 659; open B-rep edges
  186 -> 162; closed parts 1,648 -> 1,650 of 1,657; complete parts 1,641 -> 1,650; no part worse.
- Open: the last "boundary off the shared edge points" face is a cylinder sliver of two coedges whose edges lie 4.84e-3 apart
  in 3D between the same two vertices. Its own edge curves store tolerance 0 and 1.4e-10; the 4.84e-3 is stored on three
  neighbouring edges (the other four faces of the part), so the tolerance of this face is not in its edges' map records.
  Closed on 2026-12-09 (next section): CGM stores no vertex tolerance; the stored edge tolerances cover the face.

## Status 2026-12-09 (the sliver face: where its tolerance is)
The face (2015Fall part, 190 faces): a cylinder strip between two line p-curves 4.8428e-3 apart (u 0.89100 and 0.89584),
edge A (tolerance 0) on the cylinder side and edge B (1.4002e-10) on the plane side, both from vertex V to vertex W.
- No stored vertex tolerance, corpus-wide (all 1,657 parts with a B-rep). A vertex (510) is a reference to a macro point
  (13) and one u8: 1,037,620 vertices store 00, 4,948 store 04, 2,726 store 80; in 13 varint parts (V5R9-V5R11) 31
  vertices with 04 carry a further block of ints and references (no f64); the fixed-width dialect (CGA-V2, CGM-CXR4/5)
  writes its 1,991 vertices as 11 or 7 bytes of ints (one with a further block, no f64). The macro point is references
  only (1,042,930 records; 2,318 in 26 varint parts add one count byte; the fixed-width dialect's 1,991 are inline
  ints), its points (14) are (f64 parameter, i32 segment) per edge curve, consumed exactly. Both vertices of the sliver
  store 00, like every vertex of the part; all 489 edges of the part store the u8 21. The edge curves' other fields hold
  nothing more: the 24 bytes after the maps repeat the range and the largest tolerance, the last 4 are 0.
- The stored edge tolerances cover it. At V the edges are A, B and C (tolerance 4.842808290e-3; its two coedges end at
  the cylinder side and the plane side of V). A's and C's cylinder ends agree (the vertex point); B's ends lie
  4.842808430e-3 from it = tol(C) + tol(B) = 4.842808430e-3 (difference 5e-15): B's end is within its own tolerance of
  C's plane end, which is within C's tolerance of the vertex point. At W the third edge stores 4.842808694e-3, which
  covers the same 4.842808430e-3 alone. So a vertex of CGM is tolerant through its edges: a coedge end lies within its
  edge's tolerance plus the largest tolerance of the other edges at the vertex (the sum the kernel's vertex placement
  already used for two ends). The kernel's face check took the largest tolerance at the vertex only (4.842808290e-3 <
  4.842808430e-3) and now takes that sum (`cgm_mesh.rs`, unit test with a sliver).
- CATIA's stored tessellation (the part has one) meshes the sliver: two triangles inside the strip, both vertices at the
  plane-side point (x 1.3015517, z 1.24), A's middle sample at the cylinder side (x 1.3063942, z 1.2400414): 4.84e-3 wide
  in the middle, closing to the vertex at both ends. CATIA puts the vertex at one point and lets A's end meet it there.
- All 1,683 local parts, kernel of main against the branch (same IRs): failed faces 72 -> 71 (no "boundary off the
  shared edge points" left), open mesh edges 659 -> 651, open B-rep edges 162 -> 160, closed parts 1,650 -> 1,651 of
  1,657, complete parts 1,650 -> 1,651 (within 1% of the stored area 1,166 -> 1,167); one part changed, none worse.
  cadcore unchanged (its TOLS already carries every tolerance the bytes store).


## Status 2026-12-09 (the 71 failed faces: all three classes)
All 1,683 local parts, base against branch (same kernel inputs except the 3 changed IRs): failed faces 71 -> 0 (33 boundary
segments lost, 32 triangles not covering the UV area, 6 empty p-curve range, all 0); open mesh edges 651 -> 236; open
B-rep edges 160 -> 50; complete parts 1,651 -> 1,657 of 1,657; 6 parts changed, every other part has the same triangles and
area. One part (57 failed faces -> 0) has 11 more open mesh edges (207 -> 218), see the lobes below.
- Empty p-curve range (6 faces, 3 V5R12 parts): not an edge that lost its range. The 4 circle p-curves of each face lie on a
  NURBS surface and their centre (5.1, 5.1) is in the surface's parameter box (the 4 f64 after the 4 i16 behind the weights:
  0 10.2 0 10.2), while the knots, lines and Hermite curves are in the knots (-5.1 .. 5.1). cadcore now adds knot start minus
  box start to the centre (varint dialect, box finite and ordered; the 2015+ block that ends with two bytes 07 has another
  layout and is skipped). Evidence: the loop then closes in UV and the shared edge matches the neighbour's 3D curve; the
  3 IRs are the only ones that change (corpus-wide IR compare). Still not told apart: shift by the knot start or by the box
  middle (all 12 coedges: box 0 .. 10.2 on knots of the same width), and ellipse p-curves on such surfaces (none in the corpus).
  Across the corpus, valid boxes start at 0 in every varint NURBS record; those whose knots start elsewhere carry no other
  circle p-curve.
- The other 65 messages (34 faces, 3 parts) are one cause: the face's loop overlaps itself in UV. (a) A curve that should
  touch a boundary line only tangentially overshoots it (a notch tip 0.023 past a straight edge of tolerance 0): the loop
  crosses itself, 2 crossings in 26 faces, 1 in 10, 4 and 6 in a few. (b) A straight edge retraced past a corner over the
  same line with different sample points (2 faces): a collinear overlap that the exact-slit cancelling did not catch.
  The sweep triangulator cannot take either. `tri::triangulate_region` now resolves such rings first (`planarize`: crossings
  and collinear overlaps become points of both segments, opposite overlaps cancel, cycles are traced, a clockwise cycle that
  no counter-clockwise cycle contains is a lobe of negative winding and dropped): the region is the part of positive winding,
  its area the target of the coverage check and its boundary the check of lost segments. Rings with no crossing or overlap
  take the old path unchanged (the other 1,654 parts are identical).
- The crossing points lie on two edge-sample segments the neighbours use whole: their triangles there are split at the point
  (`split_at_crossings`). What stays open are the dropped lobes: the neighbour's edge between the two crossings and its
  tongue edge to the tip. That is the geometry of the stored curves (tip outside the boundary), not a meshing loss.
  A conforming mesh would need the tip's contact as an edge sample of both edges (a pre-pass over edge sampling): not done.
- One failure was a wrong reading of the old check: the 3D area of such a face was 3,289 before and 1,014 after the fix on a
  face whose UV area is 844 (the unresolved sweep made overlapping triangles); the stored-area indicator moves 0.13% -> 0.37%
  on the two parts that share it, an indicator only.


## Status 2026-12-10 (CGM leftovers: conforming lobes, writer, two open decoder points)
Kernel branch `kernel/cgm-leftovers`, all 1,561 complete local parts (17 corrupt inputs excluded), same IRs before and after:
open mesh edges 236 -> 0 (218 -> 0 in the 292k-face part, 9 -> 0 and 9 -> 0 in two small parts), failed faces 0 -> 0, skipped 0,
non-manifold mesh edges 6,829 -> 6,834 (the 292k-face part 1 -> 6), parts within 1% of the stored area 1,123 -> 1,123. Three parts
change (every other part has the same triangle count and area to 1e-6); their areas move by +0.02, +0.07 and +0.02 (of 9.6e5,
4.1e5, 9.6e5) and triangles by +5, +146, +5.
- The open edges were not only "dropped lobes". Three configurations, one rule. (a) A curve overshoots a boundary line it
  should touch (notch tip 0.023 past a straight edge): the face's outline crosses itself, the positive-winding region stays
  and the lobe (clockwise cycle, negative winding) was dropped; the neighbour that owns the tip's edges and the one across the
  line then had edges with no partner (the crossing-to-tip edges, the stretch of the line between the crossings). (b) A straight
  edge retraced over the same line with other sample points (collinear overlap cancelled): the two neighbours' edges along the
  cancelled stretch have different samples. (c) Two faces cross the same edge-sample segment at different points.
- Rule: a face is a 2-chain, its mesh the sum of its triangles with the winding number as multiplicity. `tri::Region` now also
  returns the lobes of negative winding as triangulated folds (clockwise triangles over the same points), and the ring points
  that lie on another ring segment (`touches`). `cgm_mesh` emits the folds as triangles of the face (opposite to the surface
  orientation, shading normals still the surface's: the corners count as `flipped_normals`, +393 in the 292k-face part) and
  splits every neighbour triangle edge at every crossing point and touch point on its edge-sample segment, in order along the
  segment (`split_at_crossings`, per segment a chain from all faces; before, a segment was split only once, by points of other
  faces). A crossing point is one mesh point of both edges' chains and of the fold. Points met twice in a face (cycles that touch)
  are one mesh point. No tolerance is involved; STEP meshing does not use `Region::folds` (its entry points do not resolve rings).
- The fold's signed volume cancels the neighbour's tip: volume of the two small parts moves by -1.7 of 4.6e6 (4e-7).
- `cgm --out` on the 292k-face part: 18 min -> 30 s (meshing 1.8 s, simplification 17-26 s, normals 1,105 s -> 1.1 s, file 0.1 s; the
  mesh file is byte-identical, also on 27 other parts). Cause: the nearest-vertex search of `transfer_normals` scanned rings of grid
  cells with a loop over all (2r+1)^3 offsets per ring r, and r grows to (distance to the nearest full-mesh vertex) / (cell size)
  where a coarse level's vertex is far from a small face's vertices (levels reach 128x the chord). Now a k-d tree with the grid's
  tie order as key.
- Circle p-curve frame on a NURBS surface (knot start or box middle): no instance separates them. All 1,561 local parts with a B-rep
  (instrumented decoder, output lines of the parallel scan partly interleaved, so counts are within 1%): about 7,800 NURBS surface
  records, 2,916 with a readable parameter box, 6 with circle
  p-curves (12 circles, 3 parts, each on 2 surfaces, all the same: box 0 .. 10.2000000000102 in u and v, knots -5.1000000000051 ..
  5.100000000005098, radius 5, centre (5.1, 5.1)), 0 with ellipse p-curves, 0 circles on a NURBS surface without a readable box
  (the 2015+ closing block or the fixed-width dialect). The box width equals the knot width to 1e-14, so "knot start - box start" and
  "knot middle - box middle" give the same shift (-5.1). Across the corpus the box starts at 0 in every one of the 2,916 and its width
  has no relation to the knot range (e.g. box 0 .. 102.76 on knots -61.65 .. 164.41), so it is not a rescaling of the knots either.
  What would settle it: one circle (or ellipse) p-curve on a NURBS surface whose box width differs from its knot width (then the
  two rules differ by half the difference, and the loop closes in UV and meets the neighbour's 3D curve under only one), or a
  CATIA export of such a face. Until then the decoder keeps "knot start - box start" (identical on every instance).
- Surface kind 13 (affine copy) matrix order: 168 kind-13 surfaces, all in one part, matrices scalings (determinants 0.99 .. 1.1; the
  24 whose off-diagonals are not exactly 0 have them at most 1e-16), so row and column order give the same surface. No asymmetric matrix in the corpus; the other fields (the 3 offsets, the base index) carry
  no order information. What would settle it: a kind-13 surface whose 3x3 has a non-zero antisymmetric part (a rotated or sheared
  copy), checked by its faces' shared edges against the neighbours' 3D curves (only one order meets them). Kept row by row.

- 2026-12-16 (decoder gaps found by the stored-area comparison, 2 of 494 CATParts): knot-vector form byte 0x0e occurs (bit 1 set, no other change: the record then parses exactly to its closing block); a 2012+ edge curve with four references ends with three small ints (05 09 01 or 05 05 01, not interpreted); a NURBS closing block may end 07 01 instead of 07 07. Parts: 22 % under (14 faces skipped) and 0 triangles (2 faces) before; 0 skipped, area within 0.2 % of the stored one after. 717 of 719 IRs byte-identical, mesh hashes of the two others change.
- Same day (meshing time): `split_at_crossings` could split triangles back and forth when two edge segments order their crossing points differently (a 1320-face sheet): 87 million triangles and no end after 110 s; a triangle's pieces are now split at most 4 levels deep (24 s for that part, no other mesh hash changes).
