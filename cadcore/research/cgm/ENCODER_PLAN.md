# CATPart encoder: plan, what is proven, what is guessed

Goal: write CATIA V5 `.CATPart` files that hold exact B-rep (CGMGeom) and stored tessellation, from cadcore's B-rep IR
(`cadcore/brep.hpp`, the CGM IR of `KERNEL_SPEC.md`) and therefore also from STEP through the kernel. Ground truth for
"CATIA opens it" is the user's CATIA, not our reader.

Status 2026-12-09: **layer 1 (the CGMGeom stream) is implemented and round-trips the corpus; layers 2-4 (store,
document, tessellation) are not written yet, so no file for CATIA exists yet.**

## 1. Layers of a CATPart (inventory of the reader)

| Layer | Reader | Grammar status |
|---|---|---|
| Store `V5_CFV2` (header, catalog, segments) | `formats/catia/store.cpp`; writer for CGR / 3DRep in `encode/cgr_store.cpp` | proven (byte layout; the CGR writer's files read back) |
| `Data` stream: one section per container (class, superclass, GUID, payload items) | `formats/catia/data.cpp` | proven for reading (every corpus part); writing not done |
| CGMGeom container stream `Cont_<guid>` | `cgm.cpp` (framing), `cgm_model.cpp` (records), `cgm_compact*.cpp` | varint dialect: every record class the IR needs is decoded |
| `CATSeeBodyCont` (u32 lists of shown CGM body ids) | `cgm.cpp` `see_body_lists` | proven (1,500 parts) |
| `CATCGRCont`: nested `V5_CFV2` store with the display tessellation | `catpart.cpp`, `tessellation.cpp` | proven for reading; the CGR encoder writes the same mesh grammar |
| Feature tree containers (`CATPrtCont`, `CATProdCont`, `CATCompoundCont`, `CATFeatCont` kinds: OSMX) | `osm.cpp`, `spec.cpp`; codec `encode/catpart/osmx.cpp` | document codec proven: decode -> build byte-exact for all 407 corpus CATPrtCont, 406 of 407 CATProdCont, 202 other OSMX containers (`cadcli osmxrt`); open: object kinds 3/8, formats before 0xa0. Which objects a new part needs: the datum-solid template (CATPART_DOCUMENT.md); CATIA acceptance of generated streams not yet tested |
| `CATMFBRP`, `CATBRepModeContainer`, `CATStdCont` (`_STD`), `AppliCont` | none | not decoded |
| `Format`, `GesToler`, `Indexe`, `Project` (obfuscated bytes), `ProjectHeader`, `TimeStamp` | none | not decoded |

A V5R19 part with a solid (corpus: CAA electrical samples) holds 16 streams: the 7 named ones above and 9 containers
(`CATCompoundCont`, `CATProdCont`, `CATPrtCont`, `CGMGeom`, `CATMFBRP`, `CATSeeBodyCont`, `CATBRepModeContainer`,
`CATStdCont`, `CATCGRCont`, plus `AppliCont` in `Data` only).

## 2. CGMGeom writer (implemented: `src/encode/catpart/`)

Dialect: **varint, as V5R19 writes it** (the newest varint release; every later CATIA reads older streams, the
compact dialects need derived-value rules that are only partly decoded). Files:

- `cgm_writer.{hpp,cpp}`: varints, record framing, stream header, directory, trailer.
- `cgm_from_ir.{hpp,cpp}`: IR -> records (all surface and p-curve kinds but 13, 14; full topology).
- `ir_compare.{hpp,cpp}`: structural comparison of two IRs (round-trip check).
- `cadcli cgmrt CATPART...`: decode -> encode -> decode on real parts; tests in `tests/test_catpart_encode.cpp`.

### Proven (byte-exact grammar of the corpus, or read back identically by our reader)

- Stream framing: `01`, u32 rest length, u32 + version string, `03 00`, varint record count, varint root count,
  `17 xx`, directory `e5 0d 06 01 00 u32 level u32 size`, records `e5 0d flags u16 type u32 len u32 id body`.
  (59 V5R19 streams; reader `frame`.)
- Varint encoding: values < 128 as `0x80 | v`; others a tag of present-byte bits 3..6 then those bytes
  (`30 84 02` = 0x028400, `18 19 01` = 281, `08 80` = 128 in corpus streams).
- Record payloads per class as the reader consumes them (cgm_model.hpp grammar). Writer layouts match the corpus
  lengths: plane 120 (unmasked form), cylinder 136, cone 184, sphere 152, torus 200, NURBS knots + poles + 148-byte
  tail, line 48, circle 64, Hermite (402 for n = 6), 192 edge curve 31 (one curve, map 0) and 71 (two curves, one map
  2 record + 24-byte tail + 4 bytes), point 25, loop `3 n + 4` i16, shell `n + 3` i16, edge 1 byte, face i16.
- Round trip on the local corpus (1,683 CATParts; `cadcli cgmrt`): **1,654 parts identical** after decode -> encode ->
  decode (545,582 faces: surfaces, p-curves, coedge ranges, senses, loops, shells, bodies, edge tolerances; doubles within
  1e-13 relative); 26 have no CGM stream; **3 refused**: surface kinds 13 (affine copy) and 14 (bent plane), which exist
  only in compact streams (CGM codes 60, 61) and have no varint class.

### Copied from V5R19 streams, meaning not established (guessed: CATIA must confirm)

| Field | Written | Corpus evidence |
|---|---|---|
| version string | `"  V5R19-JMA:112007"` | all V5R19 streams |
| directory level | 81 | V5R19 streams without root ids (levels 81 and 83 occur) |
| root ids, `17 xx` | none, `17 00` | the level-81 streams |
| trailer | `0`, highest id, `83 80 80 80`, u32 (GUID part 2), 7 f64 (0.001, 0, 1e6, 0.001, 1e7, 0.5 deg, 1e-4), `18 21`, 16-byte GUID, varint 3399, `00 00 80 80` | the two level-81 V5R19 streams; the GUID is a fixed one of our own, the 7 f64 are the normal-scale values |
| record flags | `0x03`; bodies `0x13`; 3D B-splines `0x13` | most frequent per class (faces and edges also use `0x83`, meaning unknown) |
| body 500 payload | `01`, u32 0, i16 3399 | 7-byte form (1,305 of 1,688) |
| lump 525 / volume 513 | `i32 1, i16 3` / empty | all |
| shell 520 | n, i16 3, senses, i16 -1 | all |
| loop 521 | n, i16 1, i16 1, per coedge (X, sense, 1), i16 1, i16 0; X = -1 for the first coedge, 1 after | most frequent pattern (X varies in other loops; its meaning is unknown, the reader ignores it) |
| edge 511 | `0x21` | most frequent (`0x25`, `0x01`, `0x22`, `0x02` also occur) |
| vertex 510 -> 13 -> points | 510 payload `00`; 13 lists the points of every edge end at the vertex | all |
| edge curve maps | first coedge's p-curve is the reference; others map 2 (affine between the coedges' end parameters); tail `[a0 a1 tol]` | layout proven; CATIA's own edge curves use map 1/3/5 where the curves are not affinely related: **interior parameter correspondence is a guess** (exact at vertices only) |
| plane box | ±1e7 | V5R19 planes |
| other surface boxes | (u, v) extent the faces' p-curves reach (line ends, sampled circles, Hermite points, B-spline poles) | CATIA stores the face extent; ours is close, not identical |
| cylinder/cone/sphere/torus trailing fields | s = r / su, sv 1, reference parameter = u0; sphere last f64 -pi | corpus records |
| NURBS tail | 4 x i16 1, box = knot ranges, 1 0 1 0, 76 zero bytes | all 109 V5R1x records |
| Hermite knot multiplicities | ends degree + 1, interior 3 (quintic) / 2 (cubic) | quintic: all corpus records; cubic: guess |
| 170 / 130 tails | i16 1, i16 (np - 1 / 1), f64 0, knot length, 1, 0, u8 0 | corpus records |
| 210 extrusion | d, v0 v1, 1, 0, u0 u1, i32 1, i32 2 | all 30 V5R1x records |
| 214 offset without carrier | refs (base, base), d, i16 0, box | layout proven; the first reference of a carrier-less offset is a guess |
| 211 revolution | o X Y Z, box, i32 0, i32 0, k, 3 f64 0, i32 0, f64 middle of s | no varint 211 in V5R1x; FINDINGS layout, field values guessed |
| 216 fillet | box (u0 u1 0 rho), tail rho, i32 1, f64 0, rho, 3 zero bytes | V5R1x tail; the original v box is not in the IR (the face's own v extent is lost) |
| 243 ruled | box, then f64 0, f64 1 (v at A and B) | FINDINGS layout; no varint 243 in V5R1x |
| revolution profiles that are 3D conics | written as 101 / 102 on the conic's plane (the reader converts them to expression p-curves) | reader grammar |

### Not written

- IR v3 (3D vertices, 3D edge curves, coedges without p-curves): STEP models from the kernel need p-curves first
  (the kernel computes them, or the writer projects 3D edges: not implemented).
- Surface kinds 13 (affine copy) and 14 (bent plane): no varint class.
- Fillets whose IR v range does not start at 0 (the varint tail has only a scale).

## 3. Remaining layers (not implemented)

1. **Store writer for parts**: generalize `encode/cgr_store.cpp` (catalog records, segment tables, header) to the
   CATPart stream set. Proof: rewrite a corpus part's streams through it and read them back identically (store bytes
   can be compared against CATIA's).
2. **Document layer**: `Data` sections for every container (class, superclass, GUID; GUIDs consistent with the stream
   names `Cont_<g0>_<g1>_<g2>_<g3>`), `CATSeeBodyCont` listing our body ids, `Format`, `TimeStamp`, `ProjectHeader`,
   `GesToler`, `Indexe`, `Project` (obfuscated: not decoded), the feature containers (`CATPrtCont` OSMX: part, body,
   the feature that owns the CGM body), `CATMFBRP`, `CATBRepModeContainer`, `CATStdCont`. None of these are decoded
   for writing; the feature tree's link to the CGM body (CATMFBRP / naming) is the critical unknown. Two routes:
   - from scratch: decode each stream's grammar to the level of writing it (weeks; much guessing), or
   - from a part CATIA itself saved with one isolated solid ("datum" body, no history), its non-geometry streams
     studied field by field so the writer generates them; still guessed until CATIA opens the result.
3. **Tessellation (`CATCGRCont`)**: the CGR writer's mesh grammar inside the nested store, from the kernel's mesh of
   the B-rep (faces in CGM face order).
4. **Verification**: test files (box, cylinder, fillet part, NURBS part, one corpus round trip) in a git-ignored output
   folder, opened by the user in CATIA. Only that result decides "opens".
