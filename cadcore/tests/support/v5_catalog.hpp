// The whole catalog of a CATIA V5 store (formats/catia/store_format.hpp), as the tests read it to compare written stores
// with the corpus field by field: CFV2 (CGR, formats/catia/cgr_document.hpp) and CFV3 (binary 3DXML representation,
// formats/catia/uvr_document.hpp), whose catalog starts at 0x40 and continues at the header's catalog offset.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "cadcore/bytes.hpp"

namespace testsupport::v5 {

using Bytes = std::vector<std::uint8_t>;

inline std::uint32_t be32(const Bytes& b, std::size_t at) { return cadcore::load_be<std::uint32_t>(b.data() + at); }

struct Segment {
    std::uint32_t offset, length, length2, logical, ordinal;
};

struct Entry {
    std::size_t at = 0;          // of the descriptor, in the joined catalog
    std::uint32_t parent = 0;
    Bytes descriptor_body;       // after the parent
    std::string name;            // ASCII of the UTF-16BE name
    std::uint32_t record_length = 0, id = 0;
    std::uint16_t kind = 0;
    Bytes record_body;           // from +10 to the segment count
    std::vector<Segment> segments;
};

struct Catalog {
    int generation = 0;          // 2 or 3
    std::uint32_t offset = 0, length = 0;  // of the header
    std::size_t head_bytes = 0;       // bytes of the catalog at 0x40 (CFV3)
    Bytes bytes;                 // the whole catalog
    std::vector<Entry> entries;
};

inline Catalog read_catalog(const Bytes& f) {
    Catalog c;
    c.generation = f[6] - '0';
    c.offset = be32(f, 8);
    c.length = be32(f, 12);
    const std::uint32_t total = be32(f, f.size() - 12);
    c.head_bytes = total - c.length;
    c.bytes.assign(f.begin() + 0x40, f.begin() + 0x40 + std::ptrdiff_t(c.head_bytes));
    c.bytes.insert(c.bytes.end(), f.begin() + c.offset, f.begin() + c.offset + c.length);
    const std::size_t body = c.generation == 3 ? 20 : 72;
    std::size_t p = 64 + be32(c.bytes, 64) + 8;  // the nameless record of id 1, then 8 zero bytes
    while (p + 12 < c.bytes.size()) {
        Entry e;
        e.at = p;
        e.parent = be32(c.bytes, p);
        e.descriptor_body.assign(c.bytes.begin() + std::ptrdiff_t(p + 4), c.bytes.begin() + std::ptrdiff_t(p + 4 + body));
        const std::size_t nb = be32(c.bytes, p + 4 + body);
        for (std::size_t i = 0; i + 2 < nb; i += 2) e.name += char(c.bytes[p + 8 + body + i + 1]);
        const std::size_t r = p + 8 + body + nb;
        e.record_length = be32(c.bytes, r);
        e.id = be32(c.bytes, r + 4);
        e.kind = cadcore::load_be<std::uint16_t>(c.bytes.data() + r + 8);
        e.record_body.assign(c.bytes.begin() + std::ptrdiff_t(r + 10), c.bytes.begin() + std::ptrdiff_t(r + 10 + body));
        const std::uint32_t n = be32(c.bytes, r + 10 + body);
        for (std::uint32_t k = 0; k < n; ++k) {
            const std::size_t s = r + 14 + body + 20 * std::size_t(k);
            e.segments.push_back({be32(c.bytes, s), be32(c.bytes, s + 4), be32(c.bytes, s + 8), be32(c.bytes, s + 12), be32(c.bytes, s + 16)});
        }
        c.entries.push_back(std::move(e));
        p = r + c.entries.back().record_length;
    }
    return c;
}

// An entry's data (its segments joined).
inline Bytes data_of(const Bytes& f, const Entry& e) {
    Bytes out;
    for (const Segment& s : e.segments) out.insert(out.end(), f.begin() + s.offset, f.begin() + s.offset + s.length);
    return out;
}

}  // namespace testsupport::v5
