// CATIA CGMGeom: varint integers, framing, compact transcoding and B-rep decode of corpus parts
// (skipped when the samples folder is absent).
#include <cmath>
#include <functional>
#include <optional>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <vector>

#include "cadcore/error.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_compact.hpp"
#include "formats/catia/cgm_model.hpp"
#include "harness.hpp"
#include "support/cgm_ir.hpp"
#include "testgen/testgen.hpp"
#include "support/fixtures.hpp"

using namespace cadcore;
namespace cgm = cadcore::formats::catia::cgm;
namespace fs = std::filesystem;

namespace {
// A corpus part's framed stream (the part named by a manifest key; the case skips when it is absent).
cgm::Stream stream(const char* key, std::vector<std::uint8_t>& keep) {
    const fs::path p = testsupport::local(key);  // SKIPs the case when the manifest entry or file is absent
    const auto file = testsupport::read_file(p);
    const auto st = cgm::find_stream(ByteView(file.data(), file.size()));
    REQUIRE(st.has_value());
    keep.assign(st->begin(), st->end());
    return cgm::frame(ByteView(keep.data(), keep.size()));
}
std::uint32_t var(std::vector<std::uint8_t> b) {
    std::size_t k = 0;
    return cgm::varint(ByteView(b.data(), b.size()), k);
}
}  // namespace

TEST_CASE("CGM varint: small values and byte-presence tags") {
    CHECK(var({0x80}) == 0);
    CHECK(var({0x85}) == 5);
    CHECK(var({0x08, 0xda}) == 0xda);
    CHECK(var({0x10, 0x01}) == 0x100);           // byte 1 only
    CHECK(var({0x18, 0x01, 0x01}) == 0x101);
    CHECK(var({0x30, 0x84, 0x02}) == 0x028400);  // bytes 1 and 2
    CHECK(var({0x38, 0x93, 0x9f, 0x01}) == 0x019f93);
}

TEST_CASE("CGM fixed-width dialect: header, records, u32 reference counts, rejection of a broken record") {
    auto u16 = [](std::vector<std::uint8_t>& b, unsigned v) { b.push_back(std::uint8_t(v)); b.push_back(std::uint8_t(v >> 8)); };
    auto u32 = [&](std::vector<std::uint8_t>& b, std::uint32_t v) { u16(b, v & 0xffff); u16(b, v >> 16); };
    std::vector<std::uint8_t> records;
    auto record = [&](std::uint32_t id, unsigned type, const std::vector<std::uint32_t>& body) {
        u32(records, id); u16(records, type); u16(records, 0xb3); u32(records, 0); u32(records, std::uint32_t(4 * body.size())); u32(records, 0);
        records.push_back(0);
        for (std::uint32_t v : body) u32(records, v);
    };
    record(1, 513, {1, 2});  // a volume of shell 2
    record(2, 520, {0, 0, 1});  // a shell without faces: refs 0, count 0, i16 kind, i16
    std::vector<std::uint8_t> s{1};
    u32(s, 0);
    const std::string version = "CGM-CXR5/test";
    u32(s, std::uint32_t(version.size()));
    s.insert(s.end(), version.begin(), version.end());
    s.resize(s.size() + 29);
    u16(s, 1); u16(s, 0xb3); u32(s, std::uint32_t(records.size())); u32(s, 68); u32(s, 0);
    s.push_back(0);
    const std::size_t first = s.size();
    s.insert(s.end(), records.begin(), records.end());
    const cgm::Stream st = cgm::frame(ByteView(s.data(), s.size()));
    CHECK(st.dialect == cgm::Dialect::Fixed);
    CHECK(st.level == 68);
    REQUIRE(st.records.size() == 2);
    CHECK(st.records[1].id == 2);
    const cgm::Ir ir = cgm::decode(st);
    REQUIRE(ir.shells.size() == 1);
    CHECK(ir.shells[0].solid);
    std::vector<std::uint8_t> broken = s;
    broken[first + 6] = 0;  // the record marker
    bool rejected = false;
    try { cgm::frame(ByteView(broken.data(), broken.size())); } catch (const DecodeError&) { rejected = true; }
    CHECK(rejected);
}

TEST_CASE("CGM corpus parts: framing and B-rep decode") {
    std::vector<std::uint8_t> keep;
    const auto st = stream("cgm.part.1", keep);
    const cgm::Stream& fr = st;
    CHECK(fr.dialect == cgm::Dialect::Varint);
    CHECK(fr.records.size() == 221);
    const cgm::Ir ir = cgm::decode(fr);
    CHECK(ir.faces.size() == 8);
    CHECK(ir.skipped.empty());
    std::size_t solids = 0;
    for (const auto& sh : ir.shells) solids += sh.solid;
    CHECK(solids == 1);
    const auto bin = cgm::serialize(ir);
    const std::string problem = testsupport::validate_serialized_ir(bin, ir);
    CAPTURE(problem);
    CHECK(problem.empty());
}

TEST_CASE("CGM compact records: canonical form") {
    // 2011Spring edge (compact integers, no edge-curve reference): v0 v1 p0 p1 as self - target
    const std::vector<std::uint8_t> edge = {0x09, 0x0f, 0x07, 0x0b, 0x21};
    cgm::Record r;
    r.id = 100;
    r.type = 511;
    r.body = ByteView(edge.data(), edge.size());
    const cgm::Canonical c = cgm::canonical(r, cgm::CompactLayout{true, false});
    REQUIRE(c.refs.size() == 4);
    CHECK(c.refs[0] == 98);   // 09: +2
    CHECK(c.refs[1] == 104);  // 0f: -4
    CHECK(c.refs[2] == 102);  // 07: -2
    CHECK(c.refs[3] == 103);  // 0b: -3
    CHECK((c.payload == std::vector<std::uint8_t>{0x21}));
    // shell: one face, bits kind 3 (11), sense +1; closing -1 (raw i16 when integers are not compact)
    const std::vector<std::uint8_t> shell = {0x81, 0x03, 0x13, 0xff, 0xff};
    r.type = 520;
    r.body = ByteView(shell.data(), shell.size());
    const cgm::Canonical s = cgm::canonical(r, cgm::CompactLayout{false, true});
    REQUIRE(s.refs.size() == 1);
    CHECK(s.refs[0] == 101);
    CHECK((s.payload == std::vector<std::uint8_t>{0x81, 3, 0, 1, 0, 0xff, 0xff}));
}

TEST_CASE("CGM compact layouts") {
    const struct { const char* part; std::uint8_t f0; bool ints, ref, derived, fall2009; } parts[] = {
        {"cgm.part.2", 0, false, true, false, false},
        {"cgm.part.3", 0x06, true, true, false, false},
        {"cgm.part.4", 0x0b, true, true, false, true},
        {"cgm.part.5", 0x01, false, true, false, true},
    };
    for (const auto& pt : parts) {
        std::vector<std::uint8_t> keep;
        const auto st = stream(pt.part, keep);
        CHECK(st.dialect == cgm::Dialect::Compact);
        const auto layout = cgm::compact_layout(st);
        REQUIRE(layout.has_value());
        if (pt.f0) CHECK(st.features.at(0) == pt.f0);
        CHECK(layout->fall2009 == pt.fall2009);
        if (pt.fall2009) {
            CHECK(layout->compact_ints == pt.ints);
            for (const auto& c : cgm::canonical_records(st, *layout)) CHECK(c.error.empty());
        } else if (pt.f0) {
            CHECK(layout->compact_ints == pt.ints);
            CHECK(layout->edge_curve_ref == pt.ref);
            CHECK(layout->derived == pt.derived);
        }
    }
}

// Corpus parts: faces decoded (all of them when `faces` equals `decoded`), one per stored form.
TEST_CASE("CGM corpus parts: faces per stored form") {
    const struct { const char* part; std::size_t faces, decoded; } parts[] = {
        // 2011Spring, 2011Fall, 2009Fall compact integers
        {"cgm.part.2", 8, 8},
        {"cgm.part.3", 40, 40},
        {"cgm.part.4", 22, 22},
        // 2017Fall+ loop blocks without ints; 2018Fall+ Hermite closing byte; carriers over fillets
        {"cgm.part.6", 396, 396},
        {"cgm.part.7", 331, 331},
        {"cgm.part.8", 2286, 2286},
    };
    for (const auto& pt : parts) {
        std::vector<std::uint8_t> keep;
        const auto st = stream(pt.part, keep);
        const cgm::Ir ir = cgm::decode(st);
        CHECK(ir.faces.size() == pt.decoded);
        CHECK(ir.faces.size() + ir.skipped.size() >= pt.faces);
        if (pt.faces == pt.decoded) CHECK(ir.skipped.empty());
    }
}

// Newer kinds: `decoded` faces; `check` tests their parameters.
struct KindPart { const char* part; std::size_t faces, decoded, count = 0; };  // count: kind instances (0: some)
void kind_part(const KindPart& pt, bool surface, std::uint32_t kind, const std::function<void(const cgm::Ir&, std::size_t)>& check) {
    std::vector<std::uint8_t> keep;
    const auto st = stream(pt.part, keep);
    const cgm::Ir ir = cgm::decode(st);
    CHECK(ir.faces.size() == pt.decoded);
    CHECK(ir.faces.size() + ir.skipped.size() >= pt.faces);
    std::size_t n = 0;
    const std::size_t count = surface ? ir.surfaces.size() : ir.pcurves.size();
    for (std::size_t i = 0; i < count; ++i)
        if ((surface ? ir.surfaces[i].kind : ir.pcurves[i].kind) == kind) { ++n; check(ir, i); }
    CHECK((pt.count ? n == pt.count : n > 0));
}

TEST_CASE("CGM surfaces: fillets (216), revolutions (211), ruled (243, 251), extrusions of 3D curves (210)") {
    kind_part({"cgm.part.20", 571, 571, 28}, true, cgm::SurfFillet, [](const cgm::Ir& ir, std::size_t i) {
        const auto& p = ir.surfaces[i].p;
        const std::size_t k = std::size_t(p.at(0));
        REQUIRE(p.size() == 1 + 31 * k + 4);
        // first section: both contact points at the same distance from the centre
        auto d = [&](int a) { double t = 0; for (int j = 0; j < 3; ++j) { const double x = p[1 + k + a + j] - p[1 + k + 6 + j]; t += x * x; } return t; };
        CHECK(std::abs(d(0) - d(3)) < 1e-9 * (1 + d(0)));
    });
    kind_part({"cgm.part.21", 65, 65, 6}, true, cgm::SurfRevolution, [](const cgm::Ir& ir, std::size_t i) {
        const auto& p = ir.surfaces[i].p;
        REQUIRE(p.size() >= 15);
        CHECK((p[13] >= 1 && p[13] <= 3));
    });
    auto ruled = [](const cgm::Ir& ir, std::size_t i) {
        const auto& p = ir.surfaces[i].p;
        const std::size_t k = std::size_t(p.at(0));
        REQUIRE(p.size() == 1 + 19 * k + 4);
        CHECK(p[1] == p[1 + 19 * k]);          // u0 is the first knot
        CHECK(p[2 + 19 * k] > p[1 + 19 * k]);
    };
    for (const KindPart& pt : {KindPart{"cgm.part.9", 39, 39},
                                  KindPart{"cgm.part.10", 717, 717},
                                  KindPart{"cgm.part.11", 20, 20}})
        kind_part(pt, true, cgm::SurfRuled, ruled);
    // extrusion of a 3D curve: d, then a profile of form 2 (line) or 3 (B-spline: degree nk knots np rational poles)
    kind_part({"cgm.part.12", 18, 15, 4}, true, cgm::SurfExtrusionCurve, [](const cgm::Ir& ir, std::size_t i) {
        const auto& p = ir.surfaces[i].p;
        REQUIRE(p.size() > 4);
        CHECK(p[0] * p[0] + p[1] * p[1] + p[2] * p[2] > 0);
        CHECK((p[3] == 2 || p[3] == 3));
        if (p[3] == 3) {
            const std::size_t deg = std::size_t(p[4]), nk = std::size_t(p[5]), np = std::size_t(p[6 + nk]);
            CHECK(nk == np + deg + 1);
            CHECK(p.size() == 8 + nk + 3 * np + (p[7 + nk] != 0 ? np : 0));
        }
    });
}

TEST_CASE("CGM p-curves: B-splines (170), expressions (155)") {
    // B-spline coedge ranges lie in their knot ranges (vertex parameters are offsets within a knot
    // segment, the first segment starting at the first knot)
    auto bspline = [](const cgm::Ir& ir, std::size_t i) {
        const auto& p = ir.pcurves[i].p;
        const std::size_t deg = std::size_t(p.at(0)), nk = std::size_t(p.at(1)), np = std::size_t(p.at(2 + nk));
        REQUIRE(nk == np + deg + 1);
        REQUIRE(p.size() == 4 + nk + 2 * np);
        const double lo = p[2 + deg], hi = p[2 + nk - deg - 1], tol = 1e-4 * (hi - lo);
        for (const auto& ce : ir.coedges)
            if (ce.pcurve == i) {
                CHECK(std::min(ce.t0, ce.t1) >= lo - tol);
                CHECK(std::max(ce.t0, ce.t1) <= hi + tol);
            }
    };
    for (const KindPart& pt : {KindPart{"cgm.part.13", 299, 299},
                                  KindPart{"cgm.part.14", 507, 507},
                                  KindPart{"cgm.part.15", 379, 379}})
        kind_part(pt, false, cgm::PcBSpline, bspline);
    // expression trees: two well-formed trees after the 4 head values
    auto expr = [](const cgm::Ir& ir, std::size_t i) {
        const auto& p = ir.pcurves[i].p;
        std::size_t k = 4;
        std::function<void()> node = [&] {
            REQUIRE(k + 2 <= p.size());
            const int code = int(p[k]);
            CHECK((code == 1 || code == 2 || code == 3 || code == 4 || code == 7));
            k += 2 + std::size_t(p[k + 1]);
            REQUIRE(k < p.size());
            const int kids = int(p[k++]);
            for (int j = 0; j < kids; ++j) node();
        };
        node();
        node();
        CHECK(k == p.size());
    };
    for (const KindPart& pt : {KindPart{"cgm.part.16", 216, 216},
                                  KindPart{"cgm.part.17", 3872, 3872},
                                  KindPart{"cgm.part.18", 328, 328}})
        kind_part(pt, false, cgm::PcExpr, expr);
}

TEST_CASE("CGM points: parameters are offsets within a Hermite segment") {
    // segment numbers are shifted by the knot vector's offset field (-7 on trimmed curves of this part)
    std::vector<std::uint8_t> keep;
    const auto st = stream("cgm.part.19", keep);
    const cgm::Ir ir = cgm::decode(st);
    std::size_t hermite = 0, outside = 0;
    for (const auto& c : ir.coedges) {
        const auto& pc = ir.pcurves[c.pcurve];
        if (pc.kind != cgm::PcHermite) continue;
        const auto n = std::size_t(pc.p[0]);
        const double k0 = pc.p[1], k1 = pc.p[n], tol = 1e-9 * (1 + std::abs(k1));
        ++hermite;
        if (std::min(c.t0, c.t1) < k0 - tol || std::max(c.t0, c.t1) > k1 + tol) ++outside;
    }
    CHECK(hermite > 100);
    CHECK(outside == 0);
    for (const auto& k : ir.skipped) CHECK(k.why.find("point segment") == std::string::npos);
}

TEST_CASE("CGM p-curves: a circle between two distinct vertices is never a whole turn (edge curves that span the circle)") {
    // An edge curve whose map to a circle p-curve covers one full period of both curves gives the edge no extent on the circle;
    // the coedge then runs over the circle record's own range (cgm_model.cpp, full_period_range). Before that rule such coedges
    // were decoded as full turns, which no edge between two vertices is.
    std::size_t circles = 0, turns = 0;
    for (const char* key : {"cgm.part.1", "cgm.part.2", "cgm.part.3", "cgm.part.4", "cgm.part.5", "cgm.part.6", "cgm.part.7", "cgm.part.8", "cgm.part.9", "cgm.part.10",
                            "cgm.part.11", "cgm.part.12", "cgm.part.13", "cgm.part.14", "cgm.part.15", "cgm.part.16", "cgm.part.17", "cgm.part.18", "cgm.part.19", "cgm.part.20", "cgm.part.21", "cgm.part.22", "cgm.part.23", "cgm.part.24"}) {
        if (!testsupport::manifest().count(key)) continue;
        std::vector<std::uint8_t> keep;
        const auto st = stream(key, keep);
        const cgm::Ir ir = cgm::decode(st);
        for (const auto& c : ir.coedges) {
            const auto& pc = ir.pcurves[c.pcurve];
            if ((pc.kind != cgm::PcCircle && pc.kind != cgm::PcLine) || ir.edges[c.edge].v0 == ir.edges[c.edge].v1) continue;
            double period = 0;
            if (pc.kind == cgm::PcCircle) period = 6.283185307179586 * pc.p[2] * pc.p[3];
            else if (const auto& sf = ir.surfaces[pc.surface]; sf.kind == cgm::SurfCylinder && std::abs(pc.p[3]) < 1e-12 * std::abs(pc.p[2]) && pc.p[2] != 0) period = 6.283185307179586 * sf.p.back() / std::abs(pc.p[2]);
            if (!(period > 0)) continue;
            ++circles;
            if (std::abs(std::abs(c.t1 - c.t0) - period) <= 1e-6 * period) ++turns;
        }
    }
    CHECK(circles > 0);
    CHECK(turns == 0);
}

TEST_CASE("CGM stream lookup: a document without exact geometry says why") {
    const std::vector<std::uint8_t> junk(64, 0x5a);
    const auto a = cgm::locate_stream(ByteView(junk.data(), junk.size()));
    CHECK(!a.data);
    CHECK(a.why == "not a V5 store (no V5_CFV header)");
    // a generated part holds a stored tessellation and no CGMGeom stream
    const auto models = testgen::canonical_models();
    REQUIRE(!models.empty());
    const auto files = testgen::write_catpart(models[0], {});
    REQUIRE(!files.empty());
    const auto& f = files[0].second;
    const auto b = cgm::locate_stream(ByteView(f.data(), f.size()));
    CHECK(!b.data);
    CHECK(!b.why.empty());
    CHECK(!cgm::find_stream(ByteView(f.data(), f.size())));
}
