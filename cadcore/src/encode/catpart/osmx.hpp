// OSMX object stream (CATPrtCont, CATProdCont, ...) as a document of named objects: decode a stream, edit or
// generate the document, build the stream. Grammar and proof: research/cgm/CATPART_DOCUMENT.md.
//
//   stream    "OSMX" u8 version 82 00 u32 n options[n] u8 n+1 release [version >= 9f: e7 u8] [>= a6: "LS=0"]
//             u32 offset of the name table, links (7c 0c or 7c 03), compact, objects 7c 04, relations 7c 08,
//             extension records 7c 0b, fe, names 7c 02
//   frame     7c u8 tag u32 length (from the 7c) body
//   compact   0x81+v (v < 0x50) | d1..e4 two bytes (v < 0x1400) | 80 u32
//   name ref  0x34+i (i <= 201) | 32 u32 (i+1)
//
// Names are strings in the document; build() makes the name table in first-use order (objects, relations,
// extension records), then extra_names. decode(build(d)) == d, and build(decode(s)) == s for every stream the
// corpus holds of kinds 0, 2, 7 in formats >= 0xa0 (all CATPrtCont, all but one CATProdCont).
#pragma once

#include <cstdint>
#include <map>
#include <optional>
#include <string>
#include <vector>

#include "cadcore/bytes.hpp"

namespace cadcore::enc::catpart::osmx {

using Bytes = std::vector<std::uint8_t>;

// One value of an attribute, relation or extension record. Which fields hold data depends on `k`.
struct Value {
    enum class K : std::uint8_t {
        Null,     // fe
        F64,      // e6 + f64 (d)
        Const,    // e7 / e8 / e9 (n = the byte)
        Int,      // compact (n)
        Name,     // name ref (s)
        Obj,      // 0x18 object reference: compact n, target (tag e5 link / ec string / e8 2 bytes: b), [compact m]
        Raw,      // 0x0a bytes: compact z (n), b
        Fd,       // fd compact n, name s (another object's attribute)
        FdLink,   // fd e5 link b, compact n, name s (an object of another document)
        Index,    // 05 compact n (object index)
        Link,     // e5 link b; in relation values a compact follows (has_m, m)
        Guid,     // f6 + 16 bytes (b)
        Packed,   // u8 tag (n) 0xe8..0xef, then tag - 0xe6 bytes (b)
    } k = K::Null;
    std::uint64_t n = 0, m = 0;
    bool has_m = false;
    std::uint8_t tag = 0;
    double d = 0;
    std::string s;
    Bytes b;
    bool operator==(const Value&) const = default;
};

struct List {
    bool present = false;              // false: no value (fe)
    bool empty = false;                // compact 0
    std::uint64_t z = 0;               // the compact after the count
    std::vector<Value> items;
    Bytes raw;                         // kind 0x0a lists
    bool operator==(const List&) const = default;
};

struct Block {                         // type byte 3 bit 0x01: 88, reals, 3 compacts, k, refs, reals, k, refs
    std::vector<Value> r1, r2;
    std::uint64_t z[3] = {0, 0, 0};
    std::int64_t k1 = 0, k2 = 0;
    std::vector<std::string> refs1, refs2;
    bool operator==(const Block&) const = default;
};

struct Attribute {
    std::string name, type_name;
    std::uint64_t key = 0;
    Bytes type;                        // e8 + 2 bytes or e9 + 3 bytes
    bool is_list() const { return type.size() > 1 && (type[1] & 0x20); }
    std::uint8_t kind() const { return type.size() > 2 ? type[2] : 0; }
    Value one;                         // single value
    List list;                         // list value (is_list())
    std::optional<Block> block;
    bool operator==(const Attribute&) const = default;
};

struct Header {
    std::uint8_t f0 = 0, f1 = 0, mode = 0;
    std::string cls, name;
    std::uint32_t id = 0;
    std::optional<Bytes> guid;         // fe f6 GUID, else stamp
    std::uint64_t stamp = 0;
    std::uint8_t stamp_b = 0;
    std::uint64_t x8 = 0;              // f1 & 8
    std::uint64_t t[3] = {0, 0, 0};    // tag, two times
    std::vector<std::string> refs;     // f0 & 8
    enum class Link : std::uint8_t { None, Fd, Blob } link = Link::None;
    Bytes link_blob;
    std::uint64_t end = 0;
    bool operator==(const Header&) const = default;
};

struct Param {                         // kind 2 trailer: knowledgeware parameter
    std::uint64_t a = 0, kind = 0, b = 0;
    std::string unit;
    Value value;
    bool operator==(const Param&) const = default;
};

struct Trailer {
    std::optional<Param> param;
    std::optional<Bytes> guid;
    bool has_stamp = false;
    std::uint64_t stamp = 0;
    std::uint8_t stamp_b = 0;
    bool operator==(const Trailer&) const = default;
};

struct RelValue {
    std::string name;
    bool is_list = false;              // list type given as a count (a list given by fd is one value)
    Value one;
    std::vector<Value> items;          // list items; Null: fe alone
    std::vector<std::uint64_t> item_c; // the compact after each non-Null item
    bool empty = false;
    std::uint64_t z = 0;
    bool operator==(const RelValue&) const = default;
};

struct Relation {
    std::uint8_t f = 0;
    std::string ref;                   // f & 1
    std::uint64_t idx = 0;             // f & 2
    std::uint8_t b4 = 0;               // f & 4 without f & 1
    std::uint64_t c8 = 0;              // f & 8
    Value v4, v10, v40;                // f & 4, 0x10, 0x40: Link (no m) / Guid / Int
    std::vector<RelValue> values;
    bool closed = true;                // ends with fe
    bool operator==(const Relation&) const = default;
};

struct ExtEntry {                      // extension record entry: name, code, value by code
    std::string name;
    std::uint64_t code = 0;
    Value value;                       // code 0: Null; 2..5 Int; 6 F64/Const/Int; 11, 14 Name; 13 Packed
    bool operator==(const ExtEntry&) const = default;
};

struct Object {
    std::uint8_t kind = 0;             // 0, 2, 7
    Header header;
    std::vector<Attribute> attrs;
    bool closed = true;                // attribute list ends with fe (CATCatalogManager: no)
    Trailer trailer;
    std::optional<Relation> relation;
    std::optional<std::vector<ExtEntry>> ext;
    bool operator==(const Object&) const = default;
};

struct LinkEntry {
    std::uint64_t c = 0;
    std::vector<Bytes> links;
    std::optional<std::uint64_t> e6;
    bool operator==(const LinkEntry&) const = default;
};

struct Document {
    std::uint8_t version = 0xa7;
    Bytes options, release;
    std::optional<std::uint8_t> ls;
    std::uint8_t links_tag = 0x0c;
    std::uint64_t links_count = 0;
    std::vector<LinkEntry> links;      // links_tag 0x0c
    Bytes links_raw;                   // links_tag 0x03
    std::uint64_t count = 0;
    std::vector<Object> objects;
    std::vector<Relation> more_relations;
    std::vector<std::vector<ExtEntry>> more_ext;
    std::vector<std::string> extra_names;
    bool operator==(const Document&) const = default;
};

// Every name in the document (classes, object names, attribute names and values, units, relation and extension
// names, extra names) replaced where `to` maps it.
void rename(Document& doc, const std::map<std::string, std::string>& to);

// Throws DecodeError (Malformed, Unsupported for object kinds 3 and 8 and header layout B).
Document decode(ByteView stream);
Bytes build(const Document& doc);

}  // namespace cadcore::enc::catpart::osmx
