// CATMFBRP container (B-rep naming: which CGM cells each feature produced, with their persistent labels), the form
// V5R28 writes (research/cgm/CATPART_DOCUMENT.md). Little-endian.
//
//   stream  0f 00, u32 1, u8 0, u32 N, N nodes, u32 M, M leaves, u32 0, u32 K, K tail records, u16 n, n u32 keys,
//           8 zero bytes
//   record  u16 kind, u32 entry, u32 length, body (nodes kind 2, leaves kind 3, tail records kind 5 with a key)
//   node    u8 0, 8-byte stamp, u16 4, u32 feature object id (CATPrtCont), u8 solid, u32 n, n child entries, u16 0,
//           cell, 6 zero bytes
//   leaf    u32 parent entry, u8 0, u16 0, label (u16 L; L != 0: u32 n, n bytes, L = 4 + n), u16 0, u16 solid face,
//           u16 m, m u32 tail keys, cell, u8 0
//   tail    cell, u32 1, u16 n, n bytes of label
//   cell    u16 1, u16 4, u32 CGM id
// decode(build(d)) == d; build(decode(s)) == s for every stream of that form (the 19 V5R28 datum-solid parts, 78 of
// the 407 corpus parts). Other forms (older releases) are refused as Unsupported.
#pragma once

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

#include "cadcore/bytes.hpp"

namespace cadcore::enc::catpart::mfbrp {

using Bytes = std::vector<std::uint8_t>;

struct Node {
    std::uint16_t kind = 2;
    std::uint32_t entry = 0;
    std::uint8_t stamp[8] = {};
    std::uint32_t feature = 0;         // CATPrtCont object id
    std::uint8_t solid = 0;
    std::vector<std::uint32_t> children;  // leaf entries
    std::uint32_t cell = 0;            // CGM id of the feature's body
    bool operator==(const Node&) const = default;
};

struct Leaf {
    std::uint16_t kind = 3;
    std::uint32_t entry = 0, parent = 0;
    std::optional<std::string> label;  // none: L = 0
    std::uint16_t solid_face = 0;
    std::vector<std::uint32_t> keys;   // tail records this leaf names
    std::uint32_t cell = 0;
    bool operator==(const Leaf&) const = default;
};

struct TailRecord {
    std::uint16_t kind = 5;
    std::uint32_t key = 0, cell = 0;
    std::string label;
    bool operator==(const TailRecord&) const = default;
};

struct Document {
    std::vector<Node> nodes;
    std::vector<Leaf> leaves;
    std::vector<TailRecord> tail;
    std::vector<std::uint32_t> keys;   // closing key list
    bool operator==(const Document&) const = default;
};

Document decode(ByteView stream);      // DecodeError: Malformed, Truncated, Unsupported (another form)
Bytes build(const Document& doc);

}  // namespace cadcore::enc::catpart::mfbrp
