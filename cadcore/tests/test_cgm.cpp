// CATIA CGMGeom: varint integers, framing, compact transcoding and B-rep decode of corpus parts
// (skipped when the samples folder is absent).
#include <cmath>
#include <cstring>
#include <initializer_list>
#include <tuple>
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

// Little-endian bytes of a fixed-width body (u32 counts and references, i16, f64).
struct Le {
    std::vector<std::uint8_t> b;
    Le& u8(unsigned v) { b.push_back(std::uint8_t(v)); return *this; }
    Le& i16(int v) { u8(unsigned(v) & 0xff); return u8(unsigned(v) >> 8 & 0xff); }
    Le& u32(std::uint32_t v) { i16(int(v & 0xffff)); return i16(int(v >> 16)); }
    Le& f64s(std::initializer_list<double> ds) {
        for (double d : ds) { std::uint64_t v; std::memcpy(&v, &d, 8); u32(std::uint32_t(v)); u32(std::uint32_t(v >> 32)); }
        return *this;
    }
    Le& refs(std::initializer_list<std::uint32_t> ids) { u32(std::uint32_t(ids.size())); for (auto id : ids) u32(id); return *this; }
};

// A fixed-width dialect stream (CXR4/5, CGA-V2): header with the release string, directory, 21-byte record headers.
struct FixedStream {
    std::vector<std::uint8_t> records;
    void add(std::uint32_t id, unsigned type, const Le& body) {
        Le h;
        h.u32(id).i16(int(type)).i16(0xb3).u32(0).u32(std::uint32_t(body.b.size())).u32(0).u8(0);
        records.insert(records.end(), h.b.begin(), h.b.end());
        records.insert(records.end(), body.b.begin(), body.b.end());
    }
    std::vector<std::uint8_t> bytes(const std::string& version) const {
        Le s;
        s.u8(1).u32(0).u32(std::uint32_t(version.size()));
        s.b.insert(s.b.end(), version.begin(), version.end());
        s.b.resize(s.b.size() + 29);
        s.i16(1).i16(0xb3).u32(std::uint32_t(records.size())).u32(68).u32(0).u8(0);
        s.b.insert(s.b.end(), records.begin(), records.end());
        return s.b;
    }
};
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
    FixedStream fx;
    fx.add(1, 513, Le().refs({2}));         // a volume of shell 2
    fx.add(2, 520, Le().refs({}).u32(0).i16(1).i16(0));  // a shell without faces: count 0, i16 kind, i16
    const auto s = fx.bytes("CGM-CXR5/test");
    const cgm::Stream st = cgm::frame(ByteView(s.data(), s.size()));
    CHECK(st.dialect == cgm::Dialect::Fixed);
    CHECK(st.level == 68);
    REQUIRE(st.records.size() == 2);
    CHECK(st.records[1].id == 2);
    const cgm::Ir ir = cgm::decode(st);
    REQUIRE(ir.shells.size() == 1);
    CHECK(ir.shells[0].solid);
    std::vector<std::uint8_t> broken = s;
    broken[s.size() - fx.records.size() + 6] = 0;  // the first record's marker
    bool rejected = false;
    try { cgm::frame(ByteView(broken.data(), broken.size())); } catch (const DecodeError&) { rejected = true; }
    CHECK(rejected);
}

namespace {
// One face on surface `sf` bounded by one coedge on line 12 (ids 11 to 22): edge curve 13 maps line 11's parameter q onto
// line 12 through a table of two entries stored as 0 10 4 2; its points are at q = 0 and 4.
void table_face(FixedStream& fx, std::uint32_t sf) {
    fx.add(11, 150, Le().refs({sf}).f64s({0, 0, 1, 0, 0, 4}));
    fx.add(12, 150, Le().refs({sf}).f64s({0, 0, 0, 1, 2, 10}));
    Le ec;
    ec.refs({11, 12}).u32(2);
    ec.i16(0).f64s({0, 4, 0});                                     // the first curve
    ec.i16(5).f64s({0, 4, 0, 10, 2}).u32(2).f64s({0, 10, 4, 2});  // range, image range, table
    ec.f64s({0, 4, 0}).u32(0);                                     // closing range, 4 bytes
    fx.add(13, 193, ec);
    fx.add(14, 14, Le().refs({13}).u32(1).f64s({0}).u32(1));
    fx.add(15, 14, Le().refs({13}).u32(1).f64s({4}).u32(1));
    fx.add(16, 510, Le().refs({}));
    fx.add(17, 510, Le().refs({}));
    fx.add(18, 511, Le().refs({13, 16, 17, 14, 15}).u8(0x21));
    fx.add(19, 521, Le().refs({12, 18, sf}).u32(1).i16(0).i16(0).i16(0).i16(1).i16(0).i16(0).i16(0));
    fx.add(20, 512, Le().refs({sf, 19}).i16(1));
    fx.add(21, 520, Le().refs({20}).u32(1).i16(0).i16(1).i16(0));
    fx.add(22, 513, Le().refs({21}));
}
const std::initializer_list<double> kPlaneXY{0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, -100, 100, -100, 100};
}  // namespace

TEST_CASE("CGM edge-curve tables (map 5): (parameter, image) pairs before CXR5, parameters then images from CXR5 on") {
    // Pairs (0 -> 10, 4 -> 2): the points land on 10 and 2. Parameters 0 10, images 4 2: on 4 and 4 + (4 / 10) (2 - 4) = 3.2.
    FixedStream fx;
    fx.add(10, 200, Le().refs({}).f64s(kPlaneXY));
    table_face(fx, 10);
    for (const auto& [version, t0, t1] : {std::tuple{"CGM-CXR4/test", 10.0, 2.0}, std::tuple{"CGA-V2R4/test", 10.0, 2.0}, std::tuple{"CGM-CXR5/test", 4.0, 3.2}}) {
        CAPTURE(version);
        const auto s = fx.bytes(version);
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        CHECK(ir.skipped.empty());
        REQUIRE(ir.coedges.size() == 1);
        CHECK(std::abs(ir.coedges[0].t0 - t0) < 1e-12);
        CHECK(std::abs(ir.coedges[0].t1 - t1) < 1e-12);
    }
}

TEST_CASE("CGM offset surfaces (214): the carrier, in its own parameters, is the surface; class 0 is the offset of the base") {
    // Offset 30 of base 9 by d, carrier 8 of the class the offset names. A plane carrier may turn its frame against the
    // base's (U here); a cylinder carrier (r 2) stores s = 2 / 4, so that u is the base's (su 4); a sphere carrier (r 3)
    // stores the base's k (5); a cone carrier stores a v offset (its point at v is the one at v - 1.5); a torus carrier
    // stores the base's scales (8, 6) against its own radii (8, 4): the torus is written with them (16 values).
    struct Case { const char* name; unsigned type; std::vector<double> carrier, base; double d; int cls; };
    const std::vector<double> plane_base(kPlaneXY);
    const std::vector<Case> cases{
        {"plane", 200, {0, 0, 2, -1, 0, 0, 0, 1, 0, 1, 1, -100, 100, -100, 100}, plane_base, 2, 5},
        {"cylinder", 201, {0, 0, 0, 1, 0, 0, 0, 1, 0, 2, 0, 6, -1, 1, 0.5, 1, 0}, {0, 0, 0, 1, 0, 0, 0, 1, 0, 4, 0, 6, -1, 1, 1, 1, 0}, -2, 1},
        {"sphere", 203, {0, 0, 0, 3, 0, 0, 0, 3, 0, 0, 0, 3, 3, 0, 6, -1, 1, 5, 0}, {0, 0, 0, 5, 0, 0, 0, 5, 0, 0, 0, 5, 5, 0, 6, -1, 1, 5, 0}, -2, 2},
        {"cone", 202, {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 3, 0, 6, 0, 1, 7, 1, 1.5, 0, 6}, {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 5, 0, 6, 0, 1, 7, 1, 0, 0, 6}, -2, 4},
        {"torus", 204, {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0, 6, 0, 6, 0, 6, 0, 6, 8, 6, 0}, {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 6, 0, 6, 0, 6, 0, 6, 8, 6, 0}, -2, 3},
        {"no carrier", 200, {0, 0, 2, -1, 0, 0, 0, 1, 0, 1, 1, -100, 100, -100, 100}, plane_base, 2, 0},
    };
    for (const Case& c : cases) {
        CAPTURE(c.name);
        Le carrier, base;
        carrier.refs({});
        base.refs({});
        for (double x : c.carrier) carrier.f64s({x});
        for (double x : c.base) base.f64s({x});
        FixedStream f;
        f.add(8, c.type, carrier);
        f.add(9, c.type, base);
        f.add(30, 214, Le().refs({8, 9}).f64s({c.d}).i16(c.cls).f64s({-100, 100, -100, 100}));
        table_face(f, 30);
        const auto s = f.bytes("CGM-CXR5/test");
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        CHECK(ir.skipped.empty());
        REQUIRE(ir.faces.size() == 1);
        const auto& sf = ir.surfaces[ir.faces[0].surface];
        const std::string name = c.name;
        if (name == "no carrier") {
            CHECK(sf.kind == cgm::SurfOffset);
            REQUIRE(sf.p.size() == 2);
            CHECK(ir.surfaces[std::size_t(sf.p[0])].id == 9);
            CHECK(sf.p[1] == c.d);
            CHECK(ir.warnings.empty());
            continue;
        }
        CHECK(sf.id == 8);
        CHECK(ir.warnings.empty());
        if (name == "plane") CHECK((std::vector<double>(sf.p.begin(), sf.p.begin() + 6) == std::vector<double>{0, 0, 2, -1, 0, 0}));
        if (name == "cylinder") CHECK((std::vector<double>(sf.p.begin() + 9, sf.p.end()) == std::vector<double>{2, 4}));
        if (name == "sphere") CHECK((std::vector<double>(sf.p.begin() + 12, sf.p.end()) == std::vector<double>{5}));
        if (name == "torus") { CHECK(sf.kind == cgm::SurfTorus); CHECK((std::vector<double>(sf.p.begin() + 12, sf.p.end()) == std::vector<double>{8, 4, 8, 6})); }
        if (name == "cone") CHECK((std::vector<double>(sf.p.begin() + 12, sf.p.end()) == std::vector<double>{0, 1.5, 7}));
    }
    // a class that does not name the carrier's type, or names no type, is a malformed offset: its face is skipped
    for (const int cls : {1, 7}) {
        CAPTURE(cls);
        Le carrier, base;
        carrier.refs({});
        base.refs({});
        for (double x : cases[0].carrier) carrier.f64s({x});
        for (double x : cases[0].base) base.f64s({x});
        FixedStream f;
        f.add(8, 200, carrier);
        f.add(9, 200, base);
        f.add(30, 214, Le().refs({8, 9}).f64s({2}).i16(cls).f64s({-100, 100, -100, 100}));
        table_face(f, 30);
        const auto s = f.bytes("CGM-CXR5/test");
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        CHECK(ir.faces.empty());
        REQUIRE(ir.skipped.size() == 1);
        CHECK(ir.skipped[0].why.find("offset carrier class") != std::string::npos);
    }
}

TEST_CASE("CGM extrusions (210): u is the profile's parameter plus the stored offset") {
    // Extrusion 41 of line 40 (o = (1, 2), d = (1, 0) on plane 10) along z, scale 1, offset 3: its profile is the line moved
    // by 3 along itself, so that u = 0 is the profile's t = 3. A scale other than 1 is reported, not guessed.
    for (double scale : {1.0, 2.0}) {
        CAPTURE(scale);
        FixedStream fx;
        fx.add(10, 200, Le().refs({}).f64s(kPlaneXY));
        fx.add(40, 150, Le().refs({10}).f64s({1, 2, 1, 0, 0, 5}));
        fx.add(41, 210, Le().refs({40}).f64s({0, 0, 1, -1, 1, scale, 3}));
        table_face(fx, 41);
        const auto s = fx.bytes("CGM-CXR5/test");
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        if (scale != 1) {
            CHECK(ir.faces.empty());
            REQUIRE(ir.skipped.size() == 1);
            CHECK(ir.skipped[0].why.find("profile parameter scale") != std::string::npos);
            continue;
        }
        CHECK(ir.skipped.empty());
        REQUIRE(ir.faces.size() == 1);
        const auto& sf = ir.surfaces[ir.faces[0].surface];
        CHECK(sf.kind == cgm::SurfExtrusion);
        REQUIRE(sf.p.size() == 4);
        CHECK((std::vector<double>(sf.p.begin() + 1, sf.p.end()) == std::vector<double>{0, 0, 1}));
        const auto& profile = ir.pcurves[std::size_t(sf.p[0])];
        CHECK(profile.kind == cgm::PcLine);
        CHECK((profile.p == std::vector<double>{4, 2, 1, 0}));
    }
}

TEST_CASE("CGM ruled surfaces (243): the stored v values at the two curves map to the IR's 0 and 1") {
    // Two sections (knots 0 1) with A = (k, 0, 0), B = (k, 0, 4), A' = B' = (1, 0, 0), A'' = B'' = 0. Stored v values 2 (at A)
    // and 6 (at B): the IR's A (v = 0) is 2 below the stored A along B - A, its B (v = 1) one unit above that. Equal v values
    // are reported, not decoded; without them the sections are the IR's.
    for (const auto& w : {std::vector<double>{2, 6}, std::vector<double>{}, std::vector<double>{3, 3}}) {
        CAPTURE(w.size());
        Le g;
        g.refs({}).u32(2).u32(5).u32(0).u32(0).u32(2).u32(0).f64s({0, 1}).u32(6).u32(6);
        for (double k : {0.0, 1.0}) g.f64s({k, 0, 0, k, 0, 4});
        for (int k = 0; k < 2; ++k) g.f64s({1, 0, 0, 1, 0, 0});
        for (int k = 0; k < 2; ++k) g.f64s({0, 0, 0, 0, 0, 0});
        g.f64s({0, 1, 0, 1});
        for (double x : w) g.f64s({x});
        FixedStream fx;
        fx.add(50, 243, g);
        table_face(fx, 50);
        const auto s = fx.bytes("CGM-CXR5/test");
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        if (w.size() == 2 && w[0] == w[1]) {
            CHECK(ir.faces.empty());
            REQUIRE(ir.skipped.size() == 1);
            CHECK(ir.skipped[0].why.find("ruled surface parameters of its two curves") != std::string::npos);
            continue;
        }
        CHECK(ir.skipped.empty());
        REQUIRE(ir.faces.size() == 1);
        const auto& sf = ir.surfaces[ir.faces[0].surface];
        CHECK(sf.kind == cgm::SurfRuled);
        REQUIRE(sf.p.size() == 1 + 2 + 36 + 4);
        const double a = w.empty() ? 0 : -2, b = w.empty() ? 4 : -1;
        CHECK((std::vector<double>(sf.p.begin() + 3, sf.p.begin() + 15) == std::vector<double>{0, 0, a, 0, 0, b, 1, 0, a, 1, 0, b}));
        CHECK((std::vector<double>(sf.p.begin() + 15, sf.p.begin() + 27) == std::vector<double>{1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0}));
    }
}

TEST_CASE("CGM points: segment numbers count from the knot at parameter 0 (the knot vector's 5th field: knots before it)") {
    // Hermite 12 (u = t, v = 0) on knots 9 14 18 22 26 with 5th field -2: segment 4 starts at 14 (knot 2), segment 6 at 22.
    FixedStream fx;
    fx.add(10, 200, Le().refs({}).f64s(kPlaneXY));
    Le h;
    h.refs({10}).u32(5).u32(0).u32(0).u32(5).u32(std::uint32_t(-2)).f64s({9, 14, 18, 22, 26});
    h.u32(6).u32(3).u32(3).u32(3).u32(6).i16(5).i16(-2);
    h.f64s({9, 14, 18, 22, 26, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0}).i16(0).f64s({14, 23}).i16(-2);
    fx.add(12, 160, h);
    fx.add(13, 193, Le().refs({12}).u32(1).i16(0).f64s({14, 23, 0}).u32(0));
    fx.add(14, 14, Le().refs({13}).u32(1).f64s({0}).u32(4));
    fx.add(15, 14, Le().refs({13}).u32(1).f64s({1}).u32(6));
    fx.add(16, 510, Le().refs({}));
    fx.add(17, 510, Le().refs({}));
    fx.add(18, 511, Le().refs({13, 16, 17, 14, 15}).u8(0x21));
    fx.add(19, 521, Le().refs({12, 18, 10}).u32(1).i16(0).i16(0).i16(0).i16(1).i16(0).i16(0).i16(0));
    fx.add(20, 512, Le().refs({10, 19}).i16(1));
    fx.add(21, 520, Le().refs({20}).u32(1).i16(0).i16(1).i16(0));
    fx.add(22, 513, Le().refs({21}));
    const auto s = fx.bytes("CGM-CXR5/test");
    const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
    CHECK(ir.skipped.empty());
    REQUIRE(ir.coedges.size() == 1);
    CHECK(ir.coedges[0].t0 == 14);
    CHECK(ir.coedges[0].t1 == 23);
}

TEST_CASE("CGM fillets (216): a 31-byte tail's first f64 is the v scale (IR v0 v1 = 0, rho); the box is the face's extent") {
    // Fillet 41 (2 sections, box u 0..1, v -0.7..1.3) with tail rho 0.7; a face bounded by a line v = 0.5 on it. Without the
    // 31-byte tail the box stays.
    for (const bool tail : {true, false}) {
        CAPTURE(tail);
        FixedStream fx;
        Le f;
        f.refs({}).u32(2).u32(5).u32(0).u32(0).u32(2).u32(0).f64s({0, 1}).u32(6).u32(6);
        for (int i = 0; i < 60; ++i) f.f64s({0.0});
        f.f64s({0, 1, -0.7, 1.3});
        if (tail) f.f64s({0.7}).u32(std::uint32_t(-1)).f64s({-0.7, 1.4}).u8(1).u8(0).u8(0);
        fx.add(41, 216, f);
        fx.add(12, 150, Le().refs({41}).f64s({0, 0.5, 1, 0, 0, 1}));
        fx.add(13, 193, Le().refs({12}).u32(1).i16(0).f64s({0, 1, 0}).u32(0));
        fx.add(14, 14, Le().refs({13}).u32(1).f64s({0}).u32(1));
        fx.add(15, 14, Le().refs({13}).u32(1).f64s({1}).u32(1));
        fx.add(16, 510, Le().refs({}));
        fx.add(17, 510, Le().refs({}));
        fx.add(18, 511, Le().refs({13, 16, 17, 14, 15}).u8(0x21));
        fx.add(19, 521, Le().refs({12, 18, 41}).u32(1).i16(0).i16(0).i16(0).i16(1).i16(0).i16(0).i16(0));
        fx.add(20, 512, Le().refs({41, 19}).i16(1));
        fx.add(21, 520, Le().refs({20}).u32(1).i16(0).i16(1).i16(0));
        fx.add(22, 513, Le().refs({21}));
        const auto s = fx.bytes("CGM-CXR5/test");
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        CHECK(ir.skipped.empty());
        REQUIRE(ir.surfaces.size() == 1);
        const auto& p = ir.surfaces[0].p;
        REQUIRE(ir.surfaces[0].kind == cgm::SurfFillet);
        CHECK(p[p.size() - 4] == 0);
        CHECK(p[p.size() - 3] == 1);
        CHECK(p[p.size() - 2] == (tail ? 0 : -0.7));
        CHECK(p[p.size() - 1] == (tail ? 0.7 : 1.3));
    }
}

TEST_CASE("CGM hyperbola p-curves (154): the IR keeps t, the coordinate along Y; extrusions of one and bent planes (246) are written") {
    // Hyperbola 12 on plane 10: c (1, 2), X (0, 1), Y (-1, 0), a 3, b 2, range -5 .. 1.5; one edge curve of it alone, points at
    // t = -4 and 1. The IR's p-curve is (c, X, Y, a, b) and the coedge's parameters are t. An extrusion of it, and a bent plane
    // (frame A: the identity moved by (1, 2, 3); frame B: the identity; R 11) on plane 10, are written too.
    const double a = 3, b = 2;
    for (const char* surface : {"plane", "extrusion", "bent plane"}) {
        CAPTURE(surface);
        const std::string kind = surface;
        FixedStream fx;
        fx.add(10, 200, Le().refs({}).f64s(kPlaneXY));
        std::uint32_t sf = 10;
        if (kind == "extrusion") { fx.add(40, 154, Le().refs({10}).f64s({1, 2, 0, 1, -1, 0, a, b, -5, 1.5})); fx.add(41, 210, Le().refs({40}).f64s({0, 0, 1, -1, 1, 1, 0})); sf = 41; }
        if (kind == "bent plane") { 
            Le bent;
            bent.refs({10}).f64s({-1, 1, -2, 2}).u32(1).u32(1).u32(1).u32(1).f64s({3.14}).u32(1).u32(2).f64s({11, 3.14}).u32(1);
            bent.f64s({1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 2, 3}).u32(1).f64s({1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0}).f64s({-1, 1, -2, 2}).u32(1).u32(1).u32(1).u32(1);
            fx.add(41, 246, bent);
            sf = 41;
        }
        fx.add(12, 154, Le().refs({sf}).f64s({1, 2, 0, 1, -1, 0, a, b, -5, 1.5}));
        fx.add(13, 193, Le().refs({12}).u32(1).i16(0).f64s({-5, 1.5, 0}).u32(0));
        fx.add(14, 14, Le().refs({13}).u32(1).f64s({-4}).u32(1));
        fx.add(15, 14, Le().refs({13}).u32(1).f64s({1}).u32(1));
        fx.add(16, 510, Le().refs({}));
        fx.add(17, 510, Le().refs({}));
        fx.add(18, 511, Le().refs({13, 16, 17, 14, 15}).u8(0x21));
        fx.add(19, 521, Le().refs({12, 18, sf}).u32(1).i16(0).i16(0).i16(0).i16(1).i16(0).i16(0).i16(0));
        fx.add(20, 512, Le().refs({sf, 19}).i16(1));
        fx.add(21, 520, Le().refs({20}).u32(1).i16(0).i16(1).i16(0));
        fx.add(22, 513, Le().refs({21}));
        const auto s = fx.bytes("CGM-CXR5/test");
        const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(s.data(), s.size())));
        CHECK(ir.skipped.empty());
        REQUIRE(ir.coedges.size() == 1);
        if (kind == "extrusion") CHECK(ir.surfaces[ir.faces[0].surface].kind == cgm::SurfExtrusion);
        if (kind == "bent plane") {
            const auto& sb = ir.surfaces[ir.faces[0].surface];
            REQUIRE(sb.kind == cgm::SurfBent);
            REQUIRE(sb.p.size() == 26);
            CHECK(ir.surfaces[std::size_t(sb.p[0])].kind == cgm::SurfPlane);
            CHECK((std::vector<double>(sb.p.begin() + 10, sb.p.begin() + 13) == std::vector<double>{1, 2, 3}));
            CHECK(sb.p[25] == 11);
        }
        const auto& pc = ir.pcurves[ir.coedges[0].pcurve];
        REQUIRE(pc.kind == cgm::PcHyperbola);
        REQUIRE(pc.p.size() == 8);
        CHECK((pc.p == std::vector<double>{1, 2, 0, 1, -1, 0, a, b}));
        CHECK(ir.coedges[0].t0 == -4);
        CHECK(ir.coedges[0].t1 == 1);
    }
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
    CAPTURE(pt.part);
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
    kind_part({"cgm.part.12", 18, 18, 4}, true, cgm::SurfExtrusionCurve, [](const cgm::Ir& ir, std::size_t i) {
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
    std::size_t parts = 0, circles = 0, turns = 0;
    for (const char* key : {"cgm.part.1", "cgm.part.2", "cgm.part.3", "cgm.part.4", "cgm.part.5", "cgm.part.6", "cgm.part.7", "cgm.part.8", "cgm.part.9", "cgm.part.10",
                            "cgm.part.11", "cgm.part.12", "cgm.part.13", "cgm.part.14", "cgm.part.15", "cgm.part.16", "cgm.part.17", "cgm.part.18", "cgm.part.19", "cgm.part.20", "cgm.part.21", "cgm.part.22", "cgm.part.23", "cgm.part.24"}) {
        if (!testsupport::manifest().count(key)) continue;
        std::vector<std::uint8_t> keep;
        const auto st = stream(key, keep);
        const cgm::Ir ir = cgm::decode(st);
        ++parts;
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
    if (parts == 0) return;  // no corpus parts listed (e.g. CI without samples)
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
