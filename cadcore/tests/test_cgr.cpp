// CGR decoder. No CATIA-exported counterpart of these CGRs exists in the samples, so the
// ground truth here is the grammar itself: the decoder throws unless every geometry and
// polyline node parses with exactly the bytes its framing declares (catia/tessellation.hpp).
// The geometry still needs the user's visual confirmation (renders/).
#include <algorithm>
#include <cmath>
#include <cstring>
#include <filesystem>
#include <random>
#include <set>
#include <string>

#include "assembly_gt.hpp"
#include "cadcore/stats.hpp"
#ifdef CADCORE_HAS_ENCODE
#include "cadcore/encode.hpp"
#endif
#include "formats/catia/store.hpp"
#include "formats/catia/tessellation.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"

using namespace cadcore;
namespace fs = std::filesystem;

namespace {


}  // namespace

TEST_CASE("every CGR of the recorded folder decodes node for node, without warnings") {
    const fs::path dir = testsupport::local("cgr.dir");
    std::size_t files = 0, triangles = 0;
    for (const auto& e : fs::directory_iterator(dir)) {
        if (e.path().extension() != ".cgr") continue;
        const auto bytes = gt::read_file(e.path());
        const std::string name = e.path().filename().string();
        CAPTURE(name);
        Scene s;
        REQUIRE_NOTHROW(s = decode(ByteView(bytes.data(), bytes.size()), name));
        CHECK(s.format == "cgr");
        CHECK(s.warnings.empty());
        CHECK(!s.meshes.empty());
        triangles += measure(s).triangles;
        ++files;
    }
    CHECK(files == 24);
    std::printf("  %zu CGRs, %zu triangles\n", files, triangles);
}

TEST_CASE("CFV2 tessellation decoder: truncated and corrupted streams raise errors, never crash") {
    const auto file = gt::read_file(testsupport::local("cgr.file1"));
    const ByteView v(file.data(), file.size());
    const auto store = formats::catia::read_store(v);
    const formats::catia::StreamInfo* graph = nullptr;
    for (std::size_t i = 1; i < store.streams.size(); ++i)
        if (store.streams[i].name == "MainDataStream" && store.streams[i - 1].name == "SceneGraph") graph = &store.streams[i];
    REQUIRE(graph != nullptr);
    const auto stream = formats::catia::read_stream(v, store, *graph);
    const auto g = formats::catia::Generation::Cfv2;
    REQUIRE(formats::catia::decode_tessellation(ByteView(stream.data(), stream.size()), g).size() == 12);
    auto attempt = [&](const std::vector<std::uint8_t>& b) {
        try {
            (void)formats::catia::decode_tessellation(ByteView(b.data(), b.size()), g);
        } catch (const DecodeError&) {
        }
    };
    for (std::size_t n = 0; n < stream.size(); n += 11) attempt(std::vector<std::uint8_t>(stream.begin(), stream.begin() + std::ptrdiff_t(n)));
    std::mt19937 rng(11);
    for (int k = 0; k < 3000; ++k) {
        auto b = stream;
        b[rng() % b.size()] ^= std::uint8_t(1u << (rng() % 8));
        attempt(b);
    }
    // The whole file through the public API, truncated.
    for (std::size_t n = 0; n < file.size(); n += 97) {
        std::vector<std::uint8_t> b(file.begin(), file.begin() + std::ptrdiff_t(n));
        try {
            (void)decode(ByteView(b.data(), b.size()), "part.cgr");
        } catch (const DecodeError&) {
        }
    }
    CHECK(true);
}

#ifdef CADCORE_HAS_ENCODE
// The CGR encoder against the corpus: every corpus CGR is decoded and encoded again, and the parts of the file the
// content determines are compared with the corpus file byte for byte (the rest are the writer's own: the root storage's
// name, time stamps, stream sizes and offsets, and the tessellation's strips, which are not compared). Normal blocks and
// face flags are compared byte for byte.

namespace {

using Vec = std::vector<std::uint8_t>;

std::uint32_t be32(const Vec& b, std::size_t at) { return load_be<std::uint32_t>(b.data() + at); }

// The catalog entries (formats/catia/cgr_document.hpp, encode/cgr_store.cpp): descriptor, name, record.
struct CatalogEntry {
    std::size_t at;   // of the descriptor, in the catalog
    std::string name;
    std::uint32_t parent, id, kind, size, offset, flags;
};

std::vector<CatalogEntry> catalog_entries(const Vec& f, Vec& catalog) {
    const std::uint32_t off = be32(f, 8), len = be32(f, 12);
    catalog.assign(f.begin() + off, f.begin() + off + len);
    std::vector<CatalogEntry> out;
    std::size_t p = 158;
    while (p + 12 < len) {
        CatalogEntry e;
        e.at = p;
        e.parent = be32(catalog, p);
        e.flags = be32(catalog, p + 40);
        const std::uint32_t nb = be32(catalog, p + 76);
        for (std::size_t i = 0; i + 2 < nb; i += 2) e.name += char(catalog[p + 80 + i + 1]);
        const std::size_t r = p + 80 + nb;
        e.id = be32(catalog, r + 4);
        e.kind = load_be<std::uint16_t>(catalog.data() + r + 8);
        e.size = be32(catalog, r + 14);
        e.offset = be32(catalog, r + 86);
        out.push_back(e);
        p = r + be32(catalog, r);
    }
    return out;
}

Vec data_of(const Vec& f, const CatalogEntry& e) { return Vec(f.begin() + e.offset, f.begin() + e.offset + e.size); }

struct FramedNode {
    std::size_t offset;           // of the node tag in the stream
    bool geometry;
    int encoding = -1;            // of the point list
    Vec normals;                // the normal block
    std::set<std::uint8_t> flags; // of its faces
    Vec record;                 // its SurfacicReps record
};

std::vector<FramedNode> framed_nodes(const Vec& sg, const Vec& reps) {
    std::vector<FramedNode> out;
    const ByteView v(sg.data(), sg.size());
    for (const auto& b : formats::catia::decode_tessellation(v, formats::catia::Generation::Cfv2)) {
        FramedNode n{b.offset, !b.positions.empty(), -1, {}, {}, {}};
        for (const auto& f : b.faces) n.flags.insert(f.flags);
        const std::size_t end = b.offset - 7 + load_le<std::uint32_t>(sg.data() + b.offset - 6);
        std::size_t ref = sg[end];
        if (ref == 0xff) ref = load_le<std::uint32_t>(sg.data() + end + 1);
        n.record.assign(reps.begin() + std::ptrdiff_t(ref), reps.begin() + std::ptrdiff_t(ref + load_le<std::uint32_t>(reps.data() + ref + 1)));
        if (n.geometry) {
            std::size_t q = b.offset + 38;
            auto count = [&] {
                const std::uint32_t c = sg[q] == 0xff ? load_le<std::uint32_t>(sg.data() + q + 1) : sg[q];
                q += sg[q] == 0xff ? 5 : 1;
                return c;
            };
            const std::uint32_t points = count(), normals = count();
            const bool tex = sg[q] != 0;
            q += 3;
            if (tex) q += 1 + std::size_t(4) * sg[q] * points;
            n.encoding = sg[q++];
            if (n.encoding == 1) {
                q += std::size_t(12) * points;
            } else {
                q += (std::size_t(points) + 3) / 4;
                q += std::size_t(4) * count();
            }
            const std::size_t at = q;
            if (normals) q += std::size_t(2) * count() + (std::size_t(normals) + 1) / 2;
            n.normals.assign(sg.begin() + std::ptrdiff_t(at), sg.begin() + std::ptrdiff_t(q));
        }
        out.push_back(std::move(n));
    }
    return out;
}

}  // namespace

TEST_CASE("CGR encoder: re-encoded corpus CGRs have the corpus store, catalog and node values byte for byte") {
    const fs::path dir = testsupport::local("cgr.dir");
    std::size_t files = 0, nodes = 0, groups = 0;
    for (const auto& de : fs::directory_iterator(dir)) {
        if (de.path().extension() != ".cgr") continue;
        const Vec corpus = gt::read_file(de.path());
        CAPTURE(de.path().filename().string());
        const Scene s = decode(ByteView(corpus.data(), corpus.size()), "x.cgr");
        const cadcore::Bytes written = encode(s, "cgr").files.at(0).bytes;
        const Vec ours(written.begin(), written.end());   // the readers below take std::vector
        ++files;
        // File header: all but the catalog offset.
        for (std::size_t i = 0; i < 64; ++i)
            if (i < 8 || i >= 12) CHECK(corpus[i] == ours[i]);
        // Catalog: fixed fields, then entry by entry.
        Vec cc, oc;
        const auto ce = catalog_entries(corpus, cc), oe = catalog_entries(ours, oc);
        REQUIRE(cc.size() == oc.size());
        for (const auto* x : {&corpus, &ours}) {
            const Vec& c = x == &corpus ? cc : oc;
            CHECK(be32(c, 27) == be32(*x, 8) - 500);
            CHECK(be32(c, 31) == x->size());
        }
        CHECK(std::equal(cc.begin(), cc.begin() + 27, oc.begin()));
        CHECK(std::equal(cc.begin() + 35, cc.begin() + 174, oc.begin() + 35));
        REQUIRE(ce.size() == oe.size());
        std::vector<std::uint32_t> corder, oorder;
        for (std::size_t k = 0; k < ce.size(); ++k) {
            const CatalogEntry &c = ce[k], &o = oe[k];
            CHECK(c.at == o.at);
            CHECK((k == 0 ? c.name.size() == o.name.size() && c.name[0] == o.name[0] : c.name == o.name));
            CHECK(c.id == o.id);
            CHECK(c.kind == o.kind);
            CHECK(c.parent == o.parent);
            CHECK(c.flags == o.flags);
            const Vec cd = data_of(corpus, c), od = data_of(ours, o);
            const bool tessellation = (c.name == "MainDataStream" && ce[k - 1].name == "SceneGraph") || c.name == "SurfacicReps";
            if (c.name == "MainDataStream" && ce[k - 1].name == "Header") {  // bytes 5..8: the root name's bytes 8..11
                REQUIRE(cd.size() == od.size());
                for (std::size_t i = 0; i < cd.size(); ++i)
                    if (i < 5 || i > 8) CHECK(cd[i] == od[i]);
                for (const auto* x : {&cd, &od}) {
                    const std::string& name = x == &cd ? ce[0].name : oe[0].name;
                    char hex[9];
                    std::snprintf(hex, sizeof hex, "%02x%02x%02x%02x", (*x)[5], (*x)[6], (*x)[7], (*x)[8]);
                    CHECK(name.substr(17, 8) == hex);
                }
            } else if (!tessellation) {
                CHECK(cd == od);
            }
        }
        auto order = [](std::vector<CatalogEntry> v) {
            std::sort(v.begin(), v.end(), [](const auto& a, const auto& b) { return a.offset < b.offset; });
            std::vector<std::uint32_t> ids;
            for (const auto& e : v) ids.push_back(e.id);
            return ids;
        };
        CHECK(order(ce) == order(oe));
        CHECK(ce.front().offset + ce.front().size == be32(corpus, 8));  // the data ends where the catalog starts
        // Tessellation: geometry nodes pair up in order; their header spheres, point encodings and SurfacicReps boxes match.
        auto nodes_of = [](const Vec& f, const std::vector<CatalogEntry>& e) { return framed_nodes(data_of(f, e[10]), data_of(f, e[11])); };
        const auto cn = nodes_of(corpus, ce), on = nodes_of(ours, oe);
        const Vec csg = data_of(corpus, ce[10]), osg = data_of(ours, oe[10]);
        std::vector<const FramedNode*> cg, og, cp, op;
        for (const auto& n : cn) (n.geometry ? cg : cp).push_back(&n);
        for (const auto& n : on) (n.geometry ? og : op).push_back(&n);
        REQUIRE(cg.size() == og.size());
        for (std::size_t k = 0; k < cg.size(); ++k) {
            CHECK(std::memcmp(csg.data() + cg[k]->offset, osg.data() + og[k]->offset, 33) == 0);
            CHECK(cg[k]->encoding == og[k]->encoding);
            CHECK(cg[k]->normals == og[k]->normals);
            CHECK(cg[k]->flags == og[k]->flags);
            REQUIRE(cg[k]->record.size() == og[k]->record.size());
            CHECK(std::equal(cg[k]->record.begin(), cg[k]->record.begin() + 44, og[k]->record.begin()));
            CHECK(cg[k]->record.back() == og[k]->record.back());
            ++nodes;
        }
        if (cp.size() == 1 && op.size() == 1) {  // one body: its edge node and the group node are ours too
            CHECK(std::memcmp(csg.data() + cp[0]->offset, osg.data() + op[0]->offset, 33) == 0);
            CHECK(cp[0]->record == op[0]->record);
            // The group's sphere (after 62 00 20 of the root and of the group): merged in f64 by us, within f32 rounding.
            for (std::size_t at : {std::size_t(3), std::size_t(3 + 33 + 10 + 1 + 3)}) {
                float c[5], o[5];
                std::memcpy(c, csg.data() + at + 9, 20);
                std::memcpy(o, osg.data() + at + 9, 20);
                for (int i : {0, 2, 3, 4}) CHECK(std::fabs(c[i] - o[i]) <= 1e-6f * std::max(1.0f, c[0]));
            }
            ++groups;
        }
    }
    CHECK(files == 24);
    std::printf("  %zu CGRs re-encoded, %zu geometry nodes and %zu single-body groups compared\n", files, nodes, groups);
}
#endif
