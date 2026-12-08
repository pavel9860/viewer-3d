#include "encode/cgr_store.hpp"

#include <cstring>
#include <string>

#include "encode/common.hpp"
#include "formats/catia/cgr_document.hpp"
#include "formats/catia/store_format.hpp"

namespace cadcore::enc::cgr_file {
namespace {

namespace doc = formats::catia::cgr;
namespace st = formats::catia::store;
using Bytes = std::vector<std::uint8_t>;

// File header after the 32 bytes of formats/catia/store.hpp: zeros up to kHeaderMark, which closes it; the data starts
// at kDataStart. Catalog: the block name, kCatalogFields, then the record of id 1 (no name, no segments) and
// kCatalogGap zero bytes before the entries. All as in the 24 corpus files.
constexpr std::size_t kDataStart = 0x40;
constexpr std::size_t kHeaderMarkAt = 0x38;
constexpr std::uint8_t kHeaderMark[8] = {0x00, 0x00, 0x00, 0x02, 0x5f, 0x0d, 0x0a, 0x00};
constexpr std::uint8_t kCatalogTag = 0x4e;
constexpr std::uint16_t kCatalogVersion = 1000;
// u32be at catalog byte 27: the catalog offset less this in every corpus file (its meaning is not established).
constexpr std::uint32_t kCatalogOffsetLess = 500;
constexpr std::size_t kCatalogFieldsEnd = 64;
constexpr std::size_t kNamelessRecord = 86;  // id 1: length, id, kind 0, 72 zero bytes, no segments
constexpr std::size_t kCatalogGap = 8;
constexpr std::size_t kRecordBytes = 106;     // a record with one segment; each entry is preceded by a 76-byte descriptor:
                                              // the parent id and the 72 bytes the record repeats from +10
constexpr std::uint32_t kRootFlags = 0x80000011u, kFlags = 0x11u;

void put_u16be(Bytes& b, std::uint16_t v) { b.insert(b.end(), {std::uint8_t(v >> 8), std::uint8_t(v)}); }
void put_u32be(Bytes& b, std::uint32_t v) { b.insert(b.end(), {std::uint8_t(v >> 24), std::uint8_t(v >> 16), std::uint8_t(v >> 8), std::uint8_t(v)}); }
void put_u32be_at(Bytes& b, std::size_t at, std::uint32_t v) {
    for (int k = 0; k < 4; ++k) b[at + std::size_t(k)] = std::uint8_t(v >> (24 - 8 * k));
}
void put_text(Bytes& b, const char* s, std::size_t n) { b.insert(b.end(), s, s + n); }
// UTF-16BE with the 00 00 terminator (the names are ASCII).
Bytes utf16(const std::string& s) {
    Bytes b;
    for (char c : s) b.insert(b.end(), {0, std::uint8_t(c)});
    b.insert(b.end(), {0, 0});
    return b;
}

struct Entry {
    std::string name;
    std::uint32_t id, parent;
    std::uint16_t kind;
    Bytes own;                                  // a stream's bytes (storages: built from the children)
    const std::vector<std::uint8_t>* big = nullptr;  // a large stream, not copied
    std::uint32_t offset = 0, size = 0;
    const Bytes& data() const { return big ? *big : own; }
};

// FNV-1a over the bytes, from `seed`.
std::uint64_t fnv(const std::vector<std::uint8_t>& a, const std::vector<std::uint8_t>& b, std::uint64_t seed) {
    std::uint64_t h = seed;
    for (const auto* v : {&a, &b})
        for (std::uint8_t x : *v) h = (h ^ x) * 0x100000001b3ull;
    return h;
}

void put_body(Bytes& b, const Entry& e) {  // the 72 bytes a descriptor and a record share
    const bool root = e.parent == 0;
    put_u32be(b, e.kind);
    put_u32be(b, e.size);
    put_u32be(b, 0);
    for (int k = 0; k < 3; ++k) {
        const std::uint64_t t = root && k ? 0 : kTimestamp;
        put_u32be(b, std::uint32_t(t));
        put_u32be(b, std::uint32_t(t >> 32));
    }
    put_u32be(b, root ? kRootFlags : kFlags);
    b.insert(b.end(), 32, 0);
}

}  // namespace

std::vector<std::uint8_t> write_store(const Document& d) {
    // The root storage's name: 16 bytes of hash, as 32 hex digits after a dot.
    std::uint8_t id[16];
    for (int half = 0; half < 2; ++half) {
        const std::uint64_t h = fnv(d.scene_graph, d.surfacic_reps, half ? 0x84222325cbf29ce4ull : 0xcbf29ce484222325ull);
        for (int k = 0; k < 8; ++k) id[8 * half + k] = std::uint8_t(h >> (56 - 8 * k));
    }
    std::string root_name = ".";
    for (std::uint8_t x : id) root_name += "0123456789abcdef"[x >> 4], root_name += "0123456789abcdef"[x & 15];

    // The header record of the Header container.
    Bytes header;
    header.push_back(0xff);
    for (int k = 0; k < 4; ++k) header.push_back(std::uint8_t((doc::kHeaderRecordBytes - 1) >> (8 * k)));
    header.insert(header.end(), id + 8, id + 12);
    header.insert(header.end(), std::begin(doc::kHeaderFields), std::end(doc::kHeaderFields));
    for (float v : d.box) {
        std::uint32_t u;
        std::memcpy(&u, &v, 4);
        for (int k = 0; k < 4; ++k) header.push_back(std::uint8_t(u >> (8 * k)));
    }
    header.insert(header.end(), std::begin(doc::kHeaderTail), std::end(doc::kHeaderTail));

    auto bytes = [](const std::uint8_t* p, std::size_t n) { return Bytes(p, p + n); };
    std::vector<Entry> e = {
        {root_name, 2, 0, st::kStorage, {}},
        {doc::kMain, 3, 2, st::kStream, bytes(doc::kMainStamp, sizeof doc::kMainStamp)},
        {doc::kDescribe, 4, 2, st::kStorage, {}},
        {doc::kDescribe, 5, 4, st::kStream, bytes(doc::kContainerStamp, sizeof doc::kContainerStamp)},
        {doc::kMainDataStream, 6, 4, st::kStream, bytes(doc::kDescribeData, sizeof doc::kDescribeData)},
        {doc::kHeader, 7, 2, st::kStorage, {}},
        {doc::kHeader, 8, 7, st::kStream, bytes(doc::kContainerStamp, sizeof doc::kContainerStamp)},
        {doc::kMainDataStream, 9, 7, st::kStream, std::move(header)},
        {doc::kSceneGraph, 10, 2, st::kStorage, {}},
        {doc::kSceneGraph, 11, 10, st::kStream, bytes(doc::kContainerStamp, sizeof doc::kContainerStamp)},
        {doc::kMainDataStream, 12, 10, st::kStream, {}, &d.scene_graph},
        {doc::kSurfacicReps, 13, 10, st::kStream, {}, &d.surfacic_reps},
    };
    auto at = [&](std::uint32_t entry_id) -> Entry& { return e[entry_id - 2]; };
    // A storage's data: its children by decreasing id.
    for (auto it = e.rbegin(); it != e.rend(); ++it) {
        if (it->kind != st::kStorage) continue;
        Bytes list;
        std::uint32_t children = 0;
        for (auto c = e.rbegin(); c != e.rend(); ++c) {
            if (c->parent != it->id) continue;
            const Bytes name = utf16(c->name);
            put_u32be(list, std::uint32_t(14 + name.size()));
            put_u32be(list, c->id);
            put_u16be(list, c->kind);
            put_u32be(list, std::uint32_t(name.size()));
            list.insert(list.end(), name.begin(), name.end());
            ++children;
        }
        Bytes& own = it->own;
        put_u32be(own, std::uint32_t(12 + list.size()));
        put_u32be(own, it->id);
        put_u32be(own, children);
        own.insert(own.end(), list.begin(), list.end());
    }
    for (Entry& x : e) x.size = std::uint32_t(x.data().size());

    // Data in the corpus order: a storage's child storages (each in this order), its streams, then its own list.
    std::vector<std::uint32_t> order;
    auto place = [&](auto&& self, std::uint32_t storage) -> void {
        for (const Entry& x : e)
            if (x.parent == storage && x.kind == st::kStorage) self(self, x.id);
        for (const Entry& x : e)
            if (x.parent == storage && x.kind == st::kStream) order.push_back(x.id);
        order.push_back(storage);
    };
    place(place, 2);
    std::uint64_t cursor = kDataStart;
    for (std::uint32_t x : order) {
        at(x).offset = std::uint32_t(cursor);
        cursor += at(x).size;
        if (cursor > 0xffffffffu) fail(EncodeErrorCode::Unsupported, "CGR: the file would exceed 4 GiB (u32 offsets)");
    }
    const std::uint64_t catalog_offset = cursor;

    Bytes cat;
    put_text(cat, st::kCatalogBlock, sizeof st::kCatalogBlock);
    cat.push_back(kCatalogTag);
    put_u16be(cat, kCatalogVersion);
    put_u16be(cat, std::uint16_t(kDataStart));
    put_u16be(cat, std::uint16_t(e.size()));
    put_u16be(cat, std::uint16_t(e.size()));
    put_u16be(cat, std::uint16_t(e.back().id));
    const std::size_t offset_less_at = cat.size(), size_at = offset_less_at + 4;
    cat.resize(kCatalogFieldsEnd, 0);
    put_u32be(cat, std::uint32_t(kNamelessRecord));
    put_u32be(cat, 1);
    cat.resize(kCatalogFieldsEnd + kNamelessRecord + kCatalogGap, 0);
    for (const Entry& x : e) {
        put_u32be(cat, x.parent);
        put_body(cat, x);
        const Bytes name = utf16(x.name);
        put_u32be(cat, std::uint32_t(name.size()));
        cat.insert(cat.end(), name.begin(), name.end());
        put_u32be(cat, std::uint32_t(kRecordBytes));
        put_u32be(cat, x.id);
        put_u16be(cat, x.kind);
        put_body(cat, x);
        put_u32be(cat, 1);  // one segment
        put_u32be(cat, x.offset);
        put_u32be(cat, x.size);
        put_u32be(cat, x.size);
        put_u32be(cat, 0);
        put_u32be(cat, 0);
    }
    const std::size_t catalog_bytes = cat.size() + 4 + sizeof st::kCatalogEnd;
    put_u32be(cat, std::uint32_t(catalog_bytes));
    put_text(cat, st::kCatalogEnd, sizeof st::kCatalogEnd);
    const std::uint64_t file_size = catalog_offset + cat.size();
    if (file_size > 0xffffffffu) fail(EncodeErrorCode::Unsupported, "CGR: the file would exceed 4 GiB (u32 offsets)");
    put_u32be_at(cat, offset_less_at, std::uint32_t(catalog_offset - kCatalogOffsetLess));
    put_u32be_at(cat, size_at, std::uint32_t(file_size));

    Bytes out;
    out.reserve(std::size_t(file_size));
    put_text(out, st::kMagic, sizeof st::kMagic - 1);
    out.insert(out.end(), {'2', 0});
    put_u32be(out, std::uint32_t(catalog_offset));
    put_u32be(out, std::uint32_t(cat.size()));
    out.insert(out.end(), 8, 0xff);
    out.resize(kHeaderMarkAt, 0);
    out.insert(out.end(), std::begin(kHeaderMark), std::end(kHeaderMark));
    for (std::uint32_t x : order) out.insert(out.end(), at(x).data().begin(), at(x).data().end());
    out.insert(out.end(), cat.begin(), cat.end());
    return out;
}

}  // namespace cadcore::enc::cgr_file
