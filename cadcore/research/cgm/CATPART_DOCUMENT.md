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

## CATMFBRP (B-rep naming)
Names the CGM cells the features use: the bodies of the three reference planes (CGM bodies 2, 35, 68: one face, four
edges each, so the CGM stream carries them too), the solid's body (332) and its faces, which get the labels "1".."6"
(u16 5, u32 1, one character). Cell reference: `01 00 04 00 <u32 CGM id>`. The record framing around the references
(kinds 0x18 / 0x1d, entry numbers, parent entry) is not yet settled: the labels "1".."6" sit next to ids 96 (an edge),
301, 323, 327, 310, 325, so the record boundary is not at the reference.

Prototype readers (Python, research only): doc/v5.py (catalog with control-character names, Data sections), doc/osm.py
(OSMX objects and name table), doc/conts.py (container streams by class), doc/rel.py (saving release from Project).
