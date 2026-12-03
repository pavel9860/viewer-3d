// CATIA V5 exact geometry: the CGMGeom container stream ("CGM" = Dassault's geometric modeler).
//
// Location: the Data section whose class is `CGMGeom` carries the container GUID (item 3, four
// u32 in the Data stream's byte order); its geometry is the store stream named
// `Cont_<g0>_<g1>_<g2>_<g3>` (lower-case hex, no leading zeros).
//
// Stream header: u8 order (01 little-endian, 00 big-endian), u32 length of the rest, then one or two
// u32-length-prefixed version strings ("  V5R12-HCN:052003", "2015Fall@Prototype", ...), then
// root object ids and a record directory. Varint dialect: [i16 3] varint, [varint n, n root ids],
// 17 xx (no root list when 17 follows the first varint). Four record dialects occur (corpus counts in
// research/cgm/FINDINGS.md):
//
//   varint  (V5R8..V5R19, CXR6/7): directory  e5 0d 06 01 00 u32 level u32 size, then records
//           e5 0d|0f  u8 flags  u16 type  u32 length  u32 id  [i16 extra if 0f]  body[length]
//           chaining exactly over `size` bytes; record bodies use the varint encoding below.
//   compact (2009Fall and later): directory  a8 06 7a u32 level u32 size, then records
//           u8 marker  u8 flags  u8 type  length  id-field  body[length]
//           marker high nibble b -> 1-byte length, a -> 4-byte length; low nibble = length width +
//           id-field width. Type codes are one fixed enumeration (cgm.cpp, compact_class). Levels
//           74..82: the id field is the signed delta from the previous id (compact integer,
//           cgm_compact.hpp); 2009Fall (levels 83..85) ids are absolute. Bodies: 2011 and later
//           decode through cgm_compact (per-file feature bytes after the version strings,
//           `Stream.features`), 2009Fall through cgm_compact2009.
//   fixed   (CXR4/5, CGA-V2R4): fixed-width records  u32 id  u16 type  b3 00 ...; recognised
//           but not framed yet (the header's padding before the length varies).
//
// Varint integers (record bodies of the varint dialect): a byte >= 0x80 is the value & 0x7f; any
// other byte t is a tag whose bits 3..6 say which of the value's bytes 0..3 follow (absent bytes are
// zero): `30 84 02` = 0x028400. Streams of the oldest varint releases write some counts as raw u32.
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "cadcore/bytes.hpp"

namespace cadcore::formats::catia::cgm {

enum class Dialect { Varint, Compact, Fixed };
const char* dialect_name(Dialect d);

struct Record {
    std::uint32_t id = 0;      // object id (compact levels 74..82: previous id + the id field's signed delta)
    std::uint16_t type = 0;    // class number (compact: from its type code, 0 when not mapped)
    std::uint8_t code = 0;     // compact: the type code as written
    std::uint8_t flags = 0;
    std::size_t offset = 0;    // of the record header in the stream
    ByteView body;
};

struct Stream {
    Dialect dialect = Dialect::Varint;
    bool big = false;            // byte order of fixed-width fields
    std::string version;         // first version string of the header
    std::uint32_t level = 0;     // directory level
    bool varint_bodies = true;   // record bodies use the varint-dialect body grammar
    std::vector<std::uint32_t> roots;  // varint dialect: root object ids named by the header
    std::vector<std::uint8_t> features;  // compact: header bytes between the version strings and the directory
    std::vector<Record> records;
    std::size_t end = 0;         // first byte after the records (start of the trailer)
};

// The CGMGeom stream of a V5 store, or why the document has none (`why` is never empty when `data` is).
struct StreamLookup {
    std::optional<std::vector<std::uint8_t>> data;
    std::string why;
};
StreamLookup locate_stream(ByteView file);
// The CGMGeom stream of a V5 store; nullopt when the document has none (locate_stream says why).
std::optional<std::vector<std::uint8_t>> find_stream(ByteView file);

// The id lists of the part's CATSeeBodyCont container (body records of the CGM stream): a sequence of
// u32 n, n x u32 id (3 or 5 lists in all 1,500 parts of the corpus that have one), in the Data
// stream's byte order. Empty when the part has none; throws DecodeError when the lists do not fill it.
std::vector<std::vector<std::uint32_t>> see_body_lists(ByteView file);

// Splits a CGM stream into records. Throws DecodeError when the stream fits no dialect or a
// record does not chain to the directory's size, and Unsupported for the fixed dialect (dialect
// set, no records).
Stream frame(ByteView stream);

// One varint integer at `k` (advanced). Throws DecodeError past the end.
std::uint32_t varint(ByteView b, std::size_t& k);

// Compact signed integers (compact dialect). Low bits of the first byte x: 01: +(x >> 2); 11: -(x >> 2) - 1;
// 00 / 10: + / -(v) - 1 with v in the n = (x >> 2 & 3) bytes that follow and x's high nibble above them; n = 0 (x = 10 / 12,
// in records with references 16 M apart): v in four bytes.
std::size_t compact_int_size(std::uint8_t x);
// The integer at `k` (advanced). Throws DecodeError past the end.
std::int64_t compact_int(ByteView b, std::size_t& k);

}  // namespace cadcore::formats::catia::cgm
