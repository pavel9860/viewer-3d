# Coedge parameter interval: progress and evidence (2026-12-02, branch cadcore/cgm-interval)

Neutral wording only. Counts come from one fixed binary pair (kernel `cgm` and `cadcli` built from the branch base) run with
`kernel/tools/cgm_corpus.py` over the 1,602 distinct-content CATPart files of the local samples (422 of them are the
CATIA folder set). Closure, areas and vertex agreement are indicators, not proof.

## Baseline (before any change on this branch)
| Set | parts | faces decoded | skipped by decoder | failed in kernel | open mesh edges |
|---|---|---|---|---|---|
| 422 (CATIA folder) | 422 | 56,307 | 1,591 | 788 | 25,112 |
| all 1,602 | 1,546 with IR | 541,889 | 2,669 | 3,354 | 99,917 |

Failed (1,602 set): boundary off shared edge points 1,995; loops wind around the surface 890; boundary segments lost 264;
triangles do not cover the UV area 162; coarse 49; two-coedge loop 36; outside domain 7.
Parts without IR: 56 = 27 with no CGMGeom stream (now each has an explicit reason), 24 fixed-width dialect (explicit), 5 malformed store (explicit).

## Skipped faces by reason (2,669; 422 set 1,591)
| Count | Reason (class numbers are CGM record classes) |
|---|---|
| 656 | edge curve (192) needs the range of a class 152 p-curve (not decoded) |
| 381 | class 152 record itself (compact code 26) not decoded |
| 338 | compact code 61 (no old twin) not decoded |
| 278 | line (150) needs the parameter box of an extrusion surface (210) with no established v start |
| 209 | line (150) needs the box of a surface class that is itself undecoded (codes 60 / 61 / 28 ...) |
| 139 + 27 | point (14) needs the range of a line (150) / edge curve (193) that is not available |
| 101 + 36 + 30 | compact record with bytes past the grammar: Hermite 160 (101), shell 512 (36), line 150 (30) |
| 36 / 33 / 24 / 16 | compact codes 60 / 28 / 15 / 16 not decoded |
| 43 | point parameter count differs from its curves |
| 18 + 16 | p-curve type 152 and revolution profile 152 in the varint dialect |
| rest (about 60) | edge-curve map 15 / 4, truncated records, B-spline p-curve form, line forms, missing first reference |
Class 152 is the largest single cause (about 1,070 faces directly or through edge curves and points).

## Class 152 (ellipse p-curve): what the bytes establish
Grammar (varint, 2009Fall and compact, every dialect): ref(surface), f64 c.x c.y, two ints (absent in some compact records:
the record length decides), f64 a b angle t0 t1 s offset. All 7 doubles are plain f64 in compact streams too.
Geometry check (3D agreement, 5 parts): every stored vertex lies on c + Rot(angle)(a cos q, b sin q) (residual of the
ellipse equation <= 1.4e-7), and the point of t = start is at q = 0 where the vertex is at distance a from c in direction angle.
The center, axes and rotation are therefore established.
NOT established: the map from the stored parameter t to q. The circle rule q = (t - offset) / (a s) puts the coedge ends off the
vertices (16 of 168 coedges good). Observations: a record with a = 120, b = 90 has the range 2 pi sqrt(a^2 + b^2) = 942.478 and its
middle vertex at t = half range while the vertex lies at q = 225 deg; a = 50, b = 30: range 366.37 = 2 pi sqrt(a^2 + b^2),
middle vertex at t = half range, q = 197.0 deg; a = 331.6, b = 38.5: (t - offset) / a is 101 deg off q. So t is not linear in q.
Implementation of the arcs as an exact rational quadratic B-spline (coedge parameters converted to knots) is written
(`ellipse_wip.patch`, not committed: it raised failed faces by 78 because the t -> q map is unknown). No guess is committed.

## Interval model tests (hypothesis: one interval per edge on the edge curve, mapped as a whole)
Coedges: 2,761,433 (1,543 parts with IR). Oracle: distance of each coedge end to the consensus 3D point of its vertex
(consensus = the point at least two coedge ends agree on within 1e-6 of the diagonal). Good = both ends within 1e-6 (the rest
bad when over 1e-4); 17,144 coedges in 302 parts are bad.
1. Edge-curve entry of each point mapped as a whole to every curve (the per-edge model): the 1,946,784 good coedges that can be
   tested stay good (742 turn bad), 0 of 13,830 bad coedges are fixed. The edge-curve entries of the points are themselves the
   wrong ones in the bad coedges: not sufficient.
2. Coded point ends (start / end codes) read as the ends of the intersection of all curve ranges mapped to the edge curve (the
   intersection of the records' a-ranges and the p-curves' own ranges): on good coedges 3,718,011 of 3,727,000 coded ends equal
   the intersection's low / high end (periods allowed), so the codes do mean "end of the edge's extent"; as a replacement for
   the decoded value it fixes 552 bad and breaks 8,052 good coedges: refuted as the definition of the extent (own ranges of
   p-curves are defaults, not bounds: 148,000 good coedges lie strictly inside their intersection with stored values).
3. Candidate search on the bad ends (686,948 queries, 3D oracle): 14,730 of the 22,914 bad ends have NO candidate among
   {direct entry, mapped entries, own range ends, map range ends, the first curve's range ends, each with up to 3 periods
   either way}: most bad coedges are not an interval-choice problem (the surface, the p-curve or the vertex consensus itself is
   the failing part). Where a candidate hits, it is mostly an own-range or first-curve-range end.
4. Point record grammar (compact, 2012+): code byte bit 7 = shared; fields of 2 bits for the refs. Stored f64 follow in ref
   order. Class 2 refs, code 0x10 / 0x20 (ref0 stored, ref1 start/end): the stored f64 equals ref0's value in 807 of 819
   testable cases, the ref1 own-range end in 572 more cases (a-space value outside the edge curve's a-range), 12 times ref1's value
   where only that one fits. The bytes alone do not select between the two readings in the 572.

## Done and committed
- b22a842: an explicit reason for every part without a CGMGeom stream (`locate_stream`).
- cc28823: `brep::encode`, `brep::decode_binary`, `brep::decode_brep` (CATPart / CATProduct / .cgmir), strict, tested.

## Open (not done)
All CGM decoder faces skipped (2,669) and failed (3,354): see the tables; no decoder change that lowers them is committed.
