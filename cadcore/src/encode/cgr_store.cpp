#include "encode/cgr_store.hpp"

#include <cstring>
#include <string>

#include "encode/common.hpp"
#include "encode/v5_store.hpp"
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

using Entry = v5_store::Entry;
// CGR record bodies: three FILETIMEs (the root's second and third 0), flags; .3DRep: one FILETIME.
constexpr std::uint32_t kRootFlags = 0x80000011u, kFlags = 0x11u;

Bytes bytes(const std::uint8_t* p, std::size_t n) { return Bytes(p, p + n); }

// A CGR / .3DRep entry with the writer's fixed time stamps and flags.
Entry entry(std::string name, std::uint32_t id, std::uint32_t parent, std::uint16_t kind, Bytes own = {}, const Bytes* big = nullptr) {
    Entry e;
    e.name = std::move(name);
    e.id = id;
    e.parent = parent;
    e.kind = kind;
    e.own = std::move(own);
    e.big = big;
    e.times = {kTimestamp, parent ? kTimestamp : 0, parent ? kTimestamp : 0};
    e.flags = parent ? kFlags : kRootFlags;
    return e;
}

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

}  // namespace

std::vector<std::uint8_t> write_store(const Document& d) {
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
        entry(root, 2, 0, st::kStorage),
        entry(doc::kMain, 3, 2, st::kStream, bytes(doc::kMainStamp, sizeof doc::kMainStamp)),
        entry(doc::kDescribe, 4, 2, st::kStorage),
        entry(doc::kDescribe, 5, 4, st::kStream, bytes(doc::kContainerStamp, sizeof doc::kContainerStamp)),
        entry(doc::kMainDataStream, 6, 4, st::kStream, bytes(doc::kDescribeData, sizeof doc::kDescribeData)),
        entry(doc::kHeader, 7, 2, st::kStorage),
        entry(doc::kHeader, 8, 7, st::kStream, bytes(doc::kContainerStamp, sizeof doc::kContainerStamp)),
        entry(doc::kMainDataStream, 9, 7, st::kStream, std::move(header)),
        entry(doc::kSceneGraph, 10, 2, st::kStorage),
        entry(doc::kSceneGraph, 11, 10, st::kStream, bytes(doc::kContainerStamp, sizeof doc::kContainerStamp)),
        entry(doc::kMainDataStream, 12, 10, st::kStream, {}, &d.scene_graph),
        entry(doc::kSurfacicReps, 13, 10, st::kStream, {}, &d.surfacic_reps),
    };
    return v5_store::write({}, e, "CGR");
}

std::vector<std::uint8_t> write_rep_store(const std::vector<std::uint8_t>& skeleton) {
    std::uint8_t id[16];
    std::vector<Entry> e = {
        entry(root_name({&skeleton}, id), 2, 0, st::kStorage),
        entry(uvr::kMain, 3, 2, st::kStream, bytes(uvr::kStamp, sizeof uvr::kStamp)),
        entry(uvr::kOptions, 4, 2, st::kStream, bytes(uvr::kOptionsData, sizeof uvr::kOptionsData)),
        entry(uvr::kSkeleton, 5, 2, st::kStream, {}, &skeleton),
        entry(uvr::kApplicativeContainers, 6, 2, st::kStorage),
        entry(uvr::kApplicativeContainers, 7, 6, st::kStream, bytes(uvr::kStamp, sizeof uvr::kStamp)),
        entry(uvr::kMainDataStream, 8, 6, st::kStream, bytes(uvr::kMainData, sizeof uvr::kMainData)),
        entry(uvr::kFdt, 9, 6, st::kStorage),
        entry(uvr::kFdt, 10, 9, st::kStream, bytes(uvr::kStamp, sizeof uvr::kStamp)),
    };
    return v5_store::write({true, v5_store::Layout::Order::StoragesFirst, uvr::kCatalogField, 0}, e, "3DXML");
}

}  // namespace cadcore::enc::cgr_file
