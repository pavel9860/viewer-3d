# CATPart document layer: grammar notes for the writer

Evidence for the default release (V5R28): the 19 corpus parts that CATIA saved as one STEP-imported datum solid. Their
feature tree is the same, objects by class: MechanicalPart, HybridBody, DefaultValuesBag, MechanicalPartProperties
(VOLUME, AREA, MASS), 3 GSMPlane + GSMInternal, 3 PartAlgoConfigs, GSMTool "Open_body", Solid "MANIFOLD_SOLID_BREP #n";
product: ASMPRODUCT, PRDBAGREP, PRDREP. Many are copies of one box (the same CGM), so geometric variety is small.
The target release is an encoder option; other releases are added only with their own corpus evidence.

## CATIA1 streams
- `Project`: an autokey XOR cipher, seed 0xff (p[i] = c[i] ^ p[i-1]). Items, split by `ProjectHeader` (u32le lengths):
  "Part CXR1 WEEK 52 livraison 19 decembre", "Part V5R2" .. "Part V5Rnn" (the release history, with V5R8_SP1 and
  V5R8_SP3), "CompoundFlagOn", "R5_DocId_Flags". The last "Part V5Rnn" is the saving release. 28 of the 29 corpus
  variants decode fully; one has a 19th item past the count that is not printable (unexplained).
- `Format`: 6 x u32le: 0x1acf45e, 1, 0xf0, 2, 2, item count of Project.
- `Data`: one section per container: item 1 (8 bytes), item 2 "class\0superclass\0", item 3 GUID (16 bytes, the stream
  name Cont_<g0>_<g1>_<g2>_<g3> as four u32be); section 0 is AppliCont (V5USERID).

## Containers of a datum-solid part
CATCompoundCont (no stream), CATProdCont (OSMX), CATPrtCont (OSMX), CGMGeom, CATMFBRP, CATSeeBodyCont, CATBRepModeContainer,
CATStdCont, CATCGRCont (a nested V5_CFV2 store). Across the 19 parts CATStdCont is byte-identical; the others vary
only in a minority of bytes (document GUID, stamps, ids, names, the geometry).

- CATSeeBodyCont (24 bytes): u32le 1, u32le CGM id of the body (type 500 record), 16 zero bytes. (Several bodies: not
  yet seen.)
- CATBRepModeContainer: u32le tables keyed by CATPrtCont object tags (below), ffffffff for an empty slot: a hash table
  (layout and hash function not yet decoded).

## OSMX object header (CATPrtCont, layout A)
`<kind 2> <class> <name> ea <u32 id> 80 <u32 stamp> [82] 80 <u32 tag> 80 <u32 d> 80 <u32 d> 03 <8x>`: ids 1, 2, ... in
order; stamps increase (one document counter, high half constant); tags are the ids that CATBRepModeContainer uses;
d is one document-wide value. The stream opens with a 7c 0c table of 46-byte document links (e5 2e) to the startup
catalogs.

## CATMFBRP (B-rep naming): grammar parsed exactly in all 19 parts (doc/mfbrp.py)
Little-endian. `0f 00`, u32 1, u8 0, u32 N, N node records, u32 M, M leaf records, the tail.
- record: u16 kind, u32 entry, u32 length, `length` bytes; records follow each other with no gap (952 of 952 pairs).
- node (kind 2), one per feature with a result: u8 0, 8-byte stamp (u32 document value, as in the OSMX headers, and
  u32 counter), u16 4, u32 CATPrtCont object id of the feature, u8 1 for a solid (0 for a reference plane), u32 n, n
  child leaf entries, u16 0, cell (u16 1, u16 4, u32 CGM id of the feature's body, type 500), 6 zero bytes.
  In order: xy-, yz-, zx-plane (objects 9, 11, 13), then the Solid (object 19).
- leaf (kind 3): u32 parent node entry, u8 0, u16 0, label (u16 L, then when L != 0 u32 n and n characters, L = 4 + n),
  u16 0, u16 1 for a solid face (0 for a plane cell), u16 m, m u32 keys of tail records, cell (u16 1, u16 4, u32 CGM
  id), u8 0. A plane's leaves: its face (no label), its 4 edges "2".."5". The solid's leaves: its faces "1".."n" in the
  order of the faces in the CGM shell record (all 19 parts).
- entries: numbered from 5 in record order (node, then its children's entries right after it).
- tail: u32 0, u32 count, records (u16 5, u32 key, u32 length, body: cell, u32 1, label as u16 n + characters); keys
  1..4: three CGM points (type 14) and one edge curve (type 192), labelled "0"; in 11 parts a fifth record (key 30, 41,
  ...: the value a face leaf lists; a type 150 cell labelled "19"); then u16 4, u32 1, 2, 3, 4, and 10 zero bytes.
  Open: what the fifth record and the leaves that name it stand for (48 of 743 faces; a writer leaves them out).

Prototype readers (Python, research only): doc/v5.py (catalog with control-character names, Data sections), doc/osm.py
(OSMX objects and name table), doc/conts.py (container streams by class), doc/rel.py (saving release from Project).
