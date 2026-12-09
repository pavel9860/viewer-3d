// Encoders: API, loss reporting, and round trips decode(encode(S)) == S on generated scenes.
//
// "Exact" means compare::differences with zero tolerance: every float bit-identical, colours, names, groups
// and the node tree equal. The scenes are in the canonical form of the decoder of each format
// (STL: three own vertices per triangle; OBJ: vertices in order of first use), so that equality is
// the right statement; other scenes are compared with expand_vertices (corner values).
#include <algorithm>
#include <cmath>
#include <cstring>
#include <limits>
#include <map>
#include <optional>
#include <set>

#include "cadcore/compare.hpp"
#include "codec/json.hpp"
#include "cadcore/decode.hpp"
#include "cadcore/encode.hpp"
#include "core/scene_compare.hpp"
#include "encode/round_trip.hpp"
#include "formats/catia/store.hpp"
#include "formats/catia/tessellation.hpp"
#include "formats/catia/tessellation_format.hpp"
#include "formats/dxf/groups.hpp"
#include "formats/zip.hpp"
#include "codec/xml.hpp"
#include "harness.hpp"

using namespace cadcore;

namespace {

constexpr Color kDefaultColorForTests{200, 200, 200, 255};

std::uint32_t lcg(std::uint32_t& s) {
    s = s * 1664525u + 1013904223u;
    return s >> 8;
}

float rnd(std::uint32_t& s) { return float(lcg(s) % 20001) / 100.0f - 100.0f; }

// n triangles with three own vertices each, floats including -0, denormals and large values.
Mesh soup(std::size_t n, std::uint32_t seed, const std::string& name) {
    Mesh m;
    m.name = name;
    std::uint32_t s = seed;
    const float special[] = {-0.0f, 1e-45f, 3.4e38f, 0.1f, 1.0f / 3.0f, -1e-30f};
    for (std::size_t i = 0; i < n * 9; ++i) m.positions.push_back(i < 6 ? special[i] : rnd(s));
    for (std::uint32_t i = 0; i < n * 3; ++i) m.indices.push_back(i);
    return m;
}

// A strip of k quads (2k triangles) with shared vertices numbered in order of first use.
Mesh strip(std::size_t k, std::uint32_t seed, const std::string& name) {
    Mesh m;
    m.name = name;
    std::uint32_t s = seed;
    for (std::size_t i = 0; i <= k; ++i)
        for (int side = 0; side < 2; ++side) m.positions.insert(m.positions.end(), {float(i), float(side), rnd(s) / 50.0f});
    for (std::uint32_t i = 0; i < k; ++i) {
        const std::uint32_t a = 2 * i;
        m.indices.insert(m.indices.end(), {a, a + 1, a + 2, a + 1, a + 3, a + 2});
    }
    return m;
}

Scene flat_scene(std::vector<Mesh> meshes, std::vector<Polyline> lines = {}) {
    Scene s;
    s.meshes = std::move(meshes);
    s.polylines = std::move(lines);
    s.make_flat_root();
    return s;
}

struct Round {
    Scene scene;
    EncodeResult encoded;
};

Round trip(const Scene& in, const std::string& id, const std::string& variant = "") {
    EncodeOptions opt;
    opt.variant = variant;
    opt.threads = 2;
    RoundTrip rt = round_trip(in, id, opt);
    return {std::move(rt.decoded), std::move(rt.encoded)};
}

std::string join(const std::vector<std::string>& v) {
    std::string s;
    for (const auto& x : v) s += x + "; ";
    return s;
}

bool has_loss(const EncodeResult& r, const std::string& feature) {
    for (const Loss& l : r.losses)
        if (l.feature == feature) return true;
    return false;
}

void check_exact(const Scene& a, const Scene& b, compare::CompareOptions o = exact_round_trip()) {
    std::vector<std::string> d;
    for (const compare::Difference& x : compare::differences(a, b, o)) d.push_back(compare::to_string(x));
    const std::string message = join(d);
    CAPTURE(message);
    CHECK(d.empty());
}

// Colours a decoder reads from 5-bit STL channels.
Color color555(std::uint32_t k) {
    auto ch = [](std::uint32_t v) { return std::uint8_t((v & 31) * 255 / 31); };
    return {ch(k), ch(k >> 5), ch(k >> 10), 255};
}

std::string text_of(const OutputFile& f) { return std::string(f.bytes.begin(), f.bytes.end()); }

}  // namespace

// --- API ----------------------------------------------------------------------------------------

TEST_CASE("encode: registry, lookup by id and extension, file names, errors") {
    CHECK(encoders().size() == 10);
    for (const char* id : {"stl", "obj", "ply", "off", "gltf", "3mf", "dxf", "drc", "cgr", "3dxml"}) {
        const Encoder* e = find_encoder(id);
        REQUIRE(e != nullptr);
        CHECK(e->info().id == id);
        CHECK(find_encoder_for_extension(id) == e);
    }
    CHECK(find_encoder_for_extension("PLY") == find_encoder("ply"));
    CHECK(find_encoder_for_extension("glb") == find_encoder("gltf"));
    CHECK(find_encoder("nope") == nullptr);
    const Scene s = flat_scene({soup(2, 1, "a")});
    CHECK(encode(s, "ply").files.front().path == "model.ply");
    CHECK(encode(s, "dir/part.obj").files.front().path == "part.obj");
    EncodeOptions named;
    named.base_name = "x";
    CHECK(encode(s, "part.stl", named).files.front().path == "x.stl");
    for (const Encoder* e : encoders())
        for (std::string_view v : e->info().variants) {
            EncodeOptions o;
            o.variant = std::string(v);
            CHECK_NOTHROW(e->encode(s, o));
        }
    try {
        encode(s, "part.xyz");
        CHECK(false);
    } catch (const EncodeError& e) {
        CHECK(e.code() == EncodeErrorCode::UnknownFormat);
    }
    try {
        EncodeOptions o;
        o.variant = "fancy";
        encode(s, "stl", o);
        CHECK(false);
    } catch (const EncodeError& e) {
        CHECK(e.code() == EncodeErrorCode::UnknownVariant);
    }
}

TEST_CASE("encode: invalid scenes are rejected with InvalidScene") {
    Scene bad = flat_scene({soup(1, 1, "a")});
    bad.meshes[0].indices[2] = 99;
    for (const Encoder* e : encoders()) {
        try {
            e->encode(bad, {});
            CHECK(false);
        } catch (const EncodeError& err) {
            CHECK(err.code() == EncodeErrorCode::InvalidScene);
        }
    }
}

// --- STL ----------------------------------------------------------------------------------------

TEST_CASE("encode stl: plain triangle soup round-trips exactly in both variants") {
    const Scene s = flat_scene({soup(40, 7, "part one")});
    for (const char* v : {"binary", "ascii"}) {
        CAPTURE(v);
        const Round r = trip(s, "stl", v);
        check_exact(s, r.scene);
        CHECK(r.encoded.losses.empty());
    }
}

TEST_CASE("encode stl: binary size law, header and facet normals") {
    const Scene s = flat_scene({soup(3, 9, "n")});
    const auto f = encode(s, "stl").files.front();
    CHECK(f.bytes.size() == 84 + 3 * 50);
    CHECK(std::memcmp(f.bytes.data(), "n", 1) == 0);
    // a mesh with normals stores the first corner's normal; without normals the facet normal is 0 0 0
    Mesh m;
    m.positions = {0, 0, 0, 1, 0, 0, 0, 1, 0};
    m.indices = {0, 1, 2};
    float nz = 7;
    std::memcpy(&nz, encode(flat_scene({m}), "stl").files.front().bytes.data() + 84 + 8, 4);
    CHECK(nz == 0.0f);
    m.normals = {0, 0, 1, 0, 0, 1, 0, 0, 1};
    std::memcpy(&nz, encode(flat_scene({m}), "stl").files.front().bytes.data() + 84 + 8, 4);
    CHECK(nz == 1.0f);
    // vertex normals that agree within each triangle come back as the triangle's normal: equal corner by corner
    const Scene sn = flat_scene({m});
    compare::CompareOptions corners = exact_round_trip();
    corners.expand_vertices = true;
    for (const char* variant : {"binary", "ascii"}) {
        const Scene back = trip(sn, "stl", variant).scene;
        CHECK(back.meshes.at(0).normals.empty());
        CHECK((back.meshes.at(0).triangle_normals == std::vector<float>{0, 0, 1}));
        check_exact(sn, back, corners);
    }
    // triangle normals are what STL stores: exact
    m.normals.clear();
    m.triangle_normals = {0.6f, 0, 0.8f};
    const Scene st = flat_scene({m});
    check_exact(st, trip(st, "stl").scene);
    check_exact(st, trip(st, "stl", "ascii").scene);
}

TEST_CASE("encode stl: object colour and per-facet colours round-trip exactly") {
    Mesh m = soup(12, 3, "c");
    m.color = {10, 20, 30, 40};
    Scene s = flat_scene({m});
    check_exact(s, trip(s, "stl").scene);

    // a facet colour is a face group (the decoder reads facet colours as groups)
    Mesh p = soup(12, 5, "facets");
    for (std::uint32_t t = 0; t < 12; ++t) p.groups.push_back({t, 1, color555(t * 977 + 3)});
    s = flat_scene({p});
    const Round r = trip(s, "stl");
    check_exact(s, r.scene);
    CHECK(r.encoded.losses.empty());

    p.color = {1, 2, 3, 4};  // object colour with facets of their own colour
    s = flat_scene({p});
    check_exact(s, trip(s, "stl").scene);
}

TEST_CASE("encode stl: a Materialise header whose name ends inside the colour is reproduced") {
    // decoded name stops at the NUL that is the green channel
    std::vector<std::uint8_t> f(84 + 50, 0);
    const char* head = "my part COLOR=";
    std::memcpy(f.data(), head, std::strlen(head));
    const std::uint8_t rgba[4] = {10, 0, 30, 255};
    std::memcpy(f.data() + std::strlen(head), rgba, 4);
    f[80] = 1;
    const float tri[9] = {0, 0, 0, 1, 0, 0, 0, 1, 0};
    std::memcpy(f.data() + 84 + 12, tri, 36);
    f[84 + 48] = 0x00;
    f[84 + 49] = 0x80;  // default colour for this facet
    const Scene a = decode(ByteView(f.data(), f.size()), "x.stl");
    CHECK((a.meshes[0].color == Color{10, 0, 30, 255}));
    const Round r = trip(a, "stl");
    check_exact(a, r.scene);
    CHECK(std::memcmp(r.encoded.files[0].bytes.data(), f.data(), 80) == 0);
}

TEST_CASE("encode stl: losses are reported, never silent") {
    Mesh m = soup(4, 2, "solid thing");
    m.color = {250, 3, 9, 100};
    for (std::size_t i = 0; i < m.positions.size(); ++i) m.normals.push_back(float(i) * 0.1f);  // differs between the corners
    m.groups = {{0, 2, {9, 9, 9, 100}}, {2, 2, {9, 9, 9, 100}}};  // one colour in two groups: the boundary is not stored
    m.kind = BodyKind::Solid;
    Polyline pl;
    pl.points = {0, 0, 0, 1, 1, 1};
    Mesh pts;
    pts.topology = Topology::Points;
    pts.positions = {1, 2, 3};
    Scene s = flat_scene({m, soup(2, 1, "second"), pts}, {pl});
    s.unit_to_mm = 25.4;
    s.nodes[0].properties.push_back({"a", "b"});
    const EncodeResult r = encode(s, "stl");
    for (const char* f : {"normals", "group-boundaries", "polylines", "point-clouds", "units", "body-kind", "mesh-names", "mesh-boundaries", "node-properties", "alpha", "color-precision"}) {
        CAPTURE(f);
        CHECK(has_loss(r, f));
    }
    const EncodeResult a = encode(s, "stl", {"ascii", "model"});
    CHECK(has_loss(a, "colors"));
    CHECK(!has_loss(a, "mesh-boundaries"));  // ASCII keeps one solid per mesh
}

TEST_CASE("encode stl: a name starting with solid does not make a binary file look ASCII") {
    const Scene s = flat_scene({soup(2, 1, "solid thing")});
    const Round r = trip(s, "stl");
    CHECK(r.scene.format == "stl-binary");
    CHECK(has_loss(r.encoded, "mesh-names"));
}

TEST_CASE("encode stl: ASCII keeps several solids") {
    const Scene s = flat_scene({soup(3, 1, "a"), soup(2, 2, "b c"), soup(1, 3, "")});
    const Round r = trip(s, "stl", "ascii");
    check_exact(s, r.scene);
    CHECK(r.encoded.losses.empty());
}

TEST_CASE("encode stl: instances are flattened with their transforms") {
    Scene s;
    s.meshes.push_back(strip(3, 4, "m"));
    s.meshes[0].color = {200, 200, 200, 255};
    Node root, a, b;
    root.name = "root";
    a.meshes = {0};
    b.meshes = {0};
    a.transform = {0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 5, 0, 0, 1};  // 90 degrees about z, moved
    b.transform = {2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0, 0, 0, 7, 1};
    root.children = {1, 2};
    s.nodes = {root, a, b};
    const Round r = trip(s, "stl");
    CHECK(has_loss(r.encoded, "node-tree"));
    CHECK(has_loss(r.encoded, "transforms"));
    const auto want = world_triangles(s), got = world_triangles(r.scene);
    CHECK(want.size() == 12);
    const MatchReport rep = match_triangles(want, got, 1e-5);
    CHECK(rep.identical());
}

// --- OBJ ----------------------------------------------------------------------------------------

TEST_CASE("encode obj: meshes, groups, colours, vertex colours, polylines round-trip exactly") {
    Mesh a = strip(4, 1, "first");
    a.groups = {{0, 2, {255, 0, 0, 255}}, {2, 2, {255, 0, 0, 255}}, {4, 4, {0, 255, 0, 128}}};
    Mesh b = strip(2, 2, "second object");
    b.color = {1, 2, 3, 255};
    Mesh c = strip(1, 3, "default");
    Polyline l1, l2;
    l1.points = {0, 0, 0, 1, 2, 3, -4, 5, 6};
    l2.points = {7, 7, 7, 8, 8, 8};
    const Scene s = flat_scene({a, b, c}, {l1, l2});
    const Round r = trip(s, "obj");
    check_exact(s, r.scene);
    CHECK(r.encoded.losses.empty());
    REQUIRE(r.encoded.files.size() == 2);
    CHECK(r.encoded.files[1].path == "model.mtl");
    CHECK(text_of(r.encoded.files[0]).find("mtllib model.mtl") != std::string::npos);

    Mesh vc = strip(2, 5, "colored");
    for (std::size_t i = 0; i < vc.vertex_count(); ++i) vc.colors.insert(vc.colors.end(), {std::uint8_t(i * 40), std::uint8_t(255 - i), 7, 255});
    const Scene s2 = flat_scene({vc});
    check_exact(s2, trip(s2, "obj").scene);
}

TEST_CASE("encode obj: no colours, no material file") {
    const Scene s = flat_scene({strip(3, 1, "plain")});
    const Round r = trip(s, "obj");
    CHECK(r.encoded.files.size() == 1);
    check_exact(s, r.scene);
}

TEST_CASE("encode obj: point clouds, normals text, losses") {
    Mesh p;
    p.name = "points";
    p.topology = Topology::Points;
    p.positions = {1, 2, 3, 4, 5, 6, 7, 8, 9.5f};
    p.colors = {1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255};
    const Scene s = flat_scene({p});
    check_exact(s, trip(s, "obj").scene);

    Mesh n = strip(1, 1, "n");
    n.normals.assign(n.positions.size(), 0.0f);
    for (std::size_t i = 2; i < n.normals.size(); i += 3) n.normals[i] = 1.0f;
    const Round r = trip(flat_scene({n}), "obj");
    const std::string text = text_of(r.encoded.files[0]);
    CHECK(text.find("vn 0 0 1") != std::string::npos);
    CHECK(text.find("f 1//1 2//2 3//3") != std::string::npos);
    check_exact(flat_scene({n}), r.scene);

    Mesh a = strip(1, 1, "a");
    a.colors.assign(a.vertex_count() * 4, 255);
    a.colors[3] = 10;
    Mesh b = strip(1, 2, "b");
    Polyline pl;
    pl.points = {0, 0, 0, 1, 1, 1};
    pl.color = {5, 5, 5, 255};
    const EncodeResult e = encode(flat_scene({a, b}, {pl}), "obj");
    CHECK(has_loss(e, "alpha"));
    CHECK(!has_loss(e, "vertex-colors"));
    // meshes with and without vertex colours, and points next to triangles, read back as written
    Mesh pts2;
    pts2.name = "cloud";
    pts2.topology = Topology::Points;
    pts2.positions = {1, 2, 3, 4, 5, 6};
    Mesh colored = strip(1, 3, "colored");
    for (std::size_t i = 0; i < colored.vertex_count(); ++i) colored.colors.insert(colored.colors.end(), {std::uint8_t(i), 9, 9, 255});
    const Scene mixed = flat_scene({colored, strip(1, 4, "plain"), pts2});
    check_exact(mixed, trip(mixed, "obj").scene);
    // polyline colours are materials of the l statements
    Polyline red = pl, none = pl;
    red.color = {200, 0, 0, 255};
    none.color = {0, 0, 0, 255};  // the colour of a polyline no usemtl applies to
    Polyline faint = pl;
    faint.color = {1, 2, 3, 100};
    const Scene lines = flat_scene({strip(1, 5, "tri")}, {none, red, red, faint, none});
    const Round rl = trip(lines, "obj");
    check_exact(lines, rl.scene);
    CHECK(!has_loss(rl.encoded, "line-color"));
}

// --- PLY ----------------------------------------------------------------------------------------

TEST_CASE("encode ply: every variant round-trips a coloured mesh with polylines exactly") {
    Mesh m = strip(5, 11, "");
    m.normals.assign(m.positions.size(), 0.25f);
    for (std::size_t i = 0; i < m.vertex_count(); ++i) m.colors.insert(m.colors.end(), {std::uint8_t(i), std::uint8_t(i * 3), 9, std::uint8_t(250 - i)});
    m.groups = {{0, 4, {9, 8, 7, 255}}, {4, 6, {1, 2, 3, 200}}};
    Polyline a, b;
    a.points = {m.positions[0], m.positions[1], m.positions[2], m.positions[6], m.positions[7], m.positions[8]};  // two mesh vertices
    a.color = {9, 8, 7, 255};
    b.points = {m.positions[3], m.positions[4], m.positions[5], m.positions[9], m.positions[10], m.positions[11]};
    const Scene s = flat_scene({m}, {a, b});
    for (const char* v : {"ascii", "binary-le", "binary-be"}) {
        CAPTURE(v);
        const Round r = trip(s, "ply", v);
        check_exact(s, r.scene);
        CHECK(r.encoded.losses.empty());
    }
    const auto le = encode(s, "ply", {"binary-le", "m"}).files[0].bytes, be = encode(s, "ply", {"binary-be", "m"}).files[0].bytes;
    CHECK(le.size() == be.size() + 3);  // "little" vs "big" in the format line
    CHECK(le != be);
}

TEST_CASE("encode ply: object colour, point clouds, merged meshes") {
    Mesh m = strip(2, 3, "");
    m.color = {9, 99, 199, 255};
    Scene s = flat_scene({m});
    for (const char* v : {"ascii", "binary-le", "binary-be"}) check_exact(s, trip(s, "ply", v).scene);

    Mesh p;
    p.topology = Topology::Points;
    p.positions = {1, 2, 3, 4, 5, 6};
    s = flat_scene({p});
    for (const char* v : {"ascii", "binary-le"}) check_exact(s, trip(s, "ply", v).scene);

    s = flat_scene({strip(1, 1, "a"), strip(1, 2, "b")});
    const Round r = trip(s, "ply");
    CHECK(has_loss(r.encoded, "mesh-boundaries"));
    CHECK(has_loss(r.encoded, "mesh-names"));
    CHECK(r.scene.meshes.size() == 1);
    CHECK(r.scene.triangle_count() == 4);
    CHECK(r.scene.vertex_count() == 8);
}

TEST_CASE("encode ply: polylines that are not mesh vertices are appended and reported") {
    Polyline l;
    l.points = {50, 50, 50, 60, 60, 60, 70, 70, 70};
    const Scene s = flat_scene({strip(1, 1, "")}, {l});
    const Round r = trip(s, "ply");
    CHECK(has_loss(r.encoded, "polylines"));  // split into two edges
    CHECK(r.scene.polylines.size() == 2);
    CHECK(r.scene.meshes[0].vertex_count() == 4);  // the appended vertices only end edges: they belong to the polylines
    CHECK(r.scene.polylines[1].points == std::vector<float>({60, 60, 60, 70, 70, 70}));
}

// --- OFF ----------------------------------------------------------------------------------------

TEST_CASE("encode off: ascii and binary round-trip exactly") {
    Mesh m = strip(5, 21, "");
    m.color = {5, 6, 7, 255};
    const Scene s0 = flat_scene({m});
    check_exact(s0, trip(s0, "off", "ascii").scene);
    check_exact(s0, trip(s0, "off", "binary").scene);
    // one coloured run is the mesh colour, in both variants
    Mesh bm = strip(5, 21, "");
    bm.groups = {{0, std::uint32_t(bm.triangle_count()), {5, 6, 7, 255}}};
    Mesh expect = bm;
    expect.groups.clear();
    expect.color = {5, 6, 7, 255};
    for (const char* v : {"ascii", "binary"}) {
        const Round rb = trip(flat_scene({bm}), "off", v);
        check_exact(flat_scene({expect}), rb.scene);
        CHECK(rb.encoded.losses.empty());
    }
    Mesh g = strip(4, 22, "");
    g.groups = {{0, 3, {255, 0, 0, 255}}, {3, 5, {0, 0, 255, 77}}};
    for (const char* v : {"ascii", "binary"}) {
        const Scene s = flat_scene({g});
        check_exact(s, trip(s, "off", v).scene);
    }
    Mesh vc = strip(3, 23, "");
    for (std::size_t i = 0; i < vc.vertex_count(); ++i) vc.colors.insert(vc.colors.end(), {std::uint8_t(i * 20), 1, std::uint8_t(255 - i), std::uint8_t(100 + i)});
    const Scene s = flat_scene({vc});
    for (const char* v : {"ascii", "binary"}) check_exact(s, trip(s, "off", v).scene);
}

TEST_CASE("encode off: normals keyword and losses") {
    Mesh m = strip(1, 1, "n");
    m.normals.assign(m.positions.size(), 1.0f);
    Polyline pl;
    pl.points = {0, 0, 0, 1, 1, 1};
    const Round r = trip(flat_scene({m}, {pl}), "off");
    CHECK(text_of(r.encoded.files[0]).rfind("NOFF\n", 0) == 0);
    CHECK(has_loss(r.encoded, "polylines"));
    CHECK(r.scene.polylines.empty());
    CHECK(r.scene.triangle_count() == 2);
}

TEST_CASE("encode: triangle normals in formats that bind normals to vertices or corners") {
    // a strip shares vertices between triangles of different normals
    Mesh m = strip(3, 1, "flat");
    for (std::size_t t = 0; t < m.triangle_count(); ++t) m.triangle_normals.insert(m.triangle_normals.end(), {float(t), 0.5f, -1.0f});
    const Scene s = flat_scene({m});
    compare::CompareOptions corners = exact_round_trip();
    corners.expand_vertices = true;
    // OBJ: one vn per triangle, faces reference it
    const Round o = trip(s, "obj");
    const std::string obj = text_of(o.encoded.files[0]);
    std::size_t vn = 0;
    for (std::size_t at = obj.find("\nvn "); at != std::string::npos; at = obj.find("\nvn ", at + 1)) ++vn;
    CHECK(vn == m.triangle_count());
    CHECK(o.encoded.losses.empty());
    check_exact(s, o.scene, corners);
    // PLY, OFF: a vertex whose triangles disagree is split, one copy per normal; every corner keeps its normal
    for (const auto& [id, variant] : {std::pair<const char*, const char*>{"ply", "ascii"}, {"ply", "binary-le"}, {"off", "ascii"}, {"off", "binary"}}) {
        CAPTURE(id);
        CAPTURE(variant);
        const Round r = trip(s, id, variant);
        CHECK(!has_loss(r.encoded, "normals"));
        CHECK(r.scene.meshes.at(0).vertex_count() > m.vertex_count());
        CHECK(r.scene.meshes.at(0).vertex_count() <= m.indices.size());
        check_exact(compare::flatten(s), compare::flatten(r.scene), corners);
    }
    // an STL mesh (three own vertices per triangle) needs no split
    Mesh soup1 = soup(4, 2, "soup");
    soup1.triangle_normals.assign(soup1.triangle_count() * 3, 0.0f);
    for (std::size_t t = 0; t < soup1.triangle_count(); ++t) soup1.triangle_normals[t * 3 + 2] = float(t + 1);
    const Round r = trip(flat_scene({soup1}), "ply", "ascii");
    CHECK(r.scene.meshes.at(0).vertex_count() == soup1.vertex_count());
    check_exact(compare::flatten(flat_scene({soup1})), compare::flatten(r.scene), corners);
}

// --- threads ------------------------------------------------------------------------------------

TEST_CASE("encode: the bytes do not depend on the thread count") {
    Mesh m = strip(40000, 77, "big");  // 80000 triangles, 80002 vertices: split into several ranges
    for (std::size_t i = 0; i < m.vertex_count(); ++i) m.colors.insert(m.colors.end(), {std::uint8_t(i), std::uint8_t(i >> 8), 3, 255});
    m.groups = {{0, 30000, {1, 2, 3, 255}}, {30000, 50000, {9, 8, 7, 255}}};
    Polyline pl;
    pl.points = {1, 2, 3, 4, 5, 6, 7, 8, 9};
    const Scene s = flat_scene({m, strip(30000, 5, "second")}, {pl});
    for (const Encoder* e : encoders()) {
        std::vector<std::string_view> variants = e->info().variants;
        if (variants.empty()) variants.push_back("");
        for (std::string_view v : variants) {
            EncodeOptions one, many;
            one.variant = many.variant = std::string(v);
            one.threads = 1;
            many.threads = 3;
            const EncodeResult a = e->encode(s, one), b = e->encode(s, many);
            CAPTURE(e->info().id);
            CAPTURE(v);
            REQUIRE(a.files.size() == b.files.size());
            for (std::size_t i = 0; i < a.files.size(); ++i) CHECK(a.files[i].bytes == b.files[i].bytes);
        }
    }
}

// --- float text ---------------------------------------------------------------------------------

#include <charconv>
#include <limits>

#include "encode/common.hpp"

TEST_CASE("encode: float text is std::to_chars' shortest form and reads back to the same bits") {
    // Every float was checked once (all 2^32 bit patterns); here: edge cases, every power-of-two boundary (the
    // narrow lower interval), integers of 2^24..2^34 (where fixed and exact digits compete) and a strided sweep.
    auto same = [](std::uint32_t bits) {
        float v;
        std::memcpy(&v, &bits, 4);
        char a[32], b[32];
        const std::string mine(a, enc::put_float(a, v)), ref(b, std::to_chars(b, b + sizeof b, v).ptr);
        if (mine != ref) return false;
        if (std::isnan(v)) return true;
        float back = 0;
        std::from_chars(mine.data(), mine.data() + mine.size(), back);
        return std::memcmp(&v, &back, 4) == 0;
    };
    char buf[32];
    auto text = [&](float v) { return std::string(buf, enc::put_float(buf, v)); };
    CHECK(text(1.0f) == "1");
    CHECK(text(-2.5f) == "-2.5");
    CHECK(text(0.1f) == "0.1");
    CHECK(text(0.0f) == "0");
    CHECK(text(-0.0f) == "-0");
    CHECK(text(std::numeric_limits<float>::infinity()) == "inf");
    CHECK(text(-std::numeric_limits<float>::infinity()) == "-inf");
    CHECK(text(std::numeric_limits<float>::quiet_NaN()) == "nan");
    CHECK(text(std::numeric_limits<float>::denorm_min()) == "1e-45");
    CHECK(text(std::numeric_limits<float>::max()) == "3.4028235e+38");
    CHECK(text(33554448.0f) == "33554448");
    std::size_t bad = 0;
    for (std::uint32_t e = 0; e < 256; ++e)
        for (std::uint32_t f : {0u, 1u, 2u, 3u, 0x7FFFFEu, 0x7FFFFFu})
            for (std::uint32_t sign : {0u, 1u}) bad += !same(sign << 31 | e << 23 | f);
    for (std::uint32_t bits = 0x4B800000u; bits < 0x50800000u; bits += 61) bad += !same(bits);  // 2^24 .. 2^34
    for (std::uint64_t bits = 0; bits < (1ull << 32); bits += 4099) bad += !same(std::uint32_t(bits));
    // Repeats (put_float keeps the texts of recent floats): a pool of 256 values in random order, so that entries are
    // hit, replaced and hit again.
    std::uint32_t pool[256], st = 7;
    for (auto& b : pool) b = (st = st * 1664525u + 1013904223u);
    for (int i = 0; i < 100000; ++i) bad += !same(pool[(st = st * 1664525u + 1013904223u) >> 8 & 255]);
    CHECK(bad == 0);
}

// --- mirrored instances --------------------------------------------------------------------------

#include "cadcore/stats.hpp"

TEST_CASE("encode: a mirrored instance keeps its outward side (winding reversed), like glTF and compare.hpp") {
    Mesh m;  // tetrahedron, outward winding, volume 1/6
    m.positions = {0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1};
    m.indices = {0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3};
    Scene s;
    s.meshes.push_back(m);
    Node root, mirror;
    mirror.meshes = {0};
    mirror.transform = {-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 5, 0, 0, 1};  // x -> 5 - x
    root.children = {1};
    s.nodes = {root, mirror};
    CHECK(mirrors(mirror.transform));
    CHECK(!mirrors(kIdentity));
    CHECK(std::fabs(measure(s).signed_volume - 1.0 / 6.0) < 1e-12);  // still outward
    const auto tris = world_triangles(s);
    REQUIRE(tris.size() == 4);
    // first triangle (0,2,1) mirrored: corners 0, 1, 2 after the reversal: (5,0,0) (4,0,0) (5,1,0)
    CHECK(tris[0][0] == 5 && tris[0][3] == 4 && tris[0][6] == 5 && tris[0][7] == 1);
    for (const char* id : {"stl", "obj", "ply", "off", "gltf", "3mf", "dxf"}) {
        const Round r = trip(s, id);
        CAPTURE(id);
        CHECK(std::fabs(measure(r.scene).signed_volume - 1.0 / 6.0) < 1e-6);
        CHECK(match_triangles(tris, world_triangles(r.scene), 1e-6).identical());
    }
}

// --- glTF / GLB -----------------------------------------------------------------------------------

namespace {

// A scene in the form the glTF decoder gives back: root "root" with named children, a shared mesh, a mirrored instance,
// per-face colours, normals, vertex colours, a point cloud and a polyline.
Scene gltf_scene() {
    Mesh a = strip(6, 11, "plate");
    a.normals.assign(a.positions.size(), 0.0f);
    for (std::size_t i = 2; i < a.normals.size(); i += 3) a.normals[i] = 1.0f;
    a.color = {10, 20, 30, 255};
    a.groups = {{0, 5, {10, 20, 30, 255}}, {5, 7, {200, 100, 50, 128}}};
    Mesh b = soup(3, 4, "wedge");
    for (std::size_t i = 0; i < b.vertex_count(); ++i) b.colors.insert(b.colors.end(), {std::uint8_t(i * 20), 7, std::uint8_t(255 - i), 255});
    Mesh pts;
    pts.name = "cloud";
    pts.topology = Topology::Points;
    pts.positions = {1, 2, 3, 4, 5, 6};
    pts.color = {1, 2, 3, 4};
    Polyline pl;
    pl.points = {0, 0, 0, 1, 1, 1, 2, 0, 2};
    pl.color = {9, 8, 7, 255};
    Scene s;
    s.meshes = {a, b, pts};
    s.polylines = {pl};
    s.nodes.resize(4);
    s.nodes[0].name = "root";
    s.nodes[0].children = {1, 3};
    s.nodes[1].name = "left";
    s.nodes[1].meshes = {0};
    s.nodes[1].children = {2};
    s.nodes[1].transform = {0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 3, 4, 5, 1};
    s.nodes[2].name = "mirrored";
    s.nodes[2].meshes = {1};
    s.nodes[2].transform = {-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0.1, 0.2, 0.3, 1};
    s.nodes[3].name = "points and line";
    s.nodes[3].meshes = {2};
    s.nodes[3].polylines = {0};
    return s;
}

json::Value gltf_json(const EncodeResult& r, bool glb) {
    const auto& f = r.files.front().bytes;
    if (!glb) return json::parse(std::string_view(reinterpret_cast<const char*>(f.data()), f.size()));
    std::uint32_t jlen;
    std::memcpy(&jlen, f.data() + 12, 4);
    return json::parse(std::string_view(reinterpret_cast<const char*>(f.data()) + 20, jlen));
}

std::uint32_t le32(const cadcore::Bytes& b, std::size_t at) {
    std::uint32_t v;
    std::memcpy(&v, b.data() + at, 4);
    return v;
}

}  // namespace

TEST_CASE("encode gltf: tree, names, matrices, colours, groups, normals, points and lines round-trip exactly in both variants") {
    const Scene s = gltf_scene();
    for (const char* v : {"gltf", "glb"}) {
        CAPTURE(v);
        const Round r = trip(s, "gltf", v);
        check_exact(s, r.scene);
        CHECK(r.encoded.losses.empty());
        CHECK(r.encoded.files.size() == (std::string(v) == "gltf" ? 2u : 1u));
    }
}

TEST_CASE("encode gltf: the decoder reads NORMAL (a mesh with normals keeps them)") {
    Scene s = flat_scene({strip(2, 3, "n")});
    s.meshes[0].normals.assign(s.meshes[0].positions.size(), 0.5f);
    const Round r = trip(s, "gltf", "glb");
    REQUIRE(r.scene.meshes.size() == 1);
    CHECK(r.scene.meshes[0].normals == s.meshes[0].normals);
}

TEST_CASE("encode gltf: file names, side file uri, GLB container layout") {
    const Scene s = gltf_scene();
    EncodeOptions o;
    o.base_name = "my part";
    const EncodeResult g = encode(s, "gltf", o);
    REQUIRE(g.files.size() == 2);
    CHECK(g.files[0].path == "my part.gltf");
    CHECK(g.files[1].path == "my part.bin");
    const json::Value jg = gltf_json(g, false);
    CHECK(jg.get("buffers")->array[0].get("uri")->str() == "my%20part.bin");
    CHECK(static_cast<std::size_t>(jg.get("buffers")->array[0].get("byteLength")->integer) == g.files[1].bytes.size());
    CHECK(g.files[1].bytes.size() % 4 == 0);

    o.variant = "glb";
    const EncodeResult b = encode(s, "gltf", o);
    REQUIRE(b.files.size() == 1);
    CHECK(b.files[0].path == "my part.glb");
    const auto& f = b.files[0].bytes;
    CHECK(le32(f, 0) == 0x46546C67);
    CHECK(le32(f, 4) == 2);
    CHECK(le32(f, 8) == f.size());
    const std::uint32_t jlen = le32(f, 12);
    CHECK(le32(f, 16) == 0x4E4F534A);
    CHECK(jlen % 4 == 0);
    const std::size_t bin_at = 20 + jlen;
    CHECK(le32(f, bin_at + 4) == 0x004E4942);
    CHECK(le32(f, bin_at) % 4 == 0);
    CHECK(bin_at + 8 + le32(f, bin_at) == f.size());
    // the JSON is padded with spaces, the buffer has no uri and matches the BIN chunk
    std::size_t end = 20 + jlen;
    while (f[end - 1] == ' ') --end;
    CHECK(f[end - 1] == '}');
    const json::Value jb = gltf_json(b, true);
    CHECK(jb.get("buffers")->array[0].get("uri") == nullptr);
    CHECK(static_cast<std::size_t>(jb.get("buffers")->array[0].get("byteLength")->integer) <= le32(f, bin_at));
    // the buffer is the same bytes in both variants
    CHECK(std::equal(g.files[1].bytes.begin(), g.files[1].bytes.end(), f.begin() + std::ptrdiff_t(bin_at + 8)));
}

TEST_CASE("encode gltf: accessors follow the spec (bounds, alignment, smallest index type, component and accessor types)") {
    Mesh small = soup(1, 1, "small");           // 3 vertices: unsigned byte indices
    Mesh mid = strip(200, 2, "mid");            // 402 vertices: unsigned short
    Mesh big = strip(40000, 3, "big");          // 80002 vertices: unsigned int
    Mesh edge = strip(126, 4, "edge");          // 254 vertices: byte (255 is reserved for restart)
    Mesh edge2 = strip(127, 5, "edge2");        // 256 vertices: short
    big.colors.assign(big.vertex_count() * 4, 255);
    const Scene s = flat_scene({small, mid, big, edge, edge2});
    const EncodeResult r = encode(s, "gltf");
    const json::Value j = gltf_json(r, false);
    const auto& views = j.get("bufferViews")->array;
    const auto& acc = j.get("accessors")->array;
    for (const auto& v : views) {
        CHECK(v.get("byteOffset")->integer % 4 == 0);
        CHECK(v.get("byteLength")->integer > 0);
    }
    std::map<std::int64_t, int> index_types;
    // the flat root's meshes are the primitives of one glTF mesh, in order
    REQUIRE(j.get("meshes")->array.size() == 1);
    const auto& prims = j.get("meshes")->array[0].get("primitives")->array;
    REQUIRE(prims.size() == s.meshes.size());
    for (std::size_t mesh_at = 0; mesh_at < prims.size(); ++mesh_at) {
        const auto& p = prims[mesh_at];
        const auto& pos = acc[std::size_t(p.get("attributes")->get("POSITION")->integer)];
        CHECK(pos.get("type")->str() == "VEC3");
        CHECK(pos.get("componentType")->integer == 5126);
        const Mesh& src = s.meshes[mesh_at];
        REQUIRE(pos.get("min") != nullptr);
        REQUIRE(pos.get("max") != nullptr);
        REQUIRE(pos.get("min")->array.size() == 3);
        for (int k = 0; k < 3; ++k) {
            float lo = src.positions[std::size_t(k)], hi = lo;
            for (std::size_t i = 0; i < src.vertex_count(); ++i) { lo = std::min(lo, src.positions[i * 3 + std::size_t(k)]); hi = std::max(hi, src.positions[i * 3 + std::size_t(k)]); }
            CHECK(float(pos.get("min")->array[std::size_t(k)].number) == lo);
            CHECK(float(pos.get("max")->array[std::size_t(k)].number) == hi);
        }
        const auto& idx = acc[std::size_t(p.get("indices")->integer)];
        CHECK(idx.get("type")->str() == "SCALAR");
        index_types[std::int64_t(mesh_at)] = int(idx.get("componentType")->integer);
        if (const auto* c = p.get("attributes")->get("COLOR_0")) {
            const auto& ca = acc[std::size_t(c->integer)];
            CHECK(ca.get("type")->str() == "VEC4");
            CHECK(ca.get("componentType")->integer == 5121);
            CHECK(ca.get("normalized")->boolean);
        }
    }
    CHECK(index_types[0] == 5121);
    CHECK(index_types[1] == 5123);
    CHECK(index_types[2] == 5125);
    CHECK(index_types[3] == 5121);
    CHECK(index_types[4] == 5123);
}

TEST_CASE("encode gltf: colour factors are c / 255 and read back as c for every channel value") {
    Mesh m = strip(256, 1, "ramp");  // 512 triangles
    for (std::uint32_t c = 0; c < 256; ++c) m.groups.push_back({c * 2, 2, {std::uint8_t(c), std::uint8_t(255 - c), std::uint8_t(c ^ 0x55), std::uint8_t(c)}});
    m.color = m.groups[0].color;
    Scene s;
    s.meshes = {m};
    s.nodes.resize(2);
    s.nodes[0].name = "root";
    s.nodes[0].children = {1};
    s.nodes[1].meshes = {0};
    check_exact(s, trip(s, "gltf", "glb").scene);
}

TEST_CASE("encode gltf: losses are reported, never silent") {
    Scene s = gltf_scene();
    s.unit_to_mm = 25.4;
    s.nodes[1].properties = {{"k", "v"}};
    s.meshes[0].kind = BodyKind::Solid;
    s.meshes[1].positions[4] = std::numeric_limits<float>::quiet_NaN();
    s.nodes[2].transform[4] = 0.5f;  // shear: not a glTF matrix
    s.meshes.push_back(Mesh{});      // empty, unreferenced
    s.nodes[3].meshes.push_back(3);
    s.polylines.push_back({{1, 2, 3}, {}});  // one point, unreferenced
    s.nodes[3].polylines.push_back(1);
    s.nodes[3].meshes.push_back(0);          // mesh 0 of another name in one node
    s.nodes[0].name = "assembly";
    const EncodeResult r = encode(s, "gltf");
    for (const char* f : {"units", "node-properties", "body-kind", "non-finite", "node-matrix", "empty-meshes", "polylines", "mesh-name-sharing", "root-node"}) {
        CAPTURE(f);
        CHECK(has_loss(r, f));
    }
    CHECK(!has_loss(encode(gltf_scene(), "gltf"), "units"));
}

TEST_CASE("encode gltf: the root's own content moves to a last child, a shared node is copied, nothing else changes") {
    Scene s = flat_scene({soup(2, 1, "a"), soup(2, 2, "b")});
    s.nodes[0].name = "flat";
    const EncodeResult r = encode(s, "gltf");
    CHECK(has_loss(r, "root-node"));
    Scene back = decode(ByteView(r.files[0].bytes.data(), r.files[0].bytes.size()), "model.gltf", [&] {
        DecodeOptions d;
        d.load_resource = [&](std::string_view p) -> std::optional<std::vector<std::uint8_t>> { return p == r.files[1].path ? std::optional(std::vector<std::uint8_t>(r.files[1].bytes.begin(), r.files[1].bytes.end())) : std::nullopt; };
        return d;
    }());
    REQUIRE(back.nodes.size() == 2);
    CHECK(back.nodes[0].name == "root");
    CHECK(back.nodes[1].name == "flat");
    CHECK(back.nodes[1].meshes.size() == 2);

    Scene dag;
    dag.meshes = {soup(1, 3, "m")};
    dag.nodes.resize(4);
    dag.nodes[0].children = {1, 2};
    dag.nodes[1].children = {3};
    dag.nodes[2].children = {3};  // node 3 under two parents
    dag.nodes[3].meshes = {0};
    const EncodeResult d = encode(dag, "gltf");
    CHECK(has_loss(d, "shared-nodes"));
    const json::Value j = gltf_json(d, false);
    CHECK(j.get("nodes")->array.size() == 4);
}

TEST_CASE("encode gltf: an unreferenced mesh is reported and not written") {
    Scene s = gltf_scene();
    s.meshes.push_back(soup(1, 9, "lost"));
    const EncodeResult r = encode(s, "gltf");
    CHECK(has_loss(r, "unreferenced-meshes"));
    CHECK(gltf_json(r, false).get("meshes")->array.size() == 3);
}

// --- 3MF ------------------------------------------------------------------------------------------------------------

#include "codec/xml.hpp"
#include "formats/zip.hpp"

namespace {

// A scene in the form the 3MF decoder gives back: root "build"; nodes that are their mesh's object (equal names) sharing one
// mesh with different transforms; an assembly; a mesh with groups, alpha and the default colour of a gap.
Scene threemf_scene() {
    Mesh a = strip(6, 11, "plate");
    a.color = {10, 20, 30, 255};
    a.groups = {{0, 5, {200, 100, 50, 128}}, {5, 3, {10, 20, 30, 255}}, {8, 4, {7, 7, 7, 255}}};
    Mesh b = soup(3, 4, "wedge");
    Scene s;
    s.meshes = {a, b};
    s.unit_to_mm = 25.4;
    s.nodes.resize(7);
    s.nodes[0].name = "build";
    s.nodes[0].children = {1, 3, 4};
    s.nodes[1].name = "plate";
    s.nodes[1].meshes = {0};
    s.nodes[1].transform = {0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 3.1, 0.1, 5, 1};
    s.nodes[2].name = "plate";
    s.nodes[2].meshes = {0};
    s.nodes[2].transform = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0.1, 0.2, 0.3, 1};
    s.nodes[3].name = "assembly";
    s.nodes[3].children = {2, 5};
    s.nodes[4].name = "";
    s.nodes[4].children = {6};
    s.nodes[5].name = "wedge";
    s.nodes[5].meshes = {1};
    s.nodes[6].name = "wedge";   // the same mesh again, in another place
    s.nodes[6].meshes = {1};
    return s;
}

std::vector<std::uint8_t> zip_entry(const EncodeResult& r, const char* name) {
    formats::ZipArchive z(ByteView(r.files.front().bytes.data(), r.files.front().bytes.size()));
    const auto e = z.read(name);
    REQUIRE(e.has_value());
    return std::vector<std::uint8_t>(e->begin(), e->end());
}

}  // namespace

TEST_CASE("encode 3mf: a scene in decoder form (shared meshes, assembly, groups, alpha, unit, transforms in double) round-trips exactly without loss") {
    Scene s = threemf_scene();
    // nodes[1] and nodes[2] share the mesh: node 1 is a root item, node 2 sits below the assembly; the decoder numbers nodes in preorder
    const Round r = trip(s, "3mf");
    const Scene want = compare::renumbered(s);
    check_exact(want, compare::renumbered(r.scene));
    CHECK(r.encoded.losses.empty());
    CHECK(r.encoded.files.size() == 1);
    CHECK(r.encoded.files[0].path == "model.3mf");
}

TEST_CASE("encode 3mf: the package has the parts of the specification and the model is valid XML in the order its XSD requires") {
    const EncodeResult r = encode(threemf_scene(), "3mf");
    const auto types = zip_entry(r, "[Content_Types].xml"), rels = zip_entry(r, "_rels/.rels"), model = zip_entry(r, "3D/3dmodel.model");
    xml::Document t{ByteView(types.data(), types.size())};
    CHECK(t.root().local() == "Types");
    xml::Document rl{ByteView(rels.data(), rels.size())};
    REQUIRE(rl.root().children.size() == 1);
    CHECK(rl.root().children[0]->attr("Target") == "/3D/3dmodel.model");
    CHECK(rl.root().children[0]->attr("Type") == "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel");
    xml::Document m{ByteView(model.data(), model.size())};
    const xml::Element& root = m.root();
    CHECK(root.attr("unit") == "inch");
    const xml::Element* res = root.child("resources");
    REQUIRE(res != nullptr);
    CHECK(root.child("build") != nullptr);
    std::map<std::string, int> defined;
    bool group_first = true, seen_object = false;
    for (const xml::Element* e : res->children) {
        if (e->local() == "basematerials") group_first &= !seen_object;
        if (e->local() != "object") continue;
        seen_object = true;
        CHECK(!defined.count(std::string(e->attr("id"))));   // unique ids
        if (const xml::Element* c = e->child("components"))
            for (const xml::Element* k : c->children) CHECK(defined.count(std::string(k->attr("objectid"))));   // defined before use
        else if (const xml::Element* mesh = e->child("mesh")) CHECK(mesh->child("vertices") != nullptr);
        defined[std::string(e->attr("id"))] = 1;
    }
    CHECK(group_first);
    for (const xml::Element* it : root.child("build")->children) CHECK(defined.count(std::string(it->attr("objectid"))));
}

TEST_CASE("encode 3mf: bytes do not change between runs, thread counts or zip timestamps") {
    const Scene s = threemf_scene();
    EncodeOptions o1, o6;
    o1.threads = 1;
    o6.threads = 6;
    const auto a = encode(s, "3mf", o1).files[0].bytes;
    CHECK(a == encode(s, "3mf", o6).files[0].bytes);
    CHECK(a == encode(s, "3mf", o1).files[0].bytes);
}

TEST_CASE("encode 3mf: the six units of the specification are kept, any other factor is reported as units") {
    for (double u : {0.001, 1.0, 10.0, 25.4, 304.8, 1000.0}) {
        Scene s = threemf_scene();
        s.unit_to_mm = u;
        const Round r = trip(s, "3mf");
        CAPTURE(u);
        CHECK(r.scene.unit_to_mm == u);
        CHECK(!has_loss(r.encoded, "units"));
    }
    Scene s = threemf_scene();
    s.unit_to_mm = 2.5;
    const EncodeResult e = encode(s, "3mf");
    CHECK(has_loss(e, "units"));
    CHECK(trip(s, "3mf").scene.unit_to_mm == 1.0);
}

TEST_CASE("encode 3mf: names with markup and white space survive; bytes XML cannot hold are reported") {
    Scene s = threemf_scene();
    const std::string odd = "a&b <c> \"d\" 'e'\t\n\r end";
    s.nodes[1].name = odd;
    s.meshes[0].name = odd;
    s.nodes[2].name = odd;
    const Round r = trip(s, "3mf");
    CHECK(r.encoded.losses.empty());
    check_exact(compare::renumbered(s), compare::renumbered(r.scene));
    const auto raw = zip_entry(r.encoded, "3D/3dmodel.model");   // a parser normalises literal tab / line breaks in attributes: they must be references
    const std::string xml_text(raw.begin(), raw.end());
    CHECK(xml_text.find("a&amp;b &lt;c&gt; &quot;d&quot; 'e'&#9;&#10;&#13; end") != std::string::npos);
    s.nodes[1].name = s.meshes[0].name = s.nodes[2].name = std::string("bad \xFF \x01 ok");
    const EncodeResult e = encode(s, "3mf");
    CHECK(has_loss(e, "name-encoding"));
    const Round back = trip(s, "3mf");
    CHECK(back.scene.nodes[1].name == "bad \xEF\xBF\xBD \xEF\xBF\xBD ok");
}

TEST_CASE("encode 3mf: what a node cannot be becomes reported structure, never a silent change") {
    Scene s;
    s.meshes = {soup(2, 1, "m"), soup(2, 2, ""), soup(1, 3, "pts"), Mesh{}, soup(1, 4, "lost")};
    s.meshes[2].topology = Topology::Points;
    s.meshes[2].indices.clear();
    s.meshes[1].normals.assign(s.meshes[1].positions.size(), 1.0f);
    s.meshes[1].colors.assign(s.meshes[1].vertex_count() * 4, 9);
    s.meshes[0].indices.insert(s.meshes[0].indices.end(), {0, 0, 1});   // a degenerate triangle
    s.nodes.resize(5);
    s.nodes[0].name = "product";
    s.nodes[0].meshes = {0};
    s.nodes[0].children = {1, 2, 4};
    s.nodes[1].name = "x";
    s.nodes[1].meshes = {0, 1};                                          // two meshes, one unnamed
    s.nodes[1].children = {3};
    s.nodes[2].meshes = {2, 3};                                          // only unwritable meshes
    s.nodes[3].name = "under";
    s.nodes[4].name = "shear";
    s.nodes[4].meshes = {1};
    s.nodes[4].transform = {1, 0, 0, 0.5, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};
    s.nodes[4].properties = {{"k", "v"}};
    s.polylines.push_back({{0, 0, 0, 1, 1, 1}, {}});
    s.nodes[1].polylines = {0};
    const EncodeResult e = encode(s, "3mf");
    for (const char* f : {"root-node", "mesh-nodes", "empty-nodes", "point-clouds", "empty-meshes", "unnamed-meshes", "normals", "vertex-colors", "groups",
                          "degenerate-triangles", "node-matrix", "node-properties", "polylines", "unreferenced-meshes"}) {
        CAPTURE(f);
        CHECK(has_loss(e, f));
    }
    const Scene back = trip(s, "3mf").scene;
    CHECK(back.nodes[0].name == "build");
    for (const Mesh& m : back.meshes) {
        CHECK(!m.name.empty());
        CHECK(m.normals.empty());
        CHECK(m.colors.empty());
        for (std::size_t t = 0; t < m.triangle_count(); ++t) CHECK(m.indices[t * 3] != m.indices[t * 3 + 1]);
    }
}

// --- DXF ------------------------------------------------------------------------------------------------------------

namespace {

using formats::autocad::Group;
using formats::autocad::ValueType;

compare::CompareOptions dxf_exact() {
    compare::CompareOptions o = exact_round_trip();
    o.transform = 1e-6;
    return o;
}

// A scene in the form the DXF decoder gives back: "Model space" with its own mesh, INSERT nodes (named like the block, with the
// INSERT's transform) over block nodes named alike; one block inserted twice (a shared node); a mesh with groups and alpha; a point cloud
// with colours; a polyline; the unit of inches.
Scene dxf_scene() {
    Mesh part = soup(3, 4, "Part A");
    part.kind = BodyKind::Surface;
    part.groups = {{0, 2, {255, 0, 0, 255}}, {2, 1, {0, 0, 255, 128}}};
    Mesh pts;
    pts.name = "Cloud (points)";
    pts.topology = Topology::Points;
    pts.positions = {1, 2, 3, 4, 5, 6};
    pts.colors = {1, 2, 3, 255, 4, 5, 6, 7};
    Mesh ms = soup(1, 9, "Model space");
    ms.kind = BodyKind::Surface;
    ms.color = {9, 8, 7, 255};
    Polyline pl;
    pl.points = {0, 0, 0, 1, 1, 1, 2, 0, 2};
    pl.color = {10, 20, 30, 255};
    Scene s;
    s.meshes = {part, pts, ms};
    s.polylines = {pl};
    s.unit_to_mm = 25.4;
    s.nodes.resize(7);
    s.nodes[0].name = "Model space";
    s.nodes[0].meshes = {2};
    s.nodes[0].children = {1, 3, 4};
    s.nodes[1].name = "Part A";
    s.nodes[1].transform = {2, 0, 0, 0, 0, 3, 0, 0, 0, 0, -1, 0, 1.5, 2.5, 3.5, 1};
    s.nodes[1].children = {2};
    s.nodes[2].name = "Part A";
    s.nodes[2].meshes = {0};
    s.nodes[2].polylines = {0};
    s.nodes[3].name = "Part A";
    s.nodes[3].transform = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 10, 0, 0, 1};
    s.nodes[3].children = {2};
    s.nodes[4].name = "Cloud";
    s.nodes[4].children = {5};
    s.nodes[5].name = "Cloud";
    s.nodes[5].meshes = {1};
    return s;
}

// The groups of a written file: (code, text or number).
struct Item {
    int code;
    std::string text;
    double number;
};
std::vector<Item> dxf_groups(const EncodeResult& r) {
    const auto gs = formats::autocad::read_groups(ByteView(r.files[0].bytes.data(), r.files[0].bytes.size()));
    std::vector<Item> out;
    for (const Group& g : gs.groups) out.push_back({g.code, g.type == ValueType::String ? std::string(g.str) : std::string(), g.type == ValueType::String ? 0.0 : g.num()});
    return out;
}

}  // namespace

TEST_CASE("encode dxf: a scene in decoder form (shared block, groups, alpha, points, a polyline, unit, transforms) round-trips exactly without loss") {
    const Scene s = dxf_scene();
    for (const char* v : {"ascii", "binary"}) {
        const Round r = trip(s, "dxf", v);
        CAPTURE(v);
        check_exact(compare::renumbered(s), compare::renumbered(r.scene), dxf_exact());
        CHECK(r.encoded.losses.empty());
        CHECK(r.encoded.files.size() == 1);
        CHECK(r.encoded.files[0].path == "model.dxf");
    }
}

TEST_CASE("encode dxf: both variants write the same groups, the binary one behind the sentinel; handles are unique and owners exist") {
    const Scene s = dxf_scene();
    EncodeOptions a, b;
    b.variant = "binary";
    const EncodeResult ra = encode(s, "dxf", a), rb = encode(s, "dxf", b);
    CHECK(std::string(rb.files[0].bytes.begin(), rb.files[0].bytes.begin() + 18) == "AutoCAD Binary DXF");
    CHECK(text_of(ra.files[0]).rfind("  0\nSECTION\n", 0) == 0);
    const auto ga = dxf_groups(ra), gb = dxf_groups(rb);
    REQUIRE(ga.size() == gb.size());
    for (std::size_t i = 0; i < ga.size(); ++i) {
        CAPTURE(i);
        CHECK(ga[i].code == gb[i].code);
        CHECK(ga[i].text == gb[i].text);
        CHECK(ga[i].number == gb[i].number);
    }
    std::map<std::string, int> handles;
    bool seed = false;
    for (const Item& g : ga) {
        if (g.code == 9) seed = g.text == "$HANDSEED";
        if (g.code == 5 && !seed) CHECK(++handles[g.text] == 1);
    }
    std::uint64_t seed_value = 0, top = 0;
    seed = false;
    for (const Item& g : ga) {
        if (g.code == 9) seed = g.text == "$HANDSEED";
        else if (g.code == 5 && seed) { seed_value = std::stoull(g.text, nullptr, 16); seed = false; }
        else if (g.code == 5) top = std::max<std::uint64_t>(top, std::stoull(g.text, nullptr, 16));
    }
    CHECK(seed_value == top + 1);   // the next free handle
    for (const Item& g : ga)
        if (g.code == 330 && g.text != "0") CHECK(handles.count(g.text) == 1);
}

TEST_CASE("encode dxf: a MESH holds the vertices and the face list as they are, with the exact colour (420) and the alpha (440)") {
    const Scene s = dxf_scene();
    const auto g = dxf_groups(encode(s, "dxf"));
    std::vector<std::size_t> meshes;
    for (std::size_t i = 0; i < g.size(); ++i)
        if (g[i].code == 0 && g[i].text == "MESH") meshes.push_back(i);
    REQUIRE(meshes.size() == 3);   // the blocks come first: "Part A" has two colour runs; the model space has one mesh
    auto find = [&](std::size_t from, int code) {
        while (from < g.size() && g[from].code != code) ++from;
        REQUIRE(from < g.size());
        return from;
    };
    for (std::size_t m : meshes) {
        const std::size_t v = find(m, 92), f = find(m, 93);
        const std::size_t nv = std::size_t(g[v].number), nf = std::size_t(g[f].number);
        CHECK(nf % 4 == 0);
        CHECK(f - (v + 1) == nv * 3);                       // 10 20 30 per vertex
        for (std::size_t k = 0; k < nf / 4; ++k) CHECK(g[f + 1 + 4 * k].number == 3);
    }
    CHECK(g[find(meshes[0], 420)].number == double(255 << 16));
    CHECK(g[find(meshes[1], 420)].number == 255.0);
    CHECK(g[find(meshes[1], 440)].number == double(0x02000000 | 128));
    CHECK(g[find(meshes[2], 420)].number == double((9 << 16) | (8 << 8) | 7));
    for (std::size_t k = meshes[0]; k < meshes[1]; ++k) CHECK(g[k].code != 440);   // opaque: no transparency group
}

TEST_CASE("encode dxf: floats (negative zero, denormals, 3.4e38, 0.1) come back as the same bits in both variants") {
    Mesh m = soup(40, 5, "m");
    Scene s;
    s.meshes = {m};
    s.make_flat_root();
    for (const char* v : {"ascii", "binary"}) {
        const Round r = trip(s, "dxf", v);
        CAPTURE(v);
        std::vector<float> back;
        for (const Mesh& x : r.scene.meshes) back.insert(back.end(), x.positions.begin(), x.positions.end());
        REQUIRE(back.size() == m.positions.size());
        CHECK(std::memcmp(back.data(), m.positions.data(), back.size() * 4) == 0);
    }
}

TEST_CASE("encode dxf: $INSUNITS holds the units of the list, any other factor is reported") {
    Scene s = dxf_scene();
    for (double u : {1.0, 25.4, 304.8, 1609344.0, 10.0, 1000.0, 1e6, 0.0254, 914.4, 1e-3, 100.0}) {
        s.unit_to_mm = u;
        const Round r = trip(s, "dxf");
        CAPTURE(u);
        CHECK(r.scene.unit_to_mm == u);
        CHECK(!has_loss(r.encoded, "units"));
    }
    s.unit_to_mm = 2.5;
    CHECK(has_loss(encode(s, "dxf"), "units"));
    CHECK(trip(s, "dxf").scene.unit_to_mm == 1.0);
}

TEST_CASE("encode dxf: transforms: translation, scales (mirrors included) and rotations about any axis are stored; a shear is reported") {
    Scene s = dxf_scene();
    const double c = std::cos(0.7), n = std::sin(0.7), k = 1 / std::sqrt(3.0);
    const Matrix4 about_z{c, n, 0, 0, -n, c, 0, 0, 0, 0, 1, 0, 1, 2, 3, 1};
    // rotation by 0.7 about (1,1,1)/sqrt(3) (Rodrigues), scaled by 2, 3 and -4 along its columns
    const double t = 1 - c;
    Matrix4 axis{c + k * k * t, k * k * t + k * n, k * k * t - k * n, 0, k * k * t - k * n, c + k * k * t, k * k * t + k * n, 0, k * k * t + k * n, k * k * t - k * n, c + k * k * t, 0, -7, 8, 9, 1};
    for (int i = 0; i < 3; ++i) axis[std::size_t(i)] *= 2, axis[std::size_t(4 + i)] *= 3, axis[std::size_t(8 + i)] *= -4;
    for (const Matrix4& m : {about_z, axis, Matrix4{-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1}, Matrix4{0.5, 0, 0, 0, 0, 0.25, 0, 0, 0, 0, 8, 0, 1e5, -2e5, 3e5, 1}}) {
        s.nodes[3].transform = m;
        const Round r = trip(s, "dxf");
        CAPTURE(m[0]);
        check_exact(compare::renumbered(s), compare::renumbered(r.scene), dxf_exact());
        CHECK(r.encoded.losses.empty());
    }
    s.nodes[3].transform = {1, 0, 0, 0, 0.5, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};   // shear
    CHECK(has_loss(encode(s, "dxf"), "node-matrix"));
    CHECK(trip(s, "dxf").scene.nodes[1].transform == kIdentity);
}

TEST_CASE("encode dxf: nodes of equal content share a block (instances), the decoder reads a node per INSERT") {
    Scene s;
    s.meshes = {soup(2, 1, "bolt")};
    s.nodes.resize(4);
    s.nodes[0].name = "asm";
    s.nodes[0].children = {1, 2, 3};
    for (std::uint32_t i = 1; i <= 3; ++i) {
        s.nodes[i].name = "bolt";
        s.nodes[i].meshes = {0};
        s.nodes[i].transform[12] = double(i);
    }
    const EncodeResult e = encode(s, "dxf");
    int blocks = 0, inserts = 0;
    for (const Item& g : dxf_groups(e)) {
        blocks += g.code == 0 && g.text == "BLOCK";
        inserts += g.code == 0 && g.text == "INSERT";
    }
    CHECK(blocks == 3);    // the two layout blocks and "bolt"
    CHECK(inserts == 3);
    CHECK(has_loss(e, "equal-blocks"));
    CHECK(has_loss(e, "node-blocks"));
    const Scene back = trip(s, "dxf").scene;
    CHECK(back.meshes.size() == 1);   // one block, one mesh
    CHECK(back.nodes.size() == 1 + 3 + 1);
}

TEST_CASE("encode dxf: names are block names: unique ignoring case, no forbidden characters, never empty") {
    Scene s;
    s.meshes = {soup(1, 1, "a:b"), soup(1, 2, ""), soup(1, 3, "Same"), soup(1, 4, "SAME")};
    s.nodes.resize(5);
    s.nodes[0].children = {1, 2, 3, 4};
    s.nodes[1].name = "a:b";
    s.nodes[1].meshes = {0};
    s.nodes[2].name = "";
    s.nodes[2].meshes = {1};
    s.nodes[3].name = "Same";
    s.nodes[3].meshes = {2};
    s.nodes[4].name = "SAME";           // another block of that name ignoring case
    s.nodes[4].meshes = {3};
    s.polylines = {Polyline{{0, 0, 0, 1, 1, 1}, {}}};
    s.nodes[4].polylines = {0};
    const EncodeResult e = encode(s, "dxf");
    CHECK(has_loss(e, "name-encoding"));
    CHECK(has_loss(e, "name-collisions"));
    const Scene back = trip(s, "dxf").scene;
    std::set<std::string> names;
    for (const Node& n : back.nodes)
        if (!n.meshes.empty()) CHECK(names.insert(n.name).second);
    CHECK(names.count("a_b") == 1);
    CHECK(names.count("unnamed") == 1);
    CHECK(names.count("Same") == 1);
    CHECK(names.count("SAME") == 0);
    CHECK(names.count("SAME_2") == 1);
    for (const Mesh& m : back.meshes) CHECK(names.count(m.name) == 1);   // a mesh is named like its block
}

TEST_CASE("encode dxf: a MESH per colour run, vertices of a run in order of first use; colours of vertices are the first corner's") {
    Mesh m = strip(5, 3, "m");
    m.colors.assign(m.vertex_count() * 4, 255);
    for (std::size_t t = 0; t < 10; ++t)
        for (std::size_t c = 0; c < 3; ++c) m.colors[m.indices[t * 3 + c] * 4] = std::uint8_t(t < 4 ? 10 : t < 6 ? 20 : 30);
    Scene s;
    s.meshes = {m};
    s.make_flat_root();
    const EncodeResult e = encode(s, "dxf");
    CHECK(has_loss(e, "vertex-colors"));
    const Scene back = trip(s, "dxf").scene;
    std::vector<Color> want;
    for (std::size_t t = 0; t < 10; ++t) want.push_back({m.colors[m.indices[t * 3] * 4], 255, 255, 255});
    std::vector<Color> got;
    for (const Mesh& x : back.meshes) {
        const std::vector<Color> tc = compare::triangle_colors(x);
        got.insert(got.end(), tc.begin(), tc.end());
    }
    CHECK((got == want));
    std::size_t count = 0;
    for (const Item& g : dxf_groups(e)) count += g.code == 0 && g.text == "MESH";
    CHECK(count == 3);
}

TEST_CASE("encode dxf: points keep their colours, a cloud's own colour and normals are reported; polylines need two points; bare meshes become points") {
    Mesh cloud;
    cloud.name = "cloud";
    cloud.topology = Topology::Points;
    cloud.positions = {1, 2, 3, 4, 5, 6};
    cloud.color = {5, 6, 7, 255};
    cloud.normals = {0, 0, 1, 0, 0, 1};
    Mesh bare;
    bare.name = "bare";
    bare.positions = {1, 1, 1};
    Scene s;
    s.meshes = {cloud, bare};
    s.polylines = {Polyline{{0, 0, 0}, {}}, Polyline{{0, 0, 0, 1, 2, 3}, {1, 2, 3, 77}}};
    s.make_flat_root();
    const EncodeResult e = encode(s, "dxf");
    for (const char* f : {"point-colors", "normals", "polylines", "topology", "point-mesh-names", "mesh-nodes"}) {
        CAPTURE(f);
        CHECK(has_loss(e, f));
    }
    const Scene back = trip(s, "dxf").scene;
    std::size_t points = 0;
    for (const Mesh& m : back.meshes) {
        CHECK(m.topology == Topology::Points);
        points += m.vertex_count();
        CHECK(m.colors.size() == m.vertex_count() * 4);
    }
    CHECK(points == 3);
    REQUIRE(back.polylines.size() == 1);
    CHECK((back.polylines[0].color == Color{1, 2, 3, 77}));
}

TEST_CASE("encode dxf: non-finite coordinates are written as 0 and reported; empty and unreferenced content is reported") {
    Mesh m = soup(1, 1, "m");
    m.positions[1] = std::numeric_limits<float>::quiet_NaN();
    m.positions[2] = std::numeric_limits<float>::infinity();
    Scene s;
    s.meshes = {m, Mesh{}, soup(1, 2, "lost")};
    s.nodes.resize(2);
    s.nodes[0].children = {1};
    s.nodes[1].name = "m";
    s.nodes[1].meshes = {0, 1};
    const EncodeResult e = encode(s, "dxf");
    for (const char* f : {"non-finite", "empty-meshes", "unreferenced-meshes"}) {
        CAPTURE(f);
        CHECK(has_loss(e, f));
    }
    const Scene back = trip(s, "dxf").scene;
    REQUIRE(back.meshes.size() == 1);
    CHECK(back.meshes[0].positions[1] == 0.0f);
    CHECK(back.meshes[0].positions[2] == 0.0f);
}

TEST_CASE("encode dxf: the root's transform goes into its children, its geometry into a node of its own; a scene without nodes is its own root") {
    Scene s = flat_scene({soup(1, 1, "m"), soup(1, 2, "child")});
    s.nodes[0].name = "top";
    s.nodes[0].meshes = {0};
    s.nodes[0].transform[12] = 5;
    s.nodes.emplace_back();
    s.nodes[1].name = "child";
    s.nodes[1].meshes = {1};
    s.nodes[1].transform[13] = 2;
    s.nodes[0].children = {1};
    const EncodeResult e = encode(s, "dxf");
    CHECK(has_loss(e, "root-node"));
    const Scene back = trip(s, "dxf").scene;
    CHECK(back.nodes[0].name == "Model space");
    CHECK(back.nodes[0].transform == kIdentity);
    CHECK(match_triangles(world_triangles(s), world_triangles(back), 0).identical());
    Scene bare;
    bare.meshes = {soup(1, 1, "m")};
    CHECK(has_loss(encode(bare, "dxf"), "root-node"));
    CHECK(trip(bare, "dxf").scene.meshes.size() == 1);
}

TEST_CASE("encode dxf: bytes do not depend on the thread count (small and large meshes, both variants)") {
    Mesh big = strip(40000, 3, "big");   // more than the range size of the parallel formatting
    Scene s = flat_scene({big, soup(3, 1, "x")});
    s.nodes[0].name = "Model space";
    for (const char* v : {"ascii", "binary"}) {
        EncodeOptions one, six;
        one.variant = six.variant = v;
        one.threads = 1;
        six.threads = 6;
        const auto a = encode(s, "dxf", one).files[0].bytes;
        CAPTURE(v);
        CHECK(a == encode(s, "dxf", six).files[0].bytes);
        CHECK(a == encode(s, "dxf", one).files[0].bytes);
    }
}

TEST_CASE("encode dxf: a tree nested deeper than the decoder reads is refused, an unknown variant too") {
    Scene s;
    s.meshes = {soup(1, 1, "m")};
    const std::uint32_t depth = 140;
    s.nodes.resize(depth);
    for (std::uint32_t i = 0; i < depth; ++i) {
        s.nodes[i].name = "n" + std::to_string(i);
        if (i + 1 < depth) s.nodes[i].children = {i + 1};
    }
    s.nodes.back().meshes = {0};
    try {
        encode(s, "dxf");
        CHECK(false);
    } catch (const EncodeError& e) {
        CHECK(e.code() == EncodeErrorCode::Unsupported);
    }
    s.nodes.resize(100);
    s.nodes.back().children.clear();
    CHECK_NOTHROW(trip(s, "dxf"));
    EncodeOptions o;
    o.variant = "r12";
    try {
        encode(s, "dxf", o);
        CHECK(false);
    } catch (const EncodeError& e) {
        CHECK(e.code() == EncodeErrorCode::UnknownVariant);
    }
}

// --- Draco --------------------------------------------------------------------------------------

namespace {

// A strip with normals and vertex colours, no name: what a Draco decode gives back.
Mesh drc_strip(std::size_t k) {
    Mesh m = strip(k, 5, "");
    for (std::size_t v = 0; v < m.vertex_count(); ++v) {
        m.normals.insert(m.normals.end(), {0.0f, float(v % 2) * 0.6f, float(v % 2 ? 0.8f : 1.0f)});
        m.colors.insert(m.colors.end(), {std::uint8_t(v), std::uint8_t(255 - v), 7, std::uint8_t(v % 2 ? 128 : 255)});
    }
    return m;
}

}  // namespace

TEST_CASE("encode drc: lossless keeps every value, point and triangle as it is (special floats included)") {
    Mesh m = drc_strip(30);
    m.positions[0] = -0.0f;
    m.positions[1] = 1e-45f;
    m.positions[2] = 3.4e38f;
    m.positions[4] = std::numeric_limits<float>::quiet_NaN();
    const Scene s = flat_scene({m});
    const Round r = trip(s, "drc", "lossless");
    CHECK(r.encoded.losses.empty());
    check_exact(s, r.scene);
    Mesh cloud = drc_strip(3);
    cloud.indices.clear();
    cloud.topology = Topology::Points;
    const Scene pc = flat_scene({cloud});
    for (const char* v : {"lossless", "edgebreaker"}) {  // without triangles every variant writes a point cloud
        CAPTURE(v);
        const Round p = trip(pc, "drc", v);
        if (std::string(v) == "lossless") check_exact(pc, p.scene);
        CHECK(p.scene.meshes.at(0).topology == Topology::Points);
    }
}

TEST_CASE("encode drc: quantized variants are within the documented step and report it; EdgeBreaker reorders triangles and says so") {
    const Scene s = flat_scene({drc_strip(200)});
    for (const char* v : {"edgebreaker", "sequential"}) {
        CAPTURE(v);
        const Round r = trip(s, "drc", v);
        CHECK(has_loss(r.encoded, "position-quantization"));
        CHECK(has_loss(r.encoded, "normal-quantization"));
        CHECK(has_loss(r.encoded, "face-order") == (std::string(v) == "edgebreaker"));
        const Mesh& a = s.meshes[0];
        const Mesh& b = r.scene.meshes.at(0);
        REQUIRE(b.indices.size() == a.indices.size());
        compare::CompareOptions o = exact_round_trip();
        o.expand_vertices = true;
        o.face_order = std::string(v) != "edgebreaker";
        // The step: the largest extent (200 along x) over 2^16 - 1, rounded up to a power of two.
        o.position = std::ldexp(1.0, int(std::ceil(std::log2(200.0 / 65535.0)))) / 2;
        o.normal = 3e-3;
        check_exact(s, r.scene, o);
        for (std::size_t i = 0; i + 2 < b.normals.size(); i += 3)
            CHECK(std::fabs(std::sqrt(b.normals[i] * b.normals[i] + b.normals[i + 1] * b.normals[i + 1] + b.normals[i + 2] * b.normals[i + 2]) - 1) < 1e-5);
    }
    const std::size_t eb = encode(s, "drc").files[0].bytes.size();
    EncodeOptions o;
    o.variant = "sequential";
    CHECK(eb < encode(s, "drc", o).files[0].bytes.size());
    o.variant = "lossless";
    CHECK(encode(s, "drc", o).files[0].bytes.size() > eb);
}

TEST_CASE("encode drc: face colours become corner colours; EdgeBreaker leaves out points and unused vertices and reports them") {
    Mesh a = strip(4, 1, "a");
    a.groups = {{0, 3, {255, 0, 0, 255}}, {3, 5, {0, 0, 255, 128}}};
    a.positions.insert(a.positions.end(), {9, 9, 9});  // used by no triangle
    Mesh cloud;
    cloud.topology = Topology::Points;
    cloud.positions = {5, 5, 5, 6, 6, 6};
    const Scene s = flat_scene({a, cloud}, {Polyline{{0, 0, 0, 1, 1, 1}, {}}});
    EncodeOptions eb;
    eb.variant = "edgebreaker";
    const EncodeResult e = encode(s, "drc", eb);
    for (const char* f : {"face-colors", "point-clouds", "unreferenced-vertices", "polylines", "mesh-names", "mesh-boundaries"}) {
        CAPTURE(f);
        CHECK(has_loss(e, f));
    }
    CHECK(!has_loss(e, "topology"));
    const Scene back = trip(s, "drc", "edgebreaker").scene;
    REQUIRE(back.meshes.size() == 1);
    const Mesh& m = back.meshes[0];
    CHECK(m.vertex_count() == 12);  // 10 strip vertices, the two on the colour boundary twice
    std::map<std::uint32_t, std::size_t> colours;
    for (std::size_t t = 0; t < m.triangle_count(); ++t) {
        const std::uint8_t* c0 = &m.colors[std::size_t(m.indices[3 * t]) * 4];
        for (int k = 1; k < 3; ++k) CHECK(std::memcmp(c0, &m.colors[std::size_t(m.indices[3 * t + std::size_t(k)]) * 4], 4) == 0);
        ++colours[std::uint32_t(c0[0]) << 24 | std::uint32_t(c0[3])];
    }
    CHECK(colours[255u << 24 | 255u] == 3);
    CHECK(colours[128u] == 5);
    const Scene seq = trip(s, "drc", "lossless").scene;  // sequential: the points stay, as points no triangle uses
    CHECK(seq.meshes.at(0).vertex_count() == 12 + 1 + 2);
    const EncodeResult el = encode(s, "drc", [] { EncodeOptions o; o.variant = "lossless"; return o; }());
    CHECK(has_loss(el, "topology"));
    CHECK(!has_loss(el, "unreferenced-vertices"));
}

TEST_CASE("encode drc: a triangle that uses a point twice is kept (EdgeBreaker copies the point); unknown variants are refused") {
    Mesh m;
    m.positions = {0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0};  // vertex 3 equals vertex 1
    m.indices = {0, 1, 2, 0, 1, 1, 2, 1, 3};
    const Scene s = flat_scene({m});
    const Round r = trip(s, "drc", "edgebreaker");
    CHECK(r.scene.meshes.at(0).triangle_count() == 3);
    compare::CompareOptions o = exact_round_trip();
    o.expand_vertices = true;
    o.face_order = false;
    o.position = 1e-4;
    check_exact(s, r.scene, o);
    EncodeOptions bad;
    bad.variant = "kd-tree";
    try {
        encode(s, "drc", bad);
        CHECK(false);
    } catch (const EncodeError& e) {
        CHECK(e.code() == EncodeErrorCode::UnknownVariant);
    }
}

// --- CGR ----------------------------------------------------------------------------------------

namespace {

// A CGR decode of `m`: positions as they are, one group per colour run (gaps in the mesh colour), the mesh colour the
// first run's, read as a surface, named by the decoder.
Mesh cgr_form(Mesh m) {
    std::vector<FaceGroup> runs;
    std::uint32_t at = 0;
    for (const FaceGroup& g : m.groups) {
        if (g.first > at) runs.push_back({at, g.first - at, m.color});
        runs.push_back(g);
        at = g.first + g.count;
    }
    if (at < m.triangle_count()) runs.push_back({at, std::uint32_t(m.triangle_count()) - at, m.color});
    m.groups = runs;
    m.color = runs.front().color;
    m.kind = BodyKind::Surface;
    return m;
}

compare::CompareOptions cgr_exact() {
    compare::CompareOptions o = exact_round_trip();
    o.names = false;  // the decoder names a body "cgr @<offset>"
    return o;
}

// Byte at which the encoding of a geometry node's points stands (point count and normal count below 255).
std::uint8_t cgr_point_encoding(const OutputFile& f, std::size_t node) {
    const ByteView v(f.bytes.data(), f.bytes.size());
    const auto store = formats::catia::read_store(v);
    const auto stream = formats::catia::read_stream(v, store, *[&] {
        for (std::size_t i = 1; i < store.streams.size(); ++i)
            if (store.streams[i - 1].name == "SceneGraph") return &store.streams[i];
        return &store.streams[0];
    }());
    const auto bodies = formats::catia::decode_tessellation(ByteView(stream.data(), stream.size()), formats::catia::Generation::Cfv2);
    return stream.at(bodies.at(node).offset + 38 + 5);
}

}  // namespace

TEST_CASE("encode cgr: meshes, face colours with alpha, group boundaries, polylines and their colours round-trip exactly") {
    Mesh a = strip(6, 3, "a");
    a.groups = {{2, 3, {255, 0, 0, 255}}, {5, 2, {255, 0, 0, 255}}, {8, 4, {10, 20, 30, 40}}};  // a gap at 0..1 and at 7
    a.color = {1, 2, 3, 4};
    a.kind = BodyKind::Surface;
    Mesh b = soup(5, 9, "b");  // -0, denormals, 3.4e38
    b.kind = BodyKind::Surface;
    b.positions.insert(b.positions.end(), {7, 8, 9});  // a point no triangle uses
    const std::vector<Polyline> lines = {{{0, 0, 0, 1, 1, 1, 2, 0, 1}, {0, 0, 0, 255}}, {{5, 5, 5}, {0, 0, 0, 255}}, {{}, {9, 8, 7, 6}}, {{1, 2, 3, 4, 5, 6}, {9, 8, 7, 6}}};
    const Scene s = flat_scene({a, b}, lines);
    const Round r = trip(s, "cgr");
    CHECK(r.encoded.losses.size() == 1);  // the names
    CHECK(has_loss(r.encoded, "mesh-names"));
    CHECK(r.encoded.files.at(0).path == "model.cgr");
    const Scene want = flat_scene({cgr_form(a), cgr_form(b)}, lines);
    check_exact(want, r.scene, cgr_exact());
}

TEST_CASE("encode cgr: triangles are strips that keep order and first corners; points use the prefix table when it saves a word") {
    Mesh m = strip(40, 5, "");  // x repeats on both sides of the strip: prefix table
    Mesh raw = soup(4, 2, "");        // every x differs from the previous point's: raw floats
    for (std::size_t v = 1; v < raw.vertex_count(); ++v) raw.positions[3 * v] = float(v);
    raw.positions[3 * 1 + 1] = -0.0f;  // 0 and -0 are different words
    Mesh rotated = strip(3, 6, "");
    for (std::size_t t = 0; t < rotated.triangle_count(); t += 2) std::rotate(&rotated.indices[3 * t], &rotated.indices[3 * t + 1], &rotated.indices[3 * t + 3]);
    for (Mesh* x : {&m, &raw, &rotated}) x->kind = BodyKind::Surface;
    const Scene s = flat_scene({m, raw, rotated});
    const Round r = trip(s, "cgr");
    CHECK(r.encoded.losses.empty());
    check_exact(flat_scene({cgr_form(m), cgr_form(raw), cgr_form(rotated)}), r.scene, cgr_exact());
    const OutputFile& f = r.encoded.files.at(0);
    CHECK(cgr_point_encoding(f, 1) == 0);  // node 0 is the polyline node
    CHECK(cgr_point_encoding(f, 2) == 1);
    // 80 strip triangles as one strip: 82 one-byte references, not 240.
    const Scene one = flat_scene({m});
    const Scene alone = flat_scene({[&] { Mesh x = m; x.indices.resize(3); return x; }()});
    CHECK(encode(one, "cgr").files[0].bytes.size() - encode(alone, "cgr").files[0].bytes.size() < 79 * 3);
}

TEST_CASE("encode cgr: normal codes are those of the corpus grammar") {
    namespace t = formats::catia::tess;
    auto code = [](float x, float y, float z) { const float n[3] = {x, y, z}; return t::encode_normal(n); };
    CHECK(code(1, 0, 0).code == 6);
    CHECK(code(0, -1, 0).code == 9);
    CHECK(code(0, 0, -2).code == 11);
    CHECK(code(0, 0, 0).code == 10);  // no direction: +z
    const auto h = code(0.8660254f, 0.5f, 0);  // 30 degrees from x: 0.5 is 16383 (truncated), as in the corpus
    CHECK((h.code == 0 && h.a == 16383 && h.b == 0));
    const auto d = code(-0.6f, 0, -0.8f);
    CHECK((d.code == 5 && d.a == -19660 && d.b == 0));
    for (std::uint8_t c = 0; c < 12; ++c)  // every decoded code encodes to itself
        for (std::int16_t a : {std::int16_t(-23169), std::int16_t(-1), std::int16_t(0), std::int16_t(7), std::int16_t(23169)}) {
            const std::int16_t w[2] = {c < 6 ? a : std::int16_t(0), std::int16_t(c < 6 ? 11 : 0)};
            float n[3];
            t::decode_normal(c, w[0], w[1], n);
            const auto back = t::encode_normal(n);
            CHECK((back.code == c && back.a == w[0] && back.b == w[1]));
        }
}

TEST_CASE("encode cgr: what the format cannot hold is reported and modelled, never silent") {
    Mesh n = strip(2, 1, "named");
    n.normals.assign(n.positions.size(), 0.5f);
    n.kind = BodyKind::Solid;
    Mesh vc = strip(2, 2, "");
    for (std::size_t v = 0; v < vc.vertex_count(); ++v) vc.colors.insert(vc.colors.end(), {std::uint8_t(v), 0, 0, 255});
    vc.kind = BodyKind::Surface;
    Mesh degenerate = strip(2, 3, "");
    degenerate.indices[1] = degenerate.indices[0];  // and unmarked: read back as a surface
    Mesh bare;
    bare.positions = {1, 2, 3};
    Mesh cloud;
    cloud.topology = Topology::Points;
    cloud.positions = {4, 5, 6};
    Mesh nan = strip(1, 4, "");
    nan.positions[0] = std::numeric_limits<float>::quiet_NaN();
    nan.kind = BodyKind::Surface;
    Scene s = flat_scene({n, vc, degenerate, bare, cloud, nan}, {Polyline{{0, std::numeric_limits<float>::infinity(), 0}, {}}});
    s.unit_to_mm = 25.4;
    s.nodes[0].transform[12] = 3;  // a translation: coordinates are written in world space
    const EncodeResult e = encode(s, "cgr");
    for (const char* f : {"mesh-names", "normal-quantization", "body-kind", "vertex-colors", "degenerate-triangles", "unreferenced-vertices", "point-clouds", "non-finite", "units", "transforms"}) {
        CAPTURE(f);
        CHECK(has_loss(e, f));
    }
    CHECK(!has_loss(e, "groups"));
    CHECK(!has_loss(e, "normals"));
    const Scene back = trip(s, "cgr").scene;
    REQUIRE(back.meshes.size() == 4);
    CHECK(back.meshes[0].kind == BodyKind::Solid);
    REQUIRE(back.meshes[0].normals.size() == n.positions.size());
    CHECK(std::fabs(back.meshes[0].normals[0] - 0.57735f) < 1e-4f);  // 0.5 0.5 0.5 as a unit vector, x the largest (the first)
    CHECK(std::fabs(back.meshes[0].normals[1] - float(18918) / 32767) < 1e-7f);  // trunc(0.57735 * 32767)
    CHECK(back.meshes[1].kind == BodyKind::Surface);
    CHECK(back.meshes[1].normals.empty());
    CHECK(back.meshes[2].kind == BodyKind::Surface);
    CHECK(back.meshes[0].positions[0] == n.positions[0] + 3);
    CHECK(back.meshes[1].groups.size() == vc.triangle_count());  // every first corner has its own colour
    CHECK(back.meshes[1].groups[1].color.r == vc.colors[4 * vc.indices[3]]);
    CHECK(back.meshes[2].triangle_count() == degenerate.triangle_count() - 1);
    CHECK(back.meshes[3].positions[0] == 0.0f);  // NaN + 3 in world space, written as 0
    CHECK(back.meshes[3].positions[3] == nan.positions[3] + 3);
    REQUIRE(back.polylines.size() == 1);
    CHECK((back.polylines[0].points == std::vector<float>{0, 0, 0}));  // x is 0 * inf + 3 in world space: NaN
    EncodeOptions bad;
    bad.variant = "v6";
    try {
        encode(s, "cgr", bad);
        CHECK(false);
    } catch (const EncodeError& x) {
        CHECK(x.code() == EncodeErrorCode::UnknownVariant);
    }
}

TEST_CASE("encode cgr: the store has the containers, streams and order of the corpus CGRs; bytes do not depend on threads") {
    std::vector<Mesh> meshes;
    for (std::uint32_t k = 0; k < 40; ++k) meshes.push_back(strip(300 + k, k, ""));
    for (Mesh& m : meshes) m.kind = BodyKind::Surface;
    std::vector<Polyline> lines;
    for (std::uint8_t k = 0; k < 255; ++k)
        for (int twice = 0; twice < 2; ++twice) lines.push_back({{float(k), 0, 0, float(k), 1, float(twice)}, {k, 0, 0, 255}});
    const Scene s = flat_scene(meshes, lines);  // 255 colour runs, then 255 more: two polyline nodes
    lines.push_back({{1, 1, 1}, {1, 2, 3, 255}});
    const Scene more = flat_scene(meshes, lines);
    for (const Scene* x : {&s, &more}) {
        EncodeOptions one, six;
        one.threads = 1;
        six.threads = 6;
        const EncodeResult a = encode(*x, "cgr", one);
        CHECK(a.files[0].bytes == encode(*x, "cgr", six).files[0].bytes);
        const Round r = trip(*x, "cgr");
        CHECK(r.encoded.losses.empty());
        std::vector<Mesh> want;
        for (const Mesh& m : meshes) want.push_back(cgr_form(m));
        check_exact(flat_scene(want, x->polylines), r.scene, cgr_exact());
    }
    const EncodeResult encoded = encode(s, "cgr");
    const OutputFile& f = encoded.files[0];
    const ByteView v(f.bytes.data(), f.bytes.size());
    const auto store = formats::catia::read_store(v);
    std::vector<std::string> names;
    for (const auto& st : store.streams) names.push_back(st.name + "/" + std::to_string(st.id));
    const std::vector<std::string> corpus = {"MAIN/3", "Describe/5", "MainDataStream/6", "Header/8", "MainDataStream/9", "SceneGraph/11", "MainDataStream/12", "SurfacicReps/13"};
    CHECK(names == corpus);
    // The header record holds the bounding box of every point.
    const auto header = formats::catia::read_stream(v, store, *(store.find("Header") + 1));  // its MainDataStream
    REQUIRE(header.size() == 63);
    float box[6];
    std::memcpy(box, header.data() + 27, 24);
    CHECK(box[0] == 0.0f);
    CHECK(box[3] == 339.0f);
    CHECK(box[4] == 1.0f);
}

// --- 3D XML -------------------------------------------------------------------------------------------------------

namespace {

// A scene in the form the 3DXML decoder gives back: root "Product" over the reference "Product", which instances the
// reference "Part" twice (shared) and holds a representation of its own; meshes named after their files, groups tiling the
// triangles, normals, polylines of two colours.
Scene threedxml_scene() {
    Mesh a = strip(5, 3, "Part.3DRep");
    a.normals.assign(a.positions.size(), 0.0f);
    for (std::size_t i = 1; i < a.normals.size(); i += 3) a.normals[i] = -1.0f;
    a.color = {10, 20, 30, 40};
    a.groups = {{0, 4, {1, 2, 3, 255}}, {4, 3, {1, 2, 3, 255}}, {7, 3, {250, 0, 9, 128}}};
    Mesh b = soup(2, 8, "Part.3DRep");
    b.groups = {{0, 2, kDefaultColorForTests}};
    Mesh c = soup(1, 9, "Frame.3DRep");
    c.groups = {{0, 1, {5, 5, 5, 255}}};
    Scene s;
    s.meshes = {a, b, c};
    s.polylines = {{{0, 0, 0, 1, 2, 3}, {0, 0, 0, 255}}, {{}, {0, 0, 0, 255}}, {{4, 5, 6, 7, 8, 9, 1, 1, 1}, {9, 8, 7, 6}}};
    s.nodes.resize(7);
    s.nodes[0].name = "Product";
    s.nodes[0].children = {1};
    s.nodes[1].name = "Product";
    s.nodes[1].children = {2, 6, 4};
    s.nodes[2].name = "Part.1";
    s.nodes[2].transform = {0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 1.0 / 3.0, -2.5e-7, 1e10, 1};
    s.nodes[2].children = {3};
    s.nodes[3].name = "Part";
    s.nodes[3].children = {5};
    s.nodes[4].name = "Part.2";
    s.nodes[4].transform = {-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0.1, 0.2, 0.3, 1};
    s.nodes[4].children = {3};
    s.nodes[5].name = "Part_ReferenceRep";
    s.nodes[5].meshes = {0, 1};
    s.nodes[5].polylines = {0, 1, 2};
    s.nodes[6].name = "Frame & <rep>";
    s.nodes[6].meshes = {2};
    return s;
}

}  // namespace

TEST_CASE("encode 3dxml: a scene in decoder form (product structure, shared reference, names, matrices, colours, normals, polylines) round-trips exactly without loss") {
    const Scene s = threedxml_scene();
    const Round r = trip(s, "3dxml");
    CAPTURE(join([&] { std::vector<std::string> v; for (const Loss& l : r.encoded.losses) v.push_back(l.feature + ": " + l.detail); return v; }()));
    CHECK(r.encoded.losses.empty());
    REQUIRE(r.encoded.files.size() == 1);
    CHECK(r.encoded.files[0].path == "model.3dxml");
    check_exact(compare::renumbered(s), compare::renumbered(r.scene));
}

TEST_CASE("encode 3dxml: the archive has the corpus layout (representations, Manifest.xml, product structure) and valid XML") {
    const EncodeResult e = encode(threedxml_scene(), "3dxml");
    const auto& bytes = e.files[0].bytes;
    formats::ZipArchive zip(ByteView(bytes.data(), bytes.size()));
    const std::vector<std::string> names = zip.names();
    const std::vector<std::string> want = {"Part.3DRep", "Frame.3DRep", "Manifest.xml", "ProductStructure.3dxml"};
    CHECK(names == want);
    const auto manifest = zip.read("Manifest.xml");
    REQUIRE(manifest);
    xml::Document md(ByteView(manifest->data(), manifest->size()));
    CHECK(md.root().child("Root")->text == "ProductStructure.3dxml");
    const auto root = zip.read("ProductStructure.3dxml");
    REQUIRE(root);
    xml::Document d(ByteView(root->data(), root->size()));
    CHECK(d.root().child("Header")->child("SchemaVersion")->text == "4.3");
    const xml::Element* ps = d.root().child("ProductStructure");
    REQUIRE(ps);
    CHECK(ps->attr("root") == "1");
    std::map<std::string, int> count;
    for (const xml::Element* x : ps->children) {
        ++count[std::string(x->local())];
        if (x->local() == "ReferenceRep") {
            CHECK(x->attr("format") == "TESSELLATED");
            CHECK(x->attr("associatedFile").substr(0, 10) == "urn:3DXML:");
        }
        if (x->local() == "Instance3D") CHECK(x->child("RelativeMatrix") != nullptr);
    }
    CHECK(count["Reference3D"] == 2);
    CHECK(count["Instance3D"] == 2);
    CHECK(count["ReferenceRep"] == 2);
    CHECK(count["InstanceRep"] == 2);
    const auto rep = zip.read("Part.3DRep");
    REQUIRE(rep);
    xml::Document rd(ByteView(rep->data(), rep->size()));
    CHECK(rd.root().local() == "XMLRepresentation");
    CHECK(rd.root().child("Root")->attr("xsi:type") == "BagRepType");
}

TEST_CASE("encode 3dxml: bytes do not change between runs or thread counts") {
    const Scene s = threedxml_scene();
    EncodeOptions o1, o6;
    o1.threads = 1;
    o6.threads = 6;
    const auto a = encode(s, "3dxml", o1).files[0].bytes;
    CHECK(a == encode(s, "3dxml", o6).files[0].bytes);
    CHECK(a == encode(s, "3dxml", o1).files[0].bytes);
}

TEST_CASE("encode 3dxml uvr: binary representations in the corpus store layout; solid and surface bodies, colours and polylines come back") {
    Scene s = threedxml_scene();
    for (Mesh& m : s.meshes) {
        m.normals.clear();  // exact here; the normal code has its own case
        m.color = m.groups.empty() ? m.color : m.groups[0].color;
    }
    s.meshes[0].kind = BodyKind::Solid;
    s.meshes[1].kind = s.meshes[2].kind = BodyKind::Surface;
    EncodeOptions o;
    o.variant = "uvr";
    const EncodeResult e = encode(s, "3dxml", o);
    std::vector<std::string> features;
    for (const Loss& l : e.losses) features.push_back(l.feature);
    CAPTURE(join(features));
    CHECK((features == std::vector<std::string>{"mesh-names"}));
    const auto& bytes = e.files[0].bytes;
    const Scene back = decode(ByteView(bytes.data(), bytes.size()), "model.3dxml");
    compare::CompareOptions co = exact_round_trip();
    co.mesh_names = false;
    check_exact(compare::renumbered(s), compare::renumbered(back), co);
    formats::ZipArchive zip(ByteView(bytes.data(), bytes.size()));
    CHECK((zip.names() == std::vector<std::string>{"Part_ReferenceRep.3DRep", "Frame & _rep_.3DRep", "Manifest.xml", "ProductStructure.3dxml"}));
    const auto root = zip.read("ProductStructure.3dxml");
    REQUIRE(root);
    xml::Document d(ByteView(root->data(), root->size()));
    for (const xml::Element* x : d.root().child("ProductStructure")->children)
        if (x->local() == "ReferenceRep") CHECK((x->attr("format") == "UVR" && x->attr("version") == "1.0"));
    // The store (formats/catia/uvr_document.hpp): catalog split at 0x40 + 0x1c0, the corpus entries less SurfacicReps.
    const auto rep = zip.read("Part_ReferenceRep.3DRep");
    REQUIRE(rep);
    const std::vector<std::uint8_t> f(rep->begin(), rep->end());
    CHECK(std::memcmp(f.data(), "V5_CFV3\0", 8) == 0);
    const ByteView v(f.data(), f.size());
    const auto store = formats::catia::read_store(v);
    const auto* sk = store.find("Skeleton");
    REQUIRE(sk);
    CHECK(sk->segments.size() == 1);
    const auto stream = formats::catia::read_stream(v, store, *sk);
    CHECK(stream[0] == 0xa3);
    CHECK(load_le<std::uint32_t>(stream.data() + 2) + 2 == stream.size());
    const auto bodies = formats::catia::decode_tessellation(ByteView(stream.data(), stream.size()), formats::catia::Generation::Cfv3);
    std::size_t solid = 0, surface = 0;
    for (const auto& b : bodies) {
        if (b.faces.empty()) continue;
        const std::uint8_t lead = stream[b.offset - 1];
        for (const auto& fc : b.faces) CHECK((fc.flags & formats::catia::tess::kSolid) == (lead == 0x30 ? formats::catia::tess::kSolid : 0));
        (lead == 0x30 ? solid : surface) += 1;
    }
    CHECK(solid == 1);
    CHECK(surface == 1);
    CHECK(store.find("SurfacicReps") == nullptr);
}

TEST_CASE("encode 3dxml uvr: CFV3 fields — long strips split where a length outgrows its field, the bit stream runs across nodes, bytes do not depend on threads") {
    // A strip over 4 points (fields of 3 bits: lengths up to 7) of 20 triangles, then meshes of 300 and 70000 points
    // (references of 9 and 17 bits), several per representation.
    Mesh band;
    band.positions = {0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0};
    std::vector<std::uint32_t> refs;
    for (int k = 0; k < 22; ++k) refs.push_back(std::uint32_t(k % 4));
    for (std::size_t t = 0; t + 2 < refs.size(); ++t)
        if (t % 2 == 0) band.indices.insert(band.indices.end(), {refs[t], refs[t + 1], refs[t + 2]});
        else band.indices.insert(band.indices.end(), {refs[t + 1], refs[t], refs[t + 2]});
    band.kind = BodyKind::Solid;
    Mesh a = soup(100, 3, "a"), b = soup(23334, 5, "b");
    a.kind = b.kind = BodyKind::Surface;
    Scene s;
    s.meshes = {band, a, b, band};
    for (Mesh& m : s.meshes) m.groups = {{0, std::uint32_t(m.triangle_count()), {10, 20, 30, 200}}};
    s.polylines = {{{0, 0, 0, 1, 2, 3}, {1, 2, 3, 255}}};
    s.nodes.resize(3);
    s.nodes[0].name = s.nodes[1].name = "P";
    s.nodes[0].children = {1};
    s.nodes[1].children = {2};
    s.nodes[2].name = "r";
    s.nodes[2].meshes = {0, 1, 2, 3};
    s.nodes[2].polylines = {0};
    EncodeOptions o1, o6;
    o1.variant = o6.variant = "uvr";
    o1.threads = 1;
    o6.threads = 6;
    const EncodeResult e = encode(s, "3dxml", o1);
    CHECK(e.files[0].bytes == encode(s, "3dxml", o6).files[0].bytes);
    const auto& bytes = e.files[0].bytes;
    const Scene back = decode(ByteView(bytes.data(), bytes.size()), "x.3dxml");
    for (Mesh& m : s.meshes) m.color = m.groups[0].color;
    compare::CompareOptions co = exact_round_trip();
    co.mesh_names = false;
    check_exact(compare::renumbered(s), compare::renumbered(back), co);
    std::set<std::string> features;
    for (const Loss& l : e.losses) features.insert(l.feature);
    CHECK((features == std::set<std::string>{"mesh-names", "mesh-color"}));
}

TEST_CASE("encode 3dxml: non-finite coordinates are written as INF / NaN and read back") {
    Mesh m = soup(1, 2, "x.3DRep");
    m.positions[0] = std::numeric_limits<float>::infinity();
    m.positions[1] = -std::numeric_limits<float>::infinity();
    m.positions[2] = std::numeric_limits<float>::quiet_NaN();
    m.groups = {{0, 1, kDefaultColorForTests}};
    Scene s;
    s.meshes = {m};
    s.nodes.resize(3);
    s.nodes[0].name = s.nodes[1].name = "P";
    s.nodes[0].children = {1};
    s.nodes[1].children = {2};
    s.nodes[2].name = "r";
    s.nodes[2].meshes = {0};
    const Round r = trip(s, "3dxml");
    CHECK(r.encoded.losses.empty());
    check_exact(compare::renumbered(s), compare::renumbered(r.scene));
}
