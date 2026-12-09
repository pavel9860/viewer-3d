#include "encode/cgr_store.hpp"

#include <cstring>
#include <string>

#include "encode/common.hpp"
#include "formats/catia/cgr_document.hpp"
#include "formats/catia/store_format.hpp"
#include "formats/catia/tessellation.hpp"
#include "formats/catia/uvr_document.hpp"

namespace cadcore::enc::cgr_file {
namespace {

namespace doc = formats::catia::cgr;
namespace uvr = formats::catia::uvr;
namespace st = formats::catia::store;
using formats::catia::Generation;
using Bytes = std::vector<std::uint8_t>;

// File header after the 32 bytes of formats/catia/store.hpp: zeros up to kHeaderMark, which closes it. Catalog: the block
// name, the fields to kCatalogFieldsEnd, then the record of id 1 (no name, kind 0, a zero body, no segments) and
// kCatalogGap zero bytes before the entries. All as in the 24 CGRs and the 20 binary .3DReps of the corpus.
constexpr std::size_t kHeaderEnd = 0x40;
constexpr std::size_t kHeaderMarkAt = 0x38;
constexpr std::uint8_t kHeaderMark[8] = {0x00, 0x00, 0x00, 0x02, 0x5f, 0x0d, 0x0a, 0x00};
constexpr std::uint8_t kCatalogTag = 0x4e;
constexpr std::uint16_t kCatalogVersion = 1000;
// CFV2: the u32be at catalog byte 27 is the catalog offset less this in every corpus CGR (its meaning is not established).
constexpr std::uint32_t kCatalogOffsetLess = 500;
constexpr std::size_t kCatalogFieldsEnd = 64;
constexpr std::size_t kCatalogGap = 8;
constexpr std::size_t kSegmentBytes = st::kSegmentEntry;
// CFV2 record body: kind, size, 0, three FILETIMEs (the root's second and third 0), flags, 32 zero bytes.
constexpr std::uint32_t kRootFlags = 0x80000011u, kFlags = 0x11u;

void put_u16be(Bytes& b, std::uint16_t v) { b.insert(b.end(), {std::uint8_t(v >> 8), std::uint8_t(v)}); }
void put_u32be(Bytes& b, std::uint32_t v) { b.insert(b.end(), {std::uint8_t(v >> 24), std::uint8_t(v >> 16), std::uint8_t(v >> 8), std::uint8_t(v)}); }
void put_u32be_at(Bytes& b, std::size_t at, std::uint32_t v) {
    for (int k = 0; k < 4; ++k) b[at + std::size_t(k)] = std::uint8_t(v >> (24 - 8 * k));
}
void put_text(Bytes& b, const char* s, std::size_t n) { b.insert(b.end(), s, s + n); }
void put_filetime(Bytes& b, std::uint64_t t) {
    put_u32be(b, std::uint32_t(t));
    put_u32be(b, std::uint32_t(t >> 32));
}
// UTF-16BE with the 00 00 terminator (the names are ASCII).
Bytes utf16(const std::string& s) {
    Bytes b;
    for (char c : s) b.insert(b.end(), {0, std::uint8_t(c)});
    b.insert(b.end(), {0, 0});
    return b;
}
Bytes bytes(const std::uint8_t* p, std::size_t n) { return Bytes(p, p + n); }

struct Entry {
    std::string name;
    std::uint32_t id, parent;
    std::uint16_t kind;
    Bytes own;                                       // a stream's bytes (storages: built from the children)
    const std::vector<std::uint8_t>* big = nullptr;  // a large stream, not copied
    std::uint32_t offset = 0, size = 0;
    bool stored = true;                              // has data and one segment (CFV3: not the inner storages)
    const Bytes& data() const { return big ? *big : own; }
};

// FNV-1a over the bytes, from `seed`.
std::uint64_t fnv(std::initializer_list<const Bytes*> streams, std::uint64_t seed) {
    std::uint64_t h = seed;
    for (const Bytes* v : streams)
        for (std::uint8_t x : *v) h = (h ^ x) * 0x100000001b3ull;
    return h;
}

// The root storage's 16-byte name, and its text: a dot and 32 hex digits.
std::string root_name(std::initializer_list<const Bytes*> streams, std::uint8_t id[16]) {
    for (int half = 0; half < 2; ++half) {
        const std::uint64_t h = fnv(streams, half ? 0x84222325cbf29ce4ull : 0xcbf29ce484222325ull);
        for (int k = 0; k < 8; ++k) id[8 * half + k] = std::uint8_t(h >> (56 - 8 * k));
    }
    std::string name = ".";
    for (int k = 0; k < 16; ++k) name += "0123456789abcdef"[id[k] >> 4], name += "0123456789abcdef"[id[k] & 15];
    return name;
}

// The bytes a descriptor and a record share.
void put_body(Bytes& b, const Entry& e, Generation g) {
    put_u32be(b, e.kind);
    put_u32be(b, e.size);
    put_u32be(b, 0);
    if (g == Generation::Cfv3) return put_filetime(b, kTimestamp);
    const bool root = e.parent == 0;
    for (int k = 0; k < 3; ++k) put_filetime(b, root && k ? 0 : kTimestamp);
    put_u32be(b, root ? kRootFlags : kFlags);
    b.insert(b.end(), 32, 0);
}

std::size_t body_bytes(Generation g) { return g == Generation::Cfv3 ? 20 : 72; }

// The store of entries `e` (in id order, ids consecutive from 2, the root first).
cadcore::Bytes write(Generation g, std::vector<Entry>& e, const char* what) {
    const bool v3 = g == Generation::Cfv3;
    auto at = [&](std::uint32_t entry_id) -> Entry& { return e[entry_id - 2]; };
    // A storage's data: its children by decreasing id (CFV3: the root's only; the others have none).
    for (auto it = e.rbegin(); it != e.rend(); ++it) {
        if (it->kind != st::kStorage) continue;
        if (v3 && it->parent != 0) {
            it->stored = false;
            continue;
        }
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
    const std::size_t data_start = v3 ? uvr::kDataStart : kHeaderEnd;
    std::vector<std::uint32_t> order;
    auto place = [&](auto&& self, std::uint32_t storage) -> void {
        for (const Entry& x : e)
            if (x.parent == storage && x.kind == st::kStorage) self(self, x.id);
        for (const Entry& x : e)
            if (x.parent == storage && x.kind == st::kStream) order.push_back(x.id);
        if (at(storage).stored) order.push_back(storage);
    };
    place(place, 2);
    std::uint64_t cursor = data_start;
    for (std::uint32_t x : order) {
        at(x).offset = std::uint32_t(cursor);
        cursor += at(x).size;
        if (cursor > 0xffffffffu) fail(EncodeErrorCode::Unsupported, std::string(what) + ": the file would exceed 4 GiB (u32 offsets)");
    }
    const std::uint64_t catalog_offset = cursor;

    Bytes cat;
    put_text(cat, st::kCatalogBlock, sizeof st::kCatalogBlock);
    cat.push_back(kCatalogTag);
    put_u16be(cat, kCatalogVersion);
    put_u16be(cat, std::uint16_t(kHeaderEnd));
    put_u16be(cat, v3 ? uvr::kCatalogField : std::uint16_t(e.size()));
    put_u16be(cat, std::uint16_t(e.size()));
    put_u16be(cat, std::uint16_t(e.back().id));
    const std::size_t first_at = cat.size(), second_at = first_at + 4;
    cat.resize(kCatalogFieldsEnd, 0);
    const std::size_t nameless = 10 + body_bytes(g) + 4;
    put_u32be(cat, std::uint32_t(nameless));
    put_u32be(cat, 1);
    cat.resize(kCatalogFieldsEnd + nameless + kCatalogGap, 0);
    for (const Entry& x : e) {
        put_u32be(cat, x.parent);
        put_body(cat, x, g);
        const Bytes name = utf16(x.name);
        put_u32be(cat, std::uint32_t(name.size()));
        cat.insert(cat.end(), name.begin(), name.end());
        put_u32be(cat, std::uint32_t(nameless + (x.stored ? kSegmentBytes : 0)));
        put_u32be(cat, x.id);
        put_u16be(cat, x.kind);
        put_body(cat, x, g);
        put_u32be(cat, x.stored ? 1 : 0);  // one segment per stream
        if (!x.stored) continue;
        put_u32be(cat, x.offset);
        put_u32be(cat, x.size);
        put_u32be(cat, x.size);
        put_u32be(cat, 0);
        put_u32be(cat, 0);
    }
    const std::size_t catalog_bytes = cat.size() + 4 + sizeof st::kCatalogEnd;
    put_u32be(cat, std::uint32_t(catalog_bytes));
    put_text(cat, st::kCatalogEnd, sizeof st::kCatalogEnd);
    const std::size_t head_bytes = v3 ? uvr::kCatalogHead : 0;  // the entries always reach past it
    const std::uint64_t file_size = catalog_offset + cat.size() - head_bytes;
    if (file_size > 0xffffffffu) fail(EncodeErrorCode::Unsupported, std::string(what) + ": the file would exceed 4 GiB (u32 offsets)");
    put_u32be_at(cat, first_at, std::uint32_t(v3 ? at(2).offset - data_start : catalog_offset - kCatalogOffsetLess));
    put_u32be_at(cat, second_at, std::uint32_t(catalog_offset + cat.size()));

    cadcore::Bytes out(static_cast<std::size_t>(file_size));
    std::uint8_t* p = out.data();
    auto put = [&](const std::uint8_t* d, std::size_t n) { if (n) std::memcpy(p, d, n); p += n; };
    auto be32 = [&](std::uint32_t v) { const std::uint8_t b[4] = {std::uint8_t(v >> 24), std::uint8_t(v >> 16), std::uint8_t(v >> 8), std::uint8_t(v)}; put(b, 4); };
    put(reinterpret_cast<const std::uint8_t*>(st::kMagic), sizeof st::kMagic - 1);
    *p++ = std::uint8_t(v3 ? '3' : '2');
    *p++ = 0;
    be32(std::uint32_t(catalog_offset));
    be32(std::uint32_t(cat.size() - head_bytes));
    std::memset(p, 0xff, 8);
    p += 8;
    std::memset(p, 0, kHeaderMarkAt - std::size_t(p - out.data()));
    p = out.data() + kHeaderMarkAt;
    put(kHeaderMark, sizeof kHeaderMark);
    put(cat.data(), head_bytes);
    for (std::uint32_t x : order) put(at(x).data().data(), at(x).data().size());
    put(cat.data() + head_bytes, cat.size() - head_bytes);
    if (p != out.data() + out.size()) fail(EncodeErrorCode::Unsupported, std::string(what) + ": the store layout does not add up");
    return out;
}

}  // namespace

cadcore::Bytes write_store(const Document& d) {
    std::uint8_t id[16];
    const std::string root = root_name({&d.scene_graph, &d.surfacic_reps}, id);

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

    std::vector<Entry> e = {
        {root, 2, 0, st::kStorage, {}},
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
    return write(Generation::Cfv2, e, "CGR");
}

cadcore::Bytes write_rep_store(const std::vector<std::uint8_t>& skeleton) {
    std::uint8_t id[16];
    std::vector<Entry> e = {
        {root_name({&skeleton}, id), 2, 0, st::kStorage, {}},
        {uvr::kMain, 3, 2, st::kStream, bytes(uvr::kStamp, sizeof uvr::kStamp)},
        {uvr::kOptions, 4, 2, st::kStream, bytes(uvr::kOptionsData, sizeof uvr::kOptionsData)},
        {uvr::kSkeleton, 5, 2, st::kStream, {}, &skeleton},
        {uvr::kApplicativeContainers, 6, 2, st::kStorage, {}},
        {uvr::kApplicativeContainers, 7, 6, st::kStream, bytes(uvr::kStamp, sizeof uvr::kStamp)},
        {uvr::kMainDataStream, 8, 6, st::kStream, bytes(uvr::kMainData, sizeof uvr::kMainData)},
        {uvr::kFdt, 9, 6, st::kStorage, {}},
        {uvr::kFdt, 10, 9, st::kStream, bytes(uvr::kStamp, sizeof uvr::kStamp)},
    };
    return write(Generation::Cfv3, e, "3DXML");
}

}  // namespace cadcore::enc::cgr_file
