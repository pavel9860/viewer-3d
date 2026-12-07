// Encoders: API, loss reporting, and round trips decode(encode(S)) == S on generated scenes.
//
// "Exact" means compare::differences with zero tolerance: every float bit-identical, colours, names, groups
// and the node tree equal. The scenes are in the canonical form of the decoder of each format
// (STL: three own vertices per triangle; OBJ: vertices in order of first use), so that equality is
// the right statement; other scenes are compared with expand_vertices (corner values).
#include <cmath>
#include <cstring>

#include "cadcore/compare.hpp"
#include "cadcore/decode.hpp"
#include "cadcore/encode.hpp"
#include "encode/round_trip.hpp"
#include "harness.hpp"

using namespace cadcore;

namespace {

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
    CHECK(encoders().size() == 4);
    for (const char* id : {"stl", "obj", "ply", "off"}) {
        const Encoder* e = find_encoder(id);
        REQUIRE(e != nullptr);
        CHECK(e->info().id == id);
        CHECK(find_encoder_for_extension(id) == e);
    }
    CHECK(find_encoder_for_extension("PLY") == find_encoder("ply"));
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
    for (const char* id : {"stl", "obj", "ply", "off"}) {
        const Round r = trip(s, id);
        CAPTURE(id);
        CHECK(std::fabs(measure(r.scene).signed_volume - 1.0 / 6.0) < 1e-6);
        CHECK(match_triangles(tris, world_triangles(r.scene), 1e-6).identical());
    }
}
