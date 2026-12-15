// brep::Model binary form (encode / decode_binary) and decode_brep: byte-built grammar cases, round trips,
// every truncation, every rejected structure; corpus parts through decode_brep (SKIP when the manifest has none).
#include <cmath>
#include <cstring>

#include "cadcore/brep.hpp"
#include "cadcore/encode.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_model.hpp"
#include "harness.hpp"
#include "support/cgm_ir.hpp"
#include "support/fixtures.hpp"
#include "testgen/testgen.hpp"

using namespace cadcore;
namespace cgm = cadcore::formats::catia::cgm;

namespace {

bool same_bits(double a, double b) { return std::memcmp(&a, &b, 8) == 0; }

// Every field the binary form holds (warnings, unit_to_mm and Body::node are not in it).
std::string differs(const brep::Model& a, const brep::Model& b) {
    if (a.surfaces.size() != b.surfaces.size()) return "surfaces";
    for (std::size_t i = 0; i < a.surfaces.size(); ++i) {
        const auto &x = a.surfaces[i], &y = b.surfaces[i];
        if (x.kind != y.kind || x.id != y.id || x.p.size() != y.p.size()) return "surface " + std::to_string(i);
        for (std::size_t k = 0; k < x.p.size(); ++k) if (!same_bits(x.p[k], y.p[k])) return "surface " + std::to_string(i) + " parameter " + std::to_string(k);
    }
    if (a.pcurves.size() != b.pcurves.size()) return "pcurves";
    for (std::size_t i = 0; i < a.pcurves.size(); ++i) {
        const auto &x = a.pcurves[i], &y = b.pcurves[i];
        if (x.kind != y.kind || x.surface != y.surface || x.id != y.id || x.p.size() != y.p.size()) return "pcurve " + std::to_string(i);
        for (std::size_t k = 0; k < x.p.size(); ++k) if (!same_bits(x.p[k], y.p[k])) return "pcurve " + std::to_string(i) + " parameter " + std::to_string(k);
    }
    if (a.vertices.size() != b.vertices.size()) return "vertex count";
    if (a.edges.size() != b.edges.size()) return "edges";
    for (std::size_t i = 0; i < a.edges.size(); ++i)
        if (a.edges[i].v0 != b.edges[i].v0 || a.edges[i].v1 != b.edges[i].v1 || a.edges[i].id != b.edges[i].id || a.edges[i].tol != b.edges[i].tol) return "edge " + std::to_string(i);
    if (a.coedges.size() != b.coedges.size()) return "coedges";
    for (std::size_t i = 0; i < a.coedges.size(); ++i) {
        const auto &x = a.coedges[i], &y = b.coedges[i];
        if (x.pcurve != y.pcurve || x.edge != y.edge || x.sense != y.sense || !same_bits(x.t0, y.t0) || !same_bits(x.t1, y.t1)) return "coedge " + std::to_string(i);
    }
    if (a.loops.size() != b.loops.size()) return "loops";
    for (std::size_t i = 0; i < a.loops.size(); ++i) if (a.loops[i].first != b.loops[i].first || a.loops[i].count != b.loops[i].count) return "loop " + std::to_string(i);
    if (a.faces.size() != b.faces.size()) return "faces";
    for (std::size_t i = 0; i < a.faces.size(); ++i) {
        const auto &x = a.faces[i], &y = b.faces[i];
        if (x.surface != y.surface || x.sense != y.sense || x.first_loop != y.first_loop || x.loops != y.loops || x.id != y.id) return "face " + std::to_string(i);
    }
    if (a.shells.size() != b.shells.size()) return "shells";
    for (std::size_t i = 0; i < a.shells.size(); ++i)
        if (a.shells[i].id != b.shells[i].id || a.shells[i].solid != b.shells[i].solid || a.shells[i].faces != b.shells[i].faces || a.shells[i].senses != b.shells[i].senses) return "shell " + std::to_string(i);
    if (a.bodies.size() != b.bodies.size()) return "bodies";
    for (std::size_t i = 0; i < a.bodies.size(); ++i)
        if (a.bodies[i].id != b.bodies[i].id || a.bodies[i].flags != b.bodies[i].flags || a.bodies[i].shells != b.bodies[i].shells) return "body " + std::to_string(i);
    if (a.skipped.size() != b.skipped.size()) return "skipped";
    for (std::size_t i = 0; i < a.skipped.size(); ++i)
        if (a.skipped[i].id != b.skipped[i].id || a.skipped[i].type != b.skipped[i].type || a.skipped[i].why != b.skipped[i].why) return "skipped " + std::to_string(i);
    return "";
}

ByteView view(const std::vector<std::uint8_t>& v) { return ByteView(v.data(), v.size()); }

// A model that uses every table: two bodies sharing a shell, a sheet, skipped records, odd bit patterns in parameters.
brep::Model busy_model() {
    brep::Model m = testsupport::synthetic_cube_ir();
    m.surfaces[0].p.push_back(-0.0);
    m.surfaces[1].p.push_back(std::numeric_limits<double>::infinity());
    m.surfaces[2].p.push_back(std::nan("0x123"));
    m.skipped.push_back({7, 512, "unsupported: class 152 record 7"});
    m.skipped.push_back({8, 520, ""});
    brep::Shell sheet;
    sheet.id = 99;
    sheet.solid = false;
    sheet.faces = {0, 1};
    sheet.senses = {1, -1};
    m.shells.push_back(sheet);
    brep::Body b2;
    b2.id = 12;
    b2.flags = 0x80000003u;
    b2.shells = {0, std::uint32_t(m.shells.size() - 1)};
    m.bodies.push_back(b2);
    return m;
}

}  // namespace

TEST_CASE("brep binary: the cube encodes as the CGM IR does and reads back unchanged") {
    const brep::Model cube = testsupport::synthetic_cube_ir();
    const auto bytes = brep::encode(cube);
    CHECK(bytes == cgm::serialize(cube));
    CHECK(std::memcmp(bytes.data(), "CGMIR\0\0\2", 8) == 0);
    const brep::Model back = brep::decode_binary(view(bytes));
    CHECK(differs(cube, back).empty());
    CHECK(back.version == 2);
    CHECK(brep::encode(back) == bytes);
}

TEST_CASE("brep binary: every table, odd float bits, empty and shared records round trip") {
    const brep::Model m = busy_model();
    const auto bytes = brep::encode(m);
    const brep::Model back = brep::decode_binary(view(bytes));
    CHECK(differs(m, back).empty());
    CHECK(brep::encode(back) == bytes);
    // the empty model is a valid file of 48 bytes
    const brep::Model empty;
    const auto e = brep::encode(empty);
    CHECK(e.size() == 8 + 40);
    CHECK(differs(empty, brep::decode_binary(view(e))).empty());
}

TEST_CASE("brep binary: the TOLS section lists the edges with a tolerance, increasing, and nothing may follow it") {
    brep::Model m = testsupport::synthetic_cube_ir();
    const auto plain = brep::encode(m);
    m.edges[3].tol = 0.25;
    m.edges[7].tol = 1e-6;
    const auto bytes = brep::encode(m);
    REQUIRE(bytes.size() == plain.size() + 4 + 4 + 2 * 12);
    CHECK(std::memcmp(bytes.data() + plain.size(), "TOLS", 4) == 0);
    CHECK(std::equal(plain.begin(), plain.end(), bytes.begin()));
    const brep::Model back = brep::decode_binary(view(bytes));
    CHECK(differs(m, back).empty());
    CHECK(back.edges[3].tol == 0.25);
    CHECK(back.edges[0].tol == 0);
    CHECK(brep::encode(back) == bytes);
    CHECK(testsupport::validate_serialized_ir(bytes, m).empty());
    auto malformed = [&](std::vector<std::uint8_t> b) {
        try { brep::decode_binary(view(b)); return false; } catch (const DecodeError& e) { return e.code() == ErrorCode::Malformed; }
    };
    auto swapped = bytes;  // edges 7, 3: not increasing
    for (int k = 0; k < 4; ++k) std::swap(swapped[plain.size() + 8 + k], swapped[plain.size() + 20 + k]);
    CHECK(malformed(swapped));
    auto extra = bytes;
    extra.push_back(0);
    CHECK(malformed(extra));
    auto negative = bytes;
    negative.back() |= 0x80;  // the sign of the last tolerance
    CHECK(malformed(negative));
    auto outside = bytes;
    outside[plain.size() + 8] = 99;
    CHECK(malformed(outside));
    m.edges[0].tol = -1;
    try { brep::encode(m); CHECK(false); } catch (const EncodeError&) {}
}

TEST_CASE("brep binary: every proper prefix of a file is rejected, none crashes") {
    const auto bytes = brep::encode(busy_model());
    for (std::size_t n = 0; n < bytes.size(); ++n) {
        bool threw = false;
        try { brep::decode_binary(ByteView(bytes.data(), n)); } catch (const DecodeError&) { threw = true; }
        CHECK(threw);
    }
}

TEST_CASE("brep binary: version and magic") {
    auto bytes = brep::encode(brep::Model{});
    auto v3 = bytes;
    v3[7] = 3;
    try { brep::decode_binary(view(v3)); CHECK(false); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::Unsupported); CHECK(e.message().find("v3") != std::string::npos); }
    auto v9 = bytes;
    v9[7] = 9;
    try { brep::decode_binary(view(v9)); CHECK(false); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::Unsupported); }
    auto junk = bytes;
    junk[0] = 'X';
    try { brep::decode_binary(view(junk)); CHECK(false); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::UnknownFormat); }
    try { brep::decode_binary(ByteView(bytes.data(), 3)); CHECK(false); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::UnknownFormat); }
}

TEST_CASE("brep binary: counts larger than the bytes, bytes after the end, bad indices and senses are Malformed") {
    const brep::Model cube = testsupport::synthetic_cube_ir();
    const auto good = brep::encode(cube);
    auto expect_malformed = [&](std::vector<std::uint8_t> b, const char* what) {
        try { brep::decode_binary(view(b)); CHECK(!what); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::Malformed); }
    };
    // every header count set to 0xffffffff in turn: rejected before any allocation (vertices have no bytes: bounded separately)
    for (int i = 0; i < 10; ++i) {
        auto b = good;
        for (int k = 0; k < 4; ++k) b[8 + 4 * i + k] = 0xff;
        expect_malformed(b, "huge count");
    }
    auto extra = good;
    extra.push_back(0);
    expect_malformed(extra, "trailing byte");
    // locate records by their documented offsets
    std::size_t at = 8 + 40;
    for (const auto& s : cube.surfaces) at += 12 + 8 * s.p.size();
    for (const auto& c : cube.pcurves) at += 16 + 8 * c.p.size();
    const std::size_t edges_at = at, coedges_at = edges_at + 12 * cube.edges.size();
    auto bad_vertex = good;
    bad_vertex[edges_at] = 0xff;
    bad_vertex[edges_at + 1] = 0xff;
    expect_malformed(bad_vertex, "edge vertex out of range");
    auto bad_sense = good;
    bad_sense[coedges_at + 8] = 2;
    expect_malformed(bad_sense, "coedge sense 2");
    auto reserved = good;
    reserved[coedges_at + 12] = 1;
    expect_malformed(reserved, "reserved field");
    auto bad_edge = good;
    bad_edge[coedges_at + 4] = 0xff;
    bad_edge[coedges_at + 5] = 0xff;
    expect_malformed(bad_edge, "coedge edge index");
}

TEST_CASE("brep encode: models the v2 form cannot hold are refused, not written wrong") {
    auto expect = [](const brep::Model& m, EncodeErrorCode code) {
        try { brep::encode(m); CHECK(false); } catch (const EncodeError& e) { CHECK(e.code() == code); }
    };
    brep::Model v3 = testsupport::synthetic_cube_ir();
    v3.version = 3;
    expect(v3, EncodeErrorCode::Unsupported);
    brep::Model with_curve = testsupport::synthetic_cube_ir();
    with_curve.curves.push_back({1, 0, {0, 0, 0, 1, 0, 0}});
    expect(with_curve, EncodeErrorCode::Unsupported);
    brep::Model edge_curve = testsupport::synthetic_cube_ir();
    edge_curve.edges[0].curve = 0;
    expect(edge_curve, EncodeErrorCode::Unsupported);
    brep::Model no_pcurve = testsupport::synthetic_cube_ir();
    no_pcurve.coedges[0].pcurve = brep::kNone;
    expect(no_pcurve, EncodeErrorCode::Unsupported);
    brep::Model out_of_range = testsupport::synthetic_cube_ir();
    out_of_range.edges[0].v1 = std::uint32_t(out_of_range.vertices.size());
    expect(out_of_range, EncodeErrorCode::InvalidScene);
    brep::Model bad_sense = testsupport::synthetic_cube_ir();
    bad_sense.coedges[0].sense = 0;
    expect(bad_sense, EncodeErrorCode::InvalidScene);
    brep::Model ragged = testsupport::synthetic_cube_ir();
    ragged.shells[0].senses.pop_back();
    expect(ragged, EncodeErrorCode::InvalidScene);
}

TEST_CASE("decode_brep: file kinds") {
    // a .cgmir file reads through decode_binary
    const brep::Model cube = testsupport::synthetic_cube_ir();
    const auto bytes = brep::encode(cube);
    CHECK(differs(cube, brep::decode_brep(view(bytes), "cube.cgmir")).empty());
    // formats with no exact-geometry decoder say so
    try { brep::decode_brep(view(bytes), "part.igs"); CHECK(false); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::Unsupported); }
    // not a store
    const std::vector<std::uint8_t> junk(64, 0x5a);
    try { brep::decode_brep(view(junk), "part.CATPart"); CHECK(false); } catch (const DecodeError& e) { CHECK(e.code() == ErrorCode::UnknownFormat); }
    // a generated part: a store with a stored tessellation and no CGMGeom stream: an empty model that says why
    const auto models = testgen::canonical_models();
    REQUIRE(!models.empty());
    const auto files = testgen::write_catpart(models[0], {});
    REQUIRE(!files.empty());
    const brep::Model m = brep::decode_brep(view(files[0].second), "cube.CATPart");
    CHECK(m.faces.empty());
    REQUIRE(m.warnings.size() == 1);
    CHECK(m.warnings[0].why.find("no exact B-rep") == 0);
}

TEST_CASE("decode_brep: corpus parts equal the CGM decoder and round trip through the binary form") {
    std::size_t parts = 0, faces = 0;
    for (const char* key : {"cgm.part.1", "cgm.part.2", "cgm.part.3", "cgm.part.4", "cgm.part.5", "cgm.part.6", "cgm.part.7", "cgm.part.8"}) {
        if (!testsupport::manifest().count(key)) continue;
        const auto path = testsupport::local(key);
        const auto file = testsupport::read_file(path);
        const brep::Model m = brep::decode_brep(view(file), path.filename().string());
        const auto st = cgm::find_stream(view(file));
        REQUIRE(st.has_value());
        const cgm::Ir direct = cgm::decode(cgm::frame(ByteView(st->data(), st->size())), cgm::see_body_lists(view(file)));
        CHECK(differs(direct, m).empty());
        const auto bytes = brep::encode(m);
        const brep::Model back = brep::decode_binary(view(bytes));
        CHECK(differs(m, back).empty());
        CHECK(brep::encode(back) == bytes);
        ++parts;
        faces += m.faces.size();
    }
    if (parts == 0) return;  // no corpus parts listed (e.g. CI without samples): nothing to compare
    CHECK(faces > 0);
}
