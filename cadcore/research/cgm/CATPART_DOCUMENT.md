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

## CATMFBRP (B-rep naming): grammar parsed exactly in all 19 parts (doc/mfbrp.py; C++ encode/catpart/mfbrp.cpp)
C++ codec byte-exact (`cadcli osmxrt`): 19 of 19 datum-solid parts, 78 of 407 corpus parts; the other 329 use other
forms (251 another header, 60 longer node ends, ...) and are refused, not misread. The tail ends with 8 zero bytes.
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
  ...: the value a face leaf lists; a type 150 cell labelled "19"); then u16 4, u32 1, 2, 3, 4, and 8 zero bytes.
  Open: what the fifth record and the leaves that name it stand for (48 of 743 faces; a writer leaves them out).

Prototype readers (Python, research only): doc/v5.py (catalog with control-character names, Data sections), doc/osm.py
(OSMX objects and name table), doc/conts.py (container streams by class), doc/rel.py (saving release from Project).

## CATBRepModeContainer
u32le: 4, 2, 2, 0; an array of 17 (`18 3 2 3 18 3 -1 19 -1 3 -1 -1 -1 3 -1 -1 -1`, the same in all 19 parts); 10 and
10 key slots holding the tags of MechanicalPart, HybridBody, GSMTool, the three planes and the Solid (-1 empty); 17
values (CATPrtCont object ids 9, 11, 13, 19, 3 and 7); 7 zero words. The slot of a key depends on the tag's value (the
hash is not decoded: tag modulo 2..39 does not explain it). A writer that uses the tags of one corpus part can write
the table CATIA wrote for exactly those tags.

## CATPrtCont (datum-solid part)
From `7c 04` to `7c 0b` the stream is the same in 18 of the 19 parts once its numbers are tokenised; the 19th differs
only where a number is small enough for the 2-byte compact form. The numbers:
- T, the save time (Unix seconds, u32), in every object header (twice) and in the document GUID;
- the document GUID (`f6` + 16 bytes): u32 machine, u32 process (the same in all 19: one machine), u32 T, u32 counter;
- stamps: one counter (high half per session, low half increasing), two per object (header, trailer);
- tags: a second counter, one per object (0x6a29..0x6a43 in one part); objects name others by tag (MechanicalPart
  -> MechanicalPartProperties, HybridBody -> Solid, each plane -> its GSMInternal), as does the relation block;
- the constants 0x1624, 0x1601 (each plane) and -1.
Around it: the OSMX header (release string "V5R28SP6HF0", then `LS=0R`, once `LS=0O`), the `7c 0c` table of 12
startup-catalog links (identical in all 19), the `7c 0b` extension records (identical but for the solid's
colour, RGBA c0c0c0ff, f3f3f3ff, ...; earlier read here as uninitialised memory, which was wrong), and the name table (the same names but the part's and the solid's).

## CATProdCont
The same pattern, with document links `e5 33` (51 bytes: document GUID, T, counter) and a name table that shares
equal strings (part number = nomenclature leaves one entry out and shifts later indices). Byte templates therefore do
not generalise: the writer needs an OSMX encoder (name pool, chunks, relations) proven by re-encoding corpus streams.

## OSMX stream, top level: re-encoded byte-exact in all 3413 OSMX streams of the corpus (doc/osmx.py)
Every container type and every release from V5R17 (format 0x9c) to V5R33. Little-endian.
- `OSMX`, u8 format version (0x9c..0xa7; V5R28 = 0xa7), `82 00`, u32 n, n bytes of options
  (`NOTHING-CNEXTINFOS-UpdateVersion-StreamBlock-SafeEarlyBlock[-StrongEarly]`), u8 n+1, release string
  (`V5R28SP6HF0`; V5R25 adds ` built on <date>`);
- version >= 0x9f: `e7`, u8 (4 or 5); version >= 0xa6: `LS=0`;
- u32 offset of the name table;
- link frame (`7c 0c`; `7c 03` in old streams), a compact number, the objects frame `7c 04`, the relations frame
  `7c 08`, the frame `7c 0b`, `fe`, the name table `7c 02`.
- frame: `7c`, u8 tag, u32 length counted from the `7c`, body.
- compact number: 0..0x4f one byte 0x81+v; below 0x1400 two bytes 0xd1+(v>>8), v&255 (lead bytes d1..e4);
  otherwise `80` + u32. Every number in every stream uses the shortest form.
- name table: a compact count, then names: u8 len+1 and the bytes for names up to 48 bytes, else `00`, u32 len,
  bytes.
- objects frame: `7c 05` object frames, then `de`. Object frame: u8 kind (0, 2, 3, 7, 8), then for kinds 0/2/7 a
  header frame `7c 06` and one or more attribute frames `7c 07`, then a trailer.
- name references (classes, names): one byte 0x34+i for i <= 201, else `32` + u32 (i+1).
- The compact number after the links is the id counter: never below the highest object id (all 1191 streams that
  decode), equal to it in 775; larger where objects were deleted. A writer numbering objects 1..n writes n.

### OSMX objects (format >= 0xa0): kinds 0, 2, 7 re-encoded byte-exact, 532302 of 532302 (doc/osmx.py)
Token codec: every field is read as a typed token (compact number, name reference, `ea` u32 id, `f6` GUID, `e5`
link = u32 length + bytes, `ec` short string = u8 length + bytes, raw bytes) and written back in its one canonical
form; the round trip is byte-exact for every kind 0/2/7 object in the corpus.
- object frame `7c 05`: u8 kind, header frame `7c 06`, attribute frame `7c 07`, trailer.
- header (layout A; layout B, which starts with a name reference, occurs only in formats 0x9c..0x9f):
  u8 f0, u8 f1, class ref, name ref, `ea` u32 object id, (stamp compact + u8) or (`fe` `f6` GUID),
  [f1 & 8: compact], three compacts (tag, then two times), u8 mode, [f0 & 8: compact n, n refs],
  [`e5` link or `fd`], compact.
- attributes: until `fe`: name ref, compact, type code (`e8` + 2 bytes or `e9` + 3 bytes), type-name ref, value,
  `fe`. Type byte 1 bit 0x20: a list (compact n; when n > 0 a compact 0 and n values; kind 0x0a lists are n raw
  bytes). Type byte 2 is the value kind: 0x07/0x15 real (`e6` + f64, or `e7`/`e8`/`e9`, or a compact), 0x12/0x1d
  name ref, 0x18 object reference (compact, then `e5` link, `ec` string or `e8` + 2 bytes; a compact more in a
  list), 0x0a bytes, others a compact; `fe` is no value. Type byte 3 bit 0x01 adds `88`, a real list, three zeros,
  a signed count k (-k refs), a real list, a signed count k (-k refs). The list ends with `fe`, except in
  CATCatalogManager objects (2970 of 2970), where it does not.
- trailer: kind 0/7: stamp compact + u8, or `fe` `f6` GUID, or nothing (mostly when the header has a link).
  Kind 2 (knowledgeware parameters: LENGTH, Real, String, Boolean, ...): compact, value kind, compact, name ref,
  value of that kind, then compact + u8, or `fe` `f6` GUID, or nothing.
- Kinds 3 and 8 (no header frame; 10334 and 168 objects) are not decoded; the datum-solid parts use none.

### OSMX relations (frame `7c 08`)
One `7c 09` frame per object, in object order (record k belongs to object k: true in every decodable record,
18,000 checked in V5R28), each holding a head and one `7c 0a` frame. Head: u8 f; f&1: name ref; f&2: compact;
f&4: (with f&1: a value) else u8 (0 or 1) and a value; f&8: compact; f&0x10, f&0x40: a value (value = `e5` link,
`f6` GUID or compact). The `7c 0a` body gives values to the object's link attributes (kinds 0x17, 0x1a, written
`fe` in `7c 07`): name ref, then a value (compact, `fd` + compact + ref, or `e5` link), or for a list type a
compact n, compact 0, n items; ends with `fe` (or the frame ends). Value: compact; `fd`, an object (compact index, or `e5` link + compact
for an object of another document), name ref (that object's attribute: a list attribute given as `fd` points at another object's list instead of
holding a count); `05` + compact (object index); `e5` link + compact. List item: a value and a compact, or `fe`
alone (no item).

### Link frame (`7c 0c`)
Compact count, then entries: compact, one or more `e5` links, optional `e6` + compact. In 2987 streams the count
is the number of entries in all 1015 streams that decode (the 16 exceptions seen earlier were misread streams).

### Extension records (frame `7c 0b`)
One record per object, in object order (record count = object count in every stream that parses: all 1501 OSMX
streams of the corpus list). Record: compact n, n entries: name ref, compact code, value by code: 0 none;
2..5 compact; 6 real (`e6` + f64, `e7`/`e8`/`e9`); 11, 14 name ref; 13 packed: u8 tag 0xe8..0xef, then
tag-0xe6 bytes (the solid's colour is `ec` 84 03 R G B A under VPMesh). Examples: FromCATPart/IsRoot (code 2,
value 1) on the product, VPGlobal/FromArtToShape on planes, VPMesh (colour) on the solid,
FeatureForColor/SelectingFeatureForColorUuid on coloured faces. The names they use come last in the name table.

### Semantic layer (doc/osmx_sem.py)
decode(stream) gives a document: header fields, link-table entries, and objects with named fields (kind,
flags, class, name, id, stamp or GUID, tag and times, mode, refs, link), typed attributes (name, key, type code,
type name, value or list, block), trailer (knowledgeware parameter: unit, kind, value), relation (head, values by
attribute name) and extension record. Names are strings; the name table is not kept: build() makes it in
first-use order (objects, relations, extension records) and then appends the names no record uses
(document['extra_names']). This order reproduces every table that decodes.
doc/osmx_sem_generate.py edits decoded documents (renames the part and solid, moves every stamp), builds them
and decodes them back: the result equals the edited document, the new names are in the table and the old ones
are gone (38 of 38 datum-solid streams). Whether CATIA accepts such files is not yet tested.

### Whole streams (doc/osmx_sem.py decode/build; doc/osmx.py token codec)
Semantic decode/build, byte-exact: 38 of 38 streams of the datum-solid parts; all V5R28 parts that load (76
CATPrtCont, 76 CATProdCont; 5 of the 81 listed no longer open as CATIA files); corpus-wide (all V5 releases in the list): 407 of 407
CATPrtCont, 406 of 407 CATProdCont (the other holds a kind-8 object), 202 of 851 other OSMX containers.
Open: kinds 3 and 8; layout B (formats before 0xa0); other container types; link-frame counts (16 streams;
entries are read to the frame end, the count is kept as given).

## CATIA test: generated feature data (cadcli catpartgen)
`cadcli catpartgen IN OUT --part N --product N --solid N --colour RRGGBBAA [--stamps D]` decodes a part's CATPrtCont
and CATProdCont, renames the part, product and solid wherever their names occur, sets the solid's colour (VPMesh
extension record), optionally moves every object stamp, and builds both streams with the OSMX codec; all other streams
are kept. Without options the output is byte-identical to the input. Test files 4A (names, colour) and 4B (also
stamps + 4096) from the first datum-solid part: CATIA's verdict pending. The display mesh (CATCGRCont) keeps its own
colour, so in visualisation mode the old colour may show.
