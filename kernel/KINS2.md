# KINS v2: the viewer's display format (PLAN D4, T2.3)

Status: specification for the prototype (T2.3 stage A). Nothing here is written or read by the code yet.
One file format for every display source (STEP through brep, CATIA through cadcore, stored tessellation). `.mesh` (a
single block with LODS) is a KINS file with one part and one instance. Little-endian throughout.

## Declared quantization (user decision U3)

Named constants, one per language, equal by a test: `QUANT_BITS = 16` and `NORMAL_BITS = 12`
(C++ `cadcore/include/cadcore/kins2.hpp`, Rust `meshio::kins2`). The file header stores the values it was written with, so a reader
never assumes them.

* Positions: per part, per axis `q = round((x - lo) / (hi - lo) * (2^QUANT_BITS - 1))` inside the part's own box (lo, hi of the
  part's vertices of every level and edge points, f64 in the file; coarser levels can leave the level-0 box). Error per axis <= extent / (2 (2^QUANT_BITS - 1)); in
  Euclidean length <= **diag_part / (2 (2^16 - 1)) = 7.6e-6 of the part box diagonal** (a part is never larger than the model, so
  <= 7.6e-6 of the model diagonal too). Compare v1: f32 positions, relative error 6e-8 of the coordinate. At 3840 px across the
  diagonal this is 0.03 px worst case. A degenerate axis (extent 0) stores 0.
* Normals: octahedral, two unsigned integers of `NORMAL_BITS` bits each, one normal per vertex. Worst angular error of the
  quantization alone for 12 bits about 1.2e-3 rad (0.07 degrees); with the vertex split below the total deviation from the
  v1 corner normal is up to `NORMAL_SPLIT_DEG` + that = about 1.07 degrees (measured 1.02 on the corpus). v1: three i16 snorm per
  triangle corner (1.5e-5 per component).
* Where the normals of the corners that meet at a vertex differ by more than `NORMAL_SPLIT` (1 degree, same as the sharp
  edge test of the EDGE kind), the writer splits the vertex (same position, own normal), so a normal is a property of a vertex.
  Smooth surfaces keep shared vertices. Triangle geometry and face ids are unchanged by the split.
* Edge polyline points: the same quantization in the part's box. Instance transforms, box, chord and error stay f64/f32.

## Layout

```text
header
  "KIN2", u32 version = 2
  u32 parts, u32 instances, u32 levels (>= 1, level 0 full mesh), u32 faces (over all instances)
  u32 quant_bits, u32 normal_bits, f32 chord   (the error of each level is in its CHNK)
  f64 lo[3], f64 hi[3]            box of the placed full mesh
  u32 table_count, u32 body_offset  (the table starts at byte 92, 32 bytes per entry; the sections follow at body_offset)
table: per entry (32 bytes) u32 tag, u32 part, u32 level, u32 offset, u32 length, u32 a, u32 b, u32 reserved
  tags (4 ASCII bytes, as a u32): in any order, a reader skips unknown tags
  "PBOX" per part: f64 lo[3], f64 hi[3] (the quantization box)
  "CHNK" per part and level (the chunk table: each chunk is independently decodable and addressable by byte range,
          T2.5 streams chunks): a = vertex count, b = triangle count; payload:
            f32 error (deviation from level 0; 0 for level 0)
            u32 length of each of the five streams, then the streams:
            POS  vertex codec, 3 byte-lane columns (u16 x3 per vertex, QUANT_BITS used)
            NRM  vertex codec, 2 columns (u16 x2 per vertex, NORMAL_BITS used); length 0 = no normals
            IDX  index codec (below), 3 x triangle count corners
            FACE face ids, part-local, per triangle: zigzag varint of the difference to the previous triangle's id
            SRC  source ids (D6) of the part-local faces: u32 count, then per face a u32 (CGM id or STEP #id);
                 only in the level-0 chunk, length 0 when the file has none
  "EDGE" per part: u32 point count, u32 edge count; points as VTX codec (u16 x3, part box); per edge six u32 as
          in v1 (first point, points, kind, face a, face b, B-rep edge id; faces part-local, 0xFFFFFFFF none), zigzag-delta
          varint coded per column
  "INST" per instance u32 part, u32 face0, f64 m[9], f64 t[3] (as v1)
  "TREE" instance tree JSON (scene.js layout), "COLR" face colours (as v1)
```

## Feature tree in the tree JSON (T6.3)
A node of the `TREE` JSON may carry an optional `features` object (a CATPart's feature container, `CATPrtCont`); readers that do
not know it ignore it, no other field changes. It sits on the part's node (the root for a single part file).
```
"features": { "container": "CATPrtCont", "release": "V5R28SP6HF0", "complete": true,
  "list": [ { "id": 2, "kind": 0, "type": "MechanicalPart", "name": "Bracket",
              "parent": -1, "kids": [1, 3],
              "params": [ [name, typeName, valueText, unit], ... ],
              "links":  [ [attribute, [feature index, ...], otherText], ... ] }, ... ] }
```
- `list` is in object order of the container; `parent`, `kids` and the link targets are indices into `list`.
- `type` is the object's class name, or `"unknown <n>"` for an object the reader cannot decode (n = its object kind byte; kinds 3 and
  8 have no header, so `id` is 0 and `name` empty). Nothing is dropped.
- `kids` is the object's `_FtrList` relation (contained features in order), `parent` its inverse (first holder, -1 none).
- `params`: attributes that hold a value (reals in shortest round-trip text; the constants e7/e8/e9 of a real as 1/0/-1; object
  references as `ref <n> ...`; lists as `[a b]`; bytes as `bytes <n>`), the knowledgeware parameter of kind 2 objects as name `value`
  with its `unit` class (LENGTH, ANGLE, ...), and the object's extension entries with type `extension <code>`.
- `links`: every other relation value; `otherText` lists targets that are no object of the container (`#<id>`, `fd ...`, links).
- `complete: false`: the container could not be decoded in full (object kinds 3/8, OSMX format versions before 0xa0, forms not tabulated); the
  list then has one record per object frame with type, name and id where the header is understood, and no params, kids or links.
- Not read: parts without an OSMX `CATPrtCont` (R5..R17 SPEC/OSMN/OSMB containers) carry no `features` field.
Source: `cadcore/src/formats/catia/features.cpp`, `Scene::part_features`; check against the Python layer:
`cadcore/tools/feature_compare.py`.

### Vertex codec (own, meshopt-like)
Values are u16 lanes. A column is cut into blocks of 64 vertices. Per block and column: delta to the previous value
(first value of the block to the last value of the previous block), zigzag, then the block's maximum bit width `w`
(0..16, one byte) and the values bit-packed with `w` bits. Vertices are first ordered by the writer in first-use order, so
neighbours are close and deltas small.

### Index codec (own)
Triangles stay in the writer's order. A running `next` = number of vertices seen so far. For each corner
`d = next - index` (a new vertex has `d = 0` and increments `next`; an old vertex has `d >= 1`), emitted as a LEB128 varint of
`d` for new/old distinction plus recency (the vertices of the mesh are numbered in first-use order, so recent vertices have small
`d`). The writer renumbers the vertices of a chunk in first-use order (the POS/NRM columns follow). Prototype; replaced
by an edge-FIFO coder if the measurement shows a gain (the codec id is part of the version).

## What changes for readers
JS only reads KIN2 (`kernel/web/raster.js prepare`, with the codec in a new `kernel/web/kins2.js`). The decoded part
columns are Float32 positions (placed into the part box), Int16 corner normals expanded from vertex normals, until T2.4.
No `.mesh`/KINS v1 reader or writer remains in the product. The files are written with the extension `.kin2`. A local corpus of old files is converted by the test-only reader `meshio/tests/legacy_v1.rs` (example `v1_to_v2`), which `kins2_vs_v1.rs` compares against. Shared C++/Rust vectors: `kernel/testdata/kins2/NAME.in` and `NAME.kin2` (`meshio/tests/kins2_vectors.rs`, `cadcore/tests/test_kins2.cpp`); the C++ writer covers one part, one level and optional per-corner normals (vector `normals`), no edges.

## Mixed files (stored triangles next to B-rep parts)
A scene whose parts come from two sources is written in one file by `cgmir::view::merge` (kbrep): the triangles cadcore stores form
part 0 at the identity (levels from `brep::simplify`, no normals; the reader gives such a part its triangles' own normals when other
parts have normals), and each part shown from its exact B-rep is a part of its own with levels, per-vertex normals and edges, placed
by its node's matrix (a mirror or non-uniform scale is baked into the part). The error of a level is one number per file: the
largest over the parts, in world units. Instance ranges in the tree follow the placement order (stored part first).
A part below `cgmir::view::LEVEL_MIN_TRIANGLES` (1000) has no levels of its own: the table entries of its coarser levels point at the
bytes of its level-0 chunk (an entry may share another's offset), so a file with many small parts stays small.
