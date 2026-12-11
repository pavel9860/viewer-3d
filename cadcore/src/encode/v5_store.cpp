#include "encode/v5_store.hpp"

#include <cstring>

#include "encode/common.hpp"
#include "formats/catia/store_format.hpp"
#include "formats/catia/uvr_document.hpp"

namespace cadcore::enc::v5_store {
namespace {

namespace uvr = formats::catia::uvr;
namespace st = formats::catia::store;

// File header after the 32 bytes of formats/catia/store.hpp: zeros up to kHeaderMark, which closes it. Catalog: the block
// name, the fields to kCatalogFieldsEnd, then the record of id 1 (no name, kind 0, a zero body, no segments) and
// kCatalogGap zero bytes before the entries. All as in the 24 CGRs and the 20 binary .3DReps of the corpus.
constexpr std::size_t kHeaderEnd = 0x40;
constexpr std::size_t kHeaderMarkAt = 0x38;
constexpr std::uint8_t kHeaderMark[8] = {0x00, 0x00, 0x00, 0x02, 0x5f, 0x0d, 0x0a, 0x00};
constexpr std::uint8_t kCatalogTag = 0x4e;
constexpr std::uint16_t kCatalogVersion = 1000;
constexpr std::size_t kCatalogFieldsEnd = 64;
constexpr std::size_t kCatalogGap = 8;
constexpr std::size_t kSegmentBytes = st::kSegmentEntry;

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

}  // namespace

// The bytes a descriptor and a record share.
namespace {

void put_body(Bytes& b, const Entry& e, bool v3) {
    put_u32be(b, e.kind);
    put_u32be(b, e.size);
    put_u32be(b, 0);
    if (v3) return put_filetime(b, e.times[0]);
    for (std::uint64_t t : e.times) put_filetime(b, t);
    put_u32be(b, e.flags);
    b.insert(b.end(), 32, 0);
}

std::size_t body_bytes(bool v3) { return v3 ? 20 : 72; }

}  // namespace

cadcore::Bytes write(const Layout& layout, std::vector<Entry>& e, const char* what) {
    const bool v3 = layout.cfv3;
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
        own.clear();
        put_u32be(own, std::uint32_t(12 + list.size()));
        put_u32be(own, it->id);
        put_u32be(own, children);
        own.insert(own.end(), list.begin(), list.end());
    }
    for (Entry& x : e) x.size = std::uint32_t(x.data().size());

    const std::size_t data_start = v3 ? uvr::kDataStart : kHeaderEnd;
    std::vector<std::uint32_t> order;
    if (layout.order == Layout::Order::ById) {
        // CATPart: entries in id order (depth first); a storage's list follows its last descendant (with
        // defer_top_lists, the lists of the root's storages wait until the end)
        std::vector<std::uint32_t> open;
        auto inside = [&](std::uint32_t x, std::uint32_t storage) {
            for (; x; x = at(x).parent)
                if (x == storage) return true;
            return false;
        };
        auto close = [&](std::uint32_t s) {
            if (at(s).stored) order.push_back(s);
        };
        for (const Entry& x : e) {
            while (open.size() > (layout.defer_top_lists ? 2u : 1u) && !inside(x.id, open.back())) {
                close(open.back());
                open.pop_back();
            }
            if (x.kind == st::kStorage) open.push_back(x.id);
            else if (x.stored) order.push_back(x.id);
        }
        for (auto it = open.rbegin(); it != open.rend(); ++it) close(*it);
    } else {
        // CGR: a storage's child storages (each in this order), its streams, then its own list
        auto place = [&](auto&& self, std::uint32_t storage) -> void {
            for (const Entry& x : e)
                if (x.parent == storage && x.kind == st::kStorage) self(self, x.id);
            for (const Entry& x : e)
                if (x.parent == storage && x.kind == st::kStream) order.push_back(x.id);
            if (at(storage).stored) order.push_back(storage);
        };
        place(place, 2);
    }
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
    put_u16be(cat, layout.field21 ? layout.field21 : std::uint16_t(e.size()));
    put_u16be(cat, std::uint16_t(e.size()));
    put_u16be(cat, std::uint16_t(e.back().id));
    const std::size_t first_at = cat.size(), second_at = first_at + 4;
    cat.resize(kCatalogFieldsEnd, 0);
    const std::size_t nameless = 10 + body_bytes(v3) + 4;
    put_u32be(cat, std::uint32_t(nameless));
    put_u32be(cat, 1);
    cat.resize(kCatalogFieldsEnd + nameless + kCatalogGap, 0);
    for (const Entry& x : e) {
        put_u32be(cat, x.parent);
        put_body(cat, x, v3);
        const Bytes name = utf16(x.name);
        put_u32be(cat, std::uint32_t(name.size()));
        cat.insert(cat.end(), name.begin(), name.end());
        put_u32be(cat, std::uint32_t(nameless + (x.stored ? kSegmentBytes : 0)));
        put_u32be(cat, x.id);
        put_u16be(cat, x.kind);
        put_body(cat, x, v3);
        put_u32be(cat, x.stored ? 1 : 0);  // one segment per stream
        if (!x.stored) continue;
        put_u32be(cat, x.offset);
        put_u32be(cat, x.size);
        put_u32be(cat, x.size);
        put_u32be(cat, 0);
        put_u32be(cat, layout.numbered_segments ? 1 : 0);
    }
    const std::size_t catalog_bytes = cat.size() + 4 + sizeof st::kCatalogEnd;
    put_u32be(cat, std::uint32_t(catalog_bytes));
    put_text(cat, st::kCatalogEnd, sizeof st::kCatalogEnd);
    if (layout.catalog_align) cat.resize((cat.size() + 2 * layout.catalog_align - 1) / layout.catalog_align * layout.catalog_align, 0);
    const std::size_t head_bytes = v3 ? uvr::kCatalogHead : 0;  // the entries always reach past it
    const std::uint64_t file_size = catalog_offset + cat.size() - head_bytes;
    if (file_size > 0xffffffffu) fail(EncodeErrorCode::Unsupported, std::string(what) + ": the file would exceed 4 GiB (u32 offsets)");
    put_u32be_at(cat, first_at, std::uint32_t(v3 ? at(2).offset - data_start : catalog_offset - layout.catalog_offset_less));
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
    out[kHeaderMarkAt + 3] = layout.mark;
    put(cat.data(), head_bytes);
    for (std::uint32_t x : order) put(at(x).data().data(), at(x).data().size());
    put(cat.data() + head_bytes, cat.size() - head_bytes);
    if (p != out.data() + out.size()) fail(EncodeErrorCode::Unsupported, std::string(what) + ": the store layout does not add up");
    return out;
}


}  // namespace cadcore::enc::v5_store
