// 3DXML with binary (V5_CFV3) representations, against ground truth:
//  * the assembly: occurrence table of the STEP export of the same product (assembly_gt.hpp);
//  * the tessellation: where the export kept CATIA's tessellation, each representation must
//    equal the mesh stored in its source CATPart triangle for triangle, bit for bit. Parts the
//    exporter re-tessellated (different sag) cannot be compared that way; their list is fixed
//    below so that any change in it is noticed.
// Plus hostile-input checks on the bit-stream decoder, and the uvr variant of the encoder against the corpus representations:
// store, catalog and small streams field by field, tessellation and body kinds through the decoder.
#include <filesystem>
#include <functional>
#include <sstream>
#include <random>
#include <set>
#include <string>

#include "assembly_gt.hpp"
#include "cadcore/compare.hpp"
#include "formats/catia/tessellation.hpp"
#include "formats/catia/store.hpp"
#include "formats/zip.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"
#ifdef CADCORE_HAS_ENCODE
#include <cstring>
#include <map>

#include "cadcore/encode.hpp"
#include "codec/xml.hpp"
#include "core/scene_compare.hpp"
#include "formats/catia/store_format.hpp"
#include "formats/catia/uvr_document.hpp"
#include "support/loss_model.hpp"
#include "support/v5_catalog.hpp"
#endif

using namespace cadcore;
namespace fs = std::filesystem;

namespace {

// The recorded product (manifest key 3dxml.1): its linked CATParts sit next to it.
std::function<bool(const std::string&)> empty_product_rep() {
    const std::string name = testsupport::local_text("3dxml.1.empty_rep");
    return [name](const std::string& w) { return w == "representation '" + name + "' holds no tessellation"; };
}

Scene decode_file(const fs::path& p) {
    const auto bytes = gt::read_file(p);
    return decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), gt::folder_options(p.parent_path()));
}

// The meshes of one node as a scene of their own.
Scene node_scene(const Scene& s, const Node& n) {
    Scene out;
    Node root;
    for (auto m : n.meshes) {
        root.meshes.push_back(std::uint32_t(out.meshes.size()));
        out.meshes.push_back(s.meshes[m]);
    }
    out.nodes.push_back(root);
    return out;
}

}  // namespace

TEST_CASE("3DXML with binary representations matches the STEP export of the same product") {
    gt::check_assembly(testsupport::local("3dxml.1"), testsupport::local("3dxml.1.occurrences"), "3dxml", empty_product_rep());
}

TEST_CASE("3DXML binary representations equal the tessellation of their source CATParts") {
    const fs::path product = testsupport::local("3dxml.1");
    const Scene s = decode_file(product);
    std::set<std::string> retessellated;  // the parts the export re-tessellated, recorded
    {
        std::istringstream names(testsupport::local_text("3dxml.1.retessellated"));
        for (std::string n; std::getline(names, n);) retessellated.insert(n);
    }
    std::set<std::string> differing;
    std::size_t compared = 0;
    for (const Node& n : s.nodes) {
        constexpr std::string_view suffix = "_ReferenceRep";
        if (n.name.size() <= suffix.size() || n.name.compare(n.name.size() - suffix.size(), suffix.size(), suffix) != 0) continue;
        const std::string part = n.name.substr(0, n.name.size() - suffix.size());
        const fs::path cat = product.parent_path() / (part + ".CATPart");
        if (!fs::exists(cat)) continue;  // product-level representation
        CAPTURE(part);
        const auto ours = world_triangles(node_scene(s, n));
        const auto ref = world_triangles(decode_file(cat));
        const MatchReport r = match_triangles(ours, ref, 0.0);
        ++compared;
        if (!r.identical()) differing.insert(part);
        std::printf("  %-8s %7zu triangles, CATPart %7zu: %s\n", part.c_str(), r.a, r.b, r.identical() ? "identical" : "re-tessellated by the export");
    }
    CHECK(compared == 19);  // every CATPart of the product
    CHECK(differing == retessellated);
}

TEST_CASE("CFV3 skeleton decoder: truncated and corrupted streams raise errors, never crash") {
    const auto file = gt::read_file(testsupport::local("3dxml.1"));
    formats::ZipArchive zip(ByteView(file.data(), file.size()));
    const auto rep = zip.read(testsupport::local_text("3dxml.1.rep"));
    REQUIRE(rep.has_value());
    const ByteView v(rep->data(), rep->size());
    const auto store = formats::catia::read_store(v);
    const auto* sk = store.find("Skeleton");
    REQUIRE(sk != nullptr);
    const auto stream = formats::catia::read_stream(v, store, *sk);
    REQUIRE(formats::catia::decode_tessellation(ByteView(stream.data(), stream.size()), formats::catia::Generation::Cfv3).size() == 1);
    auto attempt = [](const std::vector<std::uint8_t>& b) {
        try {
            (void)formats::catia::decode_tessellation(ByteView(b.data(), b.size()), formats::catia::Generation::Cfv3);
        } catch (const DecodeError&) {
        }
    };
    for (std::size_t n = 0; n < stream.size(); ++n) attempt(std::vector<std::uint8_t>(stream.begin(), stream.begin() + std::ptrdiff_t(n)));
    std::mt19937 rng(7);
    for (int k = 0; k < 4000; ++k) {
        auto b = stream;
        b[rng() % b.size()] ^= std::uint8_t(1u << (rng() % 8));
        attempt(b);
    }
    // The whole store too (catalog and segment table).
    for (std::size_t n = 0; n < rep->size(); n += 7) {
        std::vector<std::uint8_t> b(rep->begin(), rep->begin() + std::ptrdiff_t(n));
        try {
            const auto st = formats::catia::read_store(ByteView(b.data(), b.size()));
            if (const auto* s2 = st.find("Skeleton")) (void)formats::catia::read_stream(ByteView(b.data(), b.size()), st, *s2);
        } catch (const DecodeError&) {
        }
    }
    CHECK(true);
}

#ifdef CADCORE_HAS_ENCODE
namespace {

namespace v5 = testsupport::v5;
namespace uvr = formats::catia::uvr;
using Vec = std::vector<std::uint8_t>;

// The binary representation files of an archive by ReferenceRep name.
std::map<std::string, Vec> binary_reps(ByteView archive) {
    formats::ZipArchive zip(archive);
    const auto manifest = zip.read("Manifest.xml");
    REQUIRE(manifest);
    xml::Document md(ByteView(manifest->data(), manifest->size()));
    const auto root = zip.read(std::string(md.root().child("Root")->text));
    REQUIRE(root);
    xml::Document d(ByteView(root->data(), root->size()));
    std::map<std::string, Vec> out;
    for (const xml::Element* e : d.root().child("ProductStructure")->children) {
        if (e->local() != "ReferenceRep" || e->attr("format") != "UVR") continue;
        CHECK(e->attr("version") == "1.0");
        const auto file = zip.read(std::string(e->attr("associatedFile").substr(10)));
        REQUIRE(file);
        out[std::string(e->attr("name"))] = Vec(file->begin(), file->end());
    }
    return out;
}

// A storage's children list: (id, kind, name bytes) by position, after checking its lengths.
std::vector<std::tuple<std::uint32_t, std::uint16_t, Vec>> children(const Vec& list) {
    std::vector<std::tuple<std::uint32_t, std::uint16_t, Vec>> out;
    CHECK(v5::be32(list, 0) == list.size());
    std::size_t p = 12;
    for (std::uint32_t k = 0; k < v5::be32(list, 8); ++k) {
        const std::uint32_t len = v5::be32(list, p), nb = v5::be32(list, p + 10);
        CHECK(len == 14 + nb);
        out.emplace_back(v5::be32(list, p + 4), load_be<std::uint16_t>(list.data() + p + 8), Vec(list.begin() + std::ptrdiff_t(p + 14), list.begin() + std::ptrdiff_t(p + 14 + nb)));
        p += len;
    }
    CHECK(p == list.size());
    return out;
}

const v5::Entry* named(const v5::Catalog& c, const std::string& name) {
    for (const v5::Entry& e : c.entries)
        if (e.name == name) return &e;
    return nullptr;
}

}  // namespace

TEST_CASE("3DXML uvr encoder: re-encoded corpus representations have the corpus store, catalog and small streams, and the same tessellation and body kinds") {
    const fs::path product = testsupport::local("3dxml.1");
    const Vec archive = gt::read_file(product);
    const Scene src = decode(ByteView(archive.data(), archive.size()), "p.3dxml");
    EncodeOptions o;
    o.variant = "uvr";
    const EncodeResult e = encode(src, "3dxml", o);
    const cadcore::Bytes& ours_archive = e.files.at(0).bytes;

    // Decode level: everything but the reported losses comes back, body kinds included.
    const Scene back = decode(ByteView(ours_archive.data(), ours_archive.size()), "p.3dxml");
    std::vector<std::string> features;
    for (const Loss& l : e.losses) features.push_back(l.feature);
    std::string problem;
    const Scene want = testsupport::rt::apply_losses(src, "3dxml", "uvr", features, problem);
    CAPTURE(problem);
    CHECK(problem.empty());
    const auto diffs = compare::differences(compare::renumbered(want), compare::renumbered(back), compare::options_for(compare::capability_of("3dxml", "uvr")));
    for (const auto& d : diffs) CAPTURE(compare::to_string(d));
    CHECK(diffs.empty());
    std::size_t kinds[3] = {0, 0, 0};
    for (const Mesh& m : back.meshes) ++kinds[int(m.kind)];
    std::size_t src_solid = 0;
    for (const Mesh& m : src.meshes) src_solid += m.kind == BodyKind::Solid;
    CHECK(kinds[int(BodyKind::Solid)] == src_solid);
    CHECK(src_solid > 0);

    // Store and tessellation, representation by representation.
    const auto corpus = binary_reps(ByteView(archive.data(), archive.size())), ours = binary_reps(ByteView(ours_archive.data(), ours_archive.size()));
    REQUIRE(corpus.size() == 20);
    REQUIRE(ours.size() == corpus.size());
    std::size_t nodes = 0, solid = 0, exact_catalogs = 0, ordered = 0;
    for (const auto& [name, c] : corpus) {
        CAPTURE(name);
        REQUIRE(ours.count(name));
        const Vec& w = ours.at(name);
        const v5::Catalog cc = v5::read_catalog(c), oc = v5::read_catalog(w);
        CHECK(cc.generation == 3);
        CHECK(oc.generation == 3);
        for (std::size_t i = 0; i < 0x40; ++i)
            if (i < 8 || i >= 16) CHECK(c[i] == w[i]);
        CHECK(cc.head_bytes == uvr::kCatalogHead);
        CHECK(oc.head_bytes == uvr::kCatalogHead);
        // The corpus without its SurfacicReps entry (ids after it one less) is ours.
        const v5::Entry* sr = named(cc, uvr::kSurfacicReps);
        const std::uint32_t gone = sr ? sr->id : 0;
        auto renumber = [&](std::uint32_t id) { return gone && id > gone ? id - 1 : id; };
        CHECK(std::equal(cc.bytes.begin(), cc.bytes.begin() + 23, oc.bytes.begin()));  // block name, 4e, 1000, 0x40, 12
        CHECK(load_be<std::uint16_t>(cc.bytes.data() + 23) - (gone ? 1 : 0) == load_be<std::uint16_t>(oc.bytes.data() + 23));
        CHECK(load_be<std::uint16_t>(cc.bytes.data() + 25) - (gone ? 1 : 0) == load_be<std::uint16_t>(oc.bytes.data() + 25));
        for (const auto* x : {&cc, &oc}) {
            const Vec& f = x == &cc ? c : w;
            CHECK(v5::be32(x->bytes, 27) == x->entries.at(0).segments.at(0).offset - uvr::kDataStart);
            CHECK(v5::be32(x->bytes, 31) == x->offset + x->bytes.size());
            CHECK(x->offset + x->length == f.size());
        }
        const std::size_t head = 64 + v5::be32(cc.bytes, 64) + 8;
        CHECK(std::equal(cc.bytes.begin() + 35, cc.bytes.begin() + std::ptrdiff_t(head), oc.bytes.begin() + 35));
        std::vector<const v5::Entry*> ce;
        for (const v5::Entry& x : cc.entries)
            if (&x != sr) ce.push_back(&x);
        REQUIRE(ce.size() == oc.entries.size());
        for (std::size_t k = 0; k < ce.size(); ++k) {
            const v5::Entry &a = *ce[k], &b = oc.entries[k];
            CAPTURE(b.name);
            CHECK((k == 0 ? a.name.size() == b.name.size() && a.name[0] == '.' && b.name[0] == '.' : a.name == b.name));
            CHECK(renumber(a.parent) == b.parent);
            CHECK(renumber(a.id) == b.id);
            CHECK(a.kind == b.kind);
            // One segment per stream: the corpus splits a stream CATIA flushed while writing (not determined by a scene).
            CHECK(b.segments.size() == (b.kind == formats::catia::store::kStream || b.parent == 0 ? 1u : 0u));
            if (a.segments.size() <= 1) CHECK(a.segments.size() == b.segments.size());
            for (const auto* x : {&a, &b}) {
                CHECK(x->record_length == 34 + 20 * x->segments.size());
                CHECK(x->descriptor_body == x->record_body);
                CHECK(v5::be32(x->record_body, 0) == x->kind);
                CHECK(v5::be32(x->record_body, 8) == 0);
                std::uint32_t logical = 0;
                for (const v5::Segment& sg : x->segments) {
                    CHECK((sg.length == sg.length2 && sg.logical == logical && sg.ordinal == 0));
                    logical += sg.length;
                }
                CHECK(logical == v5::be32(x->record_body, 4));
            }
            const Vec ad = v5::data_of(c, a), bd = v5::data_of(w, b);
            if (k == 0) {  // the root's list: the corpus's without SurfacicReps
                auto want_list = children(ad);
                std::erase_if(want_list, [&](const auto& t) { return std::get<0>(t) == gone; });
                for (auto& t : want_list) std::get<0>(t) = renumber(std::get<0>(t));
                CHECK(want_list == children(bd));
                if (!gone) CHECK(ad == bd);
            } else if (b.name != uvr::kSkeleton) {
                CHECK(ad == bd);  // the small streams; the inner storages have none
            }
        }
        auto order = [&](const std::vector<const v5::Entry*>& v, bool corpus_ids) {
            std::vector<std::pair<std::uint32_t, std::uint32_t>> by;
            for (const v5::Entry* x : v)
                if (!x->segments.empty()) by.emplace_back(x->segments[0].offset, corpus_ids ? renumber(x->id) : x->id);
            std::sort(by.begin(), by.end());
            std::vector<std::uint32_t> ids;
            for (const auto& p : by) ids.push_back(p.second);
            return ids;
        };
        // Data order: as the corpus files whose streams CATIA wrote at close (the Skeleton is one segment after the small
        // streams); in the others it flushed large streams first or interleaved them, which a scene does not determine.
        const v5::Entry& skeleton = *named(cc, uvr::kSkeleton);
        if (skeleton.segments.size() == 1 && skeleton.segments[0].offset != uvr::kDataStart) {
            std::vector<const v5::Entry*> oe;
            for (const v5::Entry& x : oc.entries) oe.push_back(&x);
            CHECK(order(ce, true) == order(oe, false));
            ++ordered;
        }
        if (!gone) {  // no SurfacicReps: the whole catalog byte for byte but time stamps, root name, sizes and offsets
            ++exact_catalogs;
            auto masked = [](const v5::Catalog& x) {
                Vec m = x.bytes;
                std::fill(m.begin() + 27, m.begin() + 35, 0);
                for (const v5::Entry& en : x.entries) {
                    const std::size_t nb = v5::be32(m, en.at + 24), r = en.at + 28 + nb;
                    for (std::size_t body : {en.at + 4, r + 10}) std::fill(m.begin() + std::ptrdiff_t(body + 4), m.begin() + std::ptrdiff_t(body + 8), 0), std::fill(m.begin() + std::ptrdiff_t(body + 12), m.begin() + std::ptrdiff_t(body + 20), 0);
                    if (en.parent == 0) std::fill(m.begin() + std::ptrdiff_t(en.at + 28), m.begin() + std::ptrdiff_t(en.at + 28 + nb), 0);
                    for (std::size_t k = 0; k < en.segments.size(); ++k) std::fill(m.begin() + std::ptrdiff_t(r + 34 + 20 * k), m.begin() + std::ptrdiff_t(r + 46 + 20 * k), 0);
                }
                std::fill(m.end() - 12, m.end() - 8, 0);
                return m;
            };
            CHECK(masked(cc) == masked(oc));
        }

        // Tessellation: geometry nodes pair up in order with the same points, faces (flags: the body kind), colours,
        // normals and node lead; the edges come back as the same polylines.
        const Vec cs = v5::data_of(c, *named(cc, uvr::kSkeleton)), os = v5::data_of(w, *named(oc, uvr::kSkeleton));
        CHECK(v5::be32(Vec{os[5], os[4], os[3], os[2]}, 0) + 2 == os.size());
        const auto cb = formats::catia::decode_tessellation(ByteView(cs.data(), cs.size()), formats::catia::Generation::Cfv3);
        const auto ob = formats::catia::decode_tessellation(ByteView(os.data(), os.size()), formats::catia::Generation::Cfv3);
        std::vector<const formats::catia::TessBody*> cg, og;
        std::vector<std::pair<std::vector<float>, Color>> cl, ol;
        for (const auto* v : {&cb, &ob})
            for (const auto& b : *v) {
                if (!b.faces.empty()) (v == &cb ? cg : og).push_back(&b);
                for (const auto& ls : b.lines)
                    for (const auto& pl : ls.polylines) (v == &cb ? cl : ol).emplace_back(pl, ls.color);
            }
        CHECK(cl == ol);
        REQUIRE(cg.size() == og.size());
        for (std::size_t k = 0; k < cg.size(); ++k) {
            const auto &a = *cg[k], &b = *og[k];
            CHECK(a.positions.size() == b.positions.size());
            CHECK(std::memcmp(a.positions.data(), b.positions.data(), 4 * std::min(a.positions.size(), b.positions.size())) == 0);
            CHECK(a.normals.size() == b.normals.size());
            CHECK(std::memcmp(a.normals.data(), b.normals.data(), 4 * std::min(a.normals.size(), b.normals.size())) == 0);
            std::vector<const formats::catia::TessFace*> af, bf;
            for (const auto& f : a.faces)
                if (!f.triangles.empty()) af.push_back(&f);
            for (const auto& f : b.faces) bf.push_back(&f);
            REQUIRE(af.size() == bf.size());
            for (std::size_t i = 0; i < af.size(); ++i) {
                CHECK(af[i]->triangles == bf[i]->triangles);
                CHECK(af[i]->flags == bf[i]->flags);
                CHECK(af[i]->color == bf[i]->color);
            }
            CHECK(cs[a.offset - 1] == os[b.offset - 1]);  // the node lead: 0x30 solid, 0x20 surface
            solid += os[b.offset - 1] == uvr::kLeadSolid;
            ++nodes;
        }
    }
    CHECK(exact_catalogs == 1);
    CHECK(ordered == 6);
    std::printf("  %zu binary representations re-encoded, %zu geometry nodes (%zu solid) compared\n", corpus.size(), nodes, solid);
}
#endif
