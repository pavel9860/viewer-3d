// Writer of the CATIA V5 storage container (formats/catia/store_format.hpp) for every document the encoders write: the
// V5_CFV2 stores of CGR and CATPart files and the V5_CFV3 store of binary 3DXML representations.
//
//   header    "V5_CFVn\0" u32be catalog offset, u32be catalog length, ff x 8, zeros, 00 00 00 02 5f 0d 0a 00 at 0x38
//   data      the streams' bytes and the storages' child lists, one segment each, in the layout's order
//   catalog   (older writers: zero padding of at least 1 KiB to a multiple of 1 KiB, counted in its length)
//             "CATIA_V5 CB0001\0", 4e, u16 1000, u16 0x40, u16 field21, u16 entry count, u16 last id, u32 field27,
//             u32 file size, zeros to 64, the nameless record of id 1, 8 zero bytes, then per entry: u32 parent, body,
//             u32 name bytes, name (UTF-16BE, 00 00), u32 record length, u32 id, u16 kind, body, u32 segment count,
//             segments { offset, length, length, 0, 0 }; then u32 catalog length, "CB__END\0"
//   body      u32 kind, u32 size, u32 0, three FILETIMEs (u32be low, high), u32 flags, 32 zero bytes (CFV3: one FILETIME)
//   storage   data = u32 length, u32 id, u32 child count, children by decreasing id { u32 14 + name bytes, u32 id,
//             u16 kind, u32 name bytes, name }
// Field 27's meaning is not established: every CGR has (catalog offset - 500); CATParts have other values (the layout
// carries it as "catalog offset less"). Field 21 is the entry count in CGRs, 12 in CATParts and binary .3DReps.
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <vector>

#include "cadcore/encode.hpp"

namespace cadcore::enc::v5_store {

using Bytes = std::vector<std::uint8_t>;

struct Entry {
    std::string name;                                // ASCII (control characters allowed: "\x03CATStorageProperty")
    std::uint32_t id = 0, parent = 0;                // ids consecutive from 2 in entry order; the root (id 2) has parent 0
    std::uint16_t kind = 0;                          // 1 storage, 2 stream
    Bytes own;                                       // a stream's bytes (storages: built from the children)
    const Bytes* big = nullptr;                      // a large stream, not copied
    std::array<std::uint64_t, 3> times{};            // FILETIMEs of the record body (CFV3: the first)
    std::uint32_t flags = 0;
    bool stored = true;                              // has data and one segment (CFV3: not the inner storages; an
                                                     // empty stream may have none)
    std::uint32_t offset = 0, size = 0;              // set by write: the data's place in the file
    const Bytes& data() const { return big ? *big : own; }
};

struct Layout {
    bool cfv3 = false;
    enum class Order { StoragesFirst, ById } order = Order::StoragesFirst;  // data order: CGR / CATPart (encode/v5_store.cpp)
    std::uint16_t field21 = 0;           // 0: the entry count
    std::uint32_t catalog_offset_less = 500;  // field 27 = catalog offset - this
    bool numbered_segments = false;      // segment ordinals 1..n (older writers) instead of 0
    std::uint32_t catalog_align = 0;     // at least this many zeros after "CB__END", to a multiple of it (older writers: 1024)
    bool defer_top_lists = false;        // ById: the lists of the root's storages after the root's streams (some writers)
    std::uint8_t mark = 2;               // byte 0x3b of the header mark (0 in some older files)
};

// The store of `entries` (in id order, ids consecutive from 2, the root first). Storages' data are filled in. Throws
// EncodeError(Unsupported) for a file of 4 GiB or more; `what` names the document in that message.
cadcore::Bytes write(const Layout& layout, std::vector<Entry>& entries, const char* what);

}  // namespace cadcore::enc::v5_store
