// CATPart encoder, CGM layer: IR -> CGM records -> CGMGeom stream -> cgm::frame -> cgm::decode must give the same B-rep
// (same surfaces, p-curves, coedge parameters, senses and topology), and the stream must keep the V5R19 framing.
#include <cmath>
#include <map>

#include "cadcore/encode.hpp"
#include "encode/catpart/cgm_from_ir.hpp"
#include "encode/catpart/cgm_writer.hpp"
#include "encode/catpart/ir_compare.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_model.hpp"
#include "harness.hpp"
#include "support/cgm_ir.hpp"

namespace cgm = cadcore::formats::catia::cgm;
namespace cp = cadcore::enc::catpart;
using cadcore::ByteView;
using Ir = cgm::Ir;

namespace {

template <class F> bool throws(F f) {
    try { f(); } catch (const cadcore::EncodeError&) { return true; }
    return false;
}

constexpr double kPi = 3.14159265358979323846;

Ir round_trip(const Ir& ir, std::vector<std::uint8_t>* stream = nullptr) {
    const cp::CgmModel m = cp::cgm_records(ir);
    const auto bytes = cp::write_stream(m.records);
    if (stream) *stream = bytes;
    const cgm::Stream s = cgm::frame(ByteView(bytes.data(), bytes.size()));
    return cgm::decode(s);
}

// A closed cylinder (r = 2, height 3) with its seam: the side (u arc length), two planar caps with circle p-curves.
Ir capped_cylinder() {
    Ir ir;
    const double r = 2, h = 3, L = 2 * kPi * r;
    ir.vertices.resize(2);  // 0: (r, 0, 0), 1: (r, 0, h)
    ir.surfaces.push_back({cgm::SurfCylinder, 1, {0, 0, 0, 1, 0, 0, 0, 1, 0, r, r}});
    ir.surfaces.push_back({cgm::SurfPlane, 2, {0, 0, 0, 0, 1, 0, 1, 0, 0}});  // bottom, normal -z
    ir.surfaces.push_back({cgm::SurfPlane, 3, {0, 0, h, 1, 0, 0, 0, 1, 0}});  // top, normal +z
    ir.edges = {{0, 0, 10, cadcore::brep::kNone, 0, 0, 1, 1e-7}, {0, 1, 11}, {1, 1, 12}};  // bottom circle, seam, top circle
    ir.pcurves = {
        {cgm::PcLine, 0, 20, {0, 0, 1, 0}},       // side: bottom, u = t
        {cgm::PcLine, 0, 21, {L, 0, 0, 1}},       // side: seam at u = L, v = t
        {cgm::PcLine, 0, 22, {0, h, 1, 0}},       // side: top
        {cgm::PcLine, 0, 23, {0, 0, 0, 1}},       // side: seam at u = 0
        {cgm::PcCircle, 1, 24, {0, 0, r, 1}},     // bottom cap (its u = y, v = x)
        {cgm::PcCircle, 2, 25, {0, 0, r, 1}},     // top cap
    };
    // side loop: bottom (+), seam at L up (+), top back (-), seam at 0 down (-); a = t / (r s): t = arc length on the caps
    ir.coedges = {{0, 0, 1, 0, L}, {1, 1, 1, 0, h}, {2, 2, -1, 0, L}, {3, 1, -1, 0, h},
                  {4, 0, -1, 0, L}, {5, 2, 1, 0, L}};
    ir.loops = {{0, 4}, {4, 1}, {5, 1}};
    ir.faces = {{0, 1, 0, 1, 30}, {1, 1, 1, 1, 31}, {2, 1, 2, 1, 32}};
    ir.shells.push_back({40, true, {0, 1, 2}, {1, 1, 1}});
    ir.bodies.push_back({50, 0, {0}});
    return ir;
}

// One sheet face per remaining kind: a NURBS patch bounded by a Hermite and B-spline p-curves and two lines, on one
// body together with a sphere, a cone and a torus face bounded by lines.
Ir free_forms() {
    Ir ir;
    ir.vertices.resize(4);
    // bicubic rational patch on [0, 1]^2 (knots 0 0 0 0 1 1 1 1), poles in a slightly bent grid
    std::vector<double> nurbs = {3, 3, 4, 4, 1, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1, 1};
    for (int i = 0; i < 4; ++i)
        for (int j = 0; j < 4; ++j) { nurbs.push_back(i); nurbs.push_back(j); nurbs.push_back(0.1 * i * j); }
    for (int k = 0; k < 16; ++k) nurbs.push_back(1 + 0.05 * (k % 3));
    ir.surfaces.push_back({cgm::SurfNurbs, 1, nurbs});
    // v = 0 edge: quintic Hermite p-curve with 3 knots (P, D1, D2 per coordinate)
    const std::vector<double> herm = {3, 0, 0.5, 1,  0, 0.5, 1,  0, 0, 0,  1, 1, 1,  0, 0, 0,  1, 0, 0, 0, 0, 0, 0};
    // u = 1 edge: cubic B-spline (u, v) = (1, t), knots 0 0 0 0 0.5 1 1 1 1 (5 poles)
    const std::vector<double> bspl = {3, 9, 0, 0, 0, 0, 0.5, 1, 1, 1, 1, 5, 0, 1, 0, 1, 0.25, 1, 0.5, 1, 0.75, 1, 1};
    ir.pcurves = {
        {cgm::PcHermite, 0, 10, herm},
        {cgm::PcBSpline, 0, 11, bspl},
        {cgm::PcLine, 0, 12, {0, 1, 1, 0}},
        {cgm::PcLine, 0, 13, {0, 0, 0, 1}},
    };
    ir.edges = {{0, 1, 20}, {1, 2, 21}, {3, 2, 22}, {0, 3, 23}};
    ir.coedges = {{0, 0, 1, 0, 1}, {1, 1, 1, 0, 1}, {2, 2, -1, 0, 1}, {3, 3, -1, 0, 1}};
    ir.loops = {{0, 4}};
    ir.faces = {{0, 1, 0, 1, 30}};
    // sphere, cone and torus sheets, each one face bounded by four lines
    const std::vector<std::vector<double>> others = {
        {0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 2, 2},                        // sphere r = 2, k = 2
        {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0.3, 1.5, 1.5},            // cone half-angle 0.3, r0 1.5, su 1.5
        {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 5, 1},                     // torus R 5 r 1
    };
    const std::uint32_t kinds[3] = {cgm::SurfSphere, cgm::SurfCone, cgm::SurfTorus};
    for (int s = 0; s < 3; ++s) {
        const auto si = std::uint32_t(ir.surfaces.size()), v = std::uint32_t(ir.vertices.size()), e = std::uint32_t(ir.edges.size());
        const auto pc = std::uint32_t(ir.pcurves.size()), c = std::uint32_t(ir.coedges.size());
        ir.surfaces.push_back({kinds[s], std::uint32_t(2 + s), others[std::size_t(s)]});
        ir.vertices.resize(v + 4);
        ir.pcurves.push_back({cgm::PcLine, si, 40, {0.1, 0.1, 1, 0}});
        ir.pcurves.push_back({cgm::PcLine, si, 41, {1.1, 0.1, 0, 1}});
        ir.pcurves.push_back({cgm::PcLine, si, 42, {0.1, 1.1, 1, 0}});
        ir.pcurves.push_back({cgm::PcLine, si, 43, {0.1, 0.1, 0, 1}});
        ir.edges.push_back({v, v + 1, 50});
        ir.edges.push_back({v + 1, v + 2, 51});
        ir.edges.push_back({v + 3, v + 2, 52});
        ir.edges.push_back({v, v + 3, 53});
        for (std::uint32_t k = 0; k < 4; ++k) ir.coedges.push_back({pc + k, e + k, k < 2 ? 1 : -1, 0, 1});
        ir.loops.push_back({c, 4});
        ir.faces.push_back({si, 1, std::uint32_t(ir.loops.size() - 1), 1, std::uint32_t(31 + s)});
    }
    ir.shells.push_back({60, false, {0, 1, 2, 3}, {1, 1, -1, 1}});
    ir.bodies.push_back({70, 0, {0}});
    return ir;
}

}  // namespace

TEST_CASE("CATPart CGM: varint encoding matches the reader's (values, byte-presence tags)") {
    for (std::uint32_t v : {0u, 1u, 0x7fu, 0x80u, 0xffu, 0x100u, 0x119u, 0x8400u, 0x028400u, 0x12345678u, 0xffffffffu}) {
        cp::Payload p;
        p.varint(v);
        std::size_t k = 0;
        CAPTURE(v);
        CHECK(cgm::varint(ByteView(p.b.data(), p.b.size()), k) == v);
        CHECK(k == p.b.size());
    }
    cp::Payload p;
    p.varint(0x028400);
    CHECK((p.b == std::vector<std::uint8_t>{0x30, 0x84, 0x02}));  // the example of cgm.hpp
}

TEST_CASE("CATPart CGM: the synthetic cube round-trips through the stream and the decoder") {
    const Ir ir = testsupport::synthetic_cube_ir();
    std::vector<std::uint8_t> bytes;
    Ir back = round_trip(ir, &bytes);
    CHECK(cp::compare(ir, back) == "");
    back.pcurves[back.coedges[5].pcurve].p[1] += 1e-9;  // the comparison sees a changed value
    CHECK(cp::compare(ir, back) != "");
    const cgm::Stream s = cgm::frame(ByteView(bytes.data(), bytes.size()));
    CHECK(s.dialect == cgm::Dialect::Varint);
    CHECK(s.version == "  V5R19-JMA:112007");
    CHECK(s.level == 81u);
    CHECK(s.end + 4 <= bytes.size());
    CHECK(bytes[bytes.size() - 2] == 0x80);
    // deterministic
    CHECK(cp::write_stream(cp::cgm_records(ir).records) == bytes);
}

TEST_CASE("CATPart CGM: a capped cylinder (seam, circle p-curves, edge maps) round-trips") {
    const Ir ir = capped_cylinder();
    CHECK(cp::compare(ir, round_trip(ir)) == "");
}

TEST_CASE("CATPart CGM: NURBS, Hermite, B-spline, sphere, cone and torus round-trip") {
    const Ir ir = free_forms();
    CHECK(cp::compare(ir, round_trip(ir)) == "");
}

TEST_CASE("CATPart CGM: kinds without a writer and broken models are refused, not dropped") {
    Ir ir = testsupport::synthetic_cube_ir();
    ir.surfaces[0].kind = cgm::SurfAffine;  // no varint-dialect class
    ir.surfaces[0].p = {1, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0};
    CHECK(throws([&] { cp::cgm_records(ir); }));
    Ir bad = testsupport::synthetic_cube_ir();
    bad.coedges[0].pcurve = 999;
    CHECK(throws([&] { cp::cgm_records(bad); }));
    std::vector<cp::Record> dangling(1);
    dangling[0].id = 1;
    dangling[0].type = 512;
    dangling[0].refs = {2};
    CHECK(throws([&] { cp::write_stream(dangling); }));
}
