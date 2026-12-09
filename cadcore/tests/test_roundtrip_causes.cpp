// One byte-built case per cause of a corpus round-trip failure found in the encoders, the decoders and the comparator
// (see roundtrip_corpus.cpp): each case fails without its fix. Built when the encoder API exists.
#ifdef CADCORE_HAS_ENCODE

#include <chrono>
#include <cmath>
#include <cstring>
#include <limits>
#include <tuple>
#ifdef __linux__
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

#include "cadcore/compare.hpp"
#include "cadcore/decode.hpp"
#include "cadcore/encode.hpp"
#include "cadcore/traverse.hpp"
#include "harness.hpp"
#include "support/encode_adapter.hpp"
#include "support/loss_model.hpp"
#include "support/roundtrip.hpp"

using namespace cadcore;
using namespace testsupport::rt;

namespace {

Scene decode_text(const std::string& text, const std::string& name, DecodeOptions opt = {}) {
    return decode(ByteView(reinterpret_cast<const std::uint8_t*>(text.data()), text.size()), name, opt);
}

void be32(std::vector<std::uint8_t>& out, std::uint32_t v) {
    for (int s = 24; s >= 0; s -= 8) out.push_back(std::uint8_t(v >> s));
}
void bef(std::vector<std::uint8_t>& out, float f) {
    std::uint32_t v;
    std::memcpy(&v, &f, 4);
    be32(out, v);
}

Mesh triangle(float z = 0.0f) {
    Mesh m;
    m.positions = {0, 0, z, 1, 0, z, 0, 1, z};
    m.indices = {0, 1, 2};
    return m;
}

Scene flat(std::vector<Mesh> meshes, std::vector<Polyline> lines = {}) {
    Scene s;
    s.meshes = std::move(meshes);
    s.polylines = std::move(lines);
    s.make_flat_root();
    return s;
}

const Pair& pair_named(const std::vector<Pair>& pairs, const std::string& name) {
    for (const Pair& p : pairs)
        if (p.name == name) return p;
    static const Pair none;
    CHECK(false);
    return none;
}

bool has_feature(const EncodeResult& r, const std::string& feature) {
    for (const Loss& l : r.losses)
        if (l.feature == feature) return true;
    return false;
}

}  // namespace

// --- comparator --------------------------------------------------------------------------------------------

TEST_CASE("cause: flatten reverses the winding of a mirrored instance, as the encoders write it") {
    Scene s = flat({triangle()});
    s.nodes[0].transform = {-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};
    const Scene f = compare::flatten(s);
    REQUIRE(f.meshes.size() == 1);
    CHECK((f.meshes[0].indices == std::vector<std::uint32_t>{0, 2, 1}));
    // and the encoder's file reads back as the same flattened scene
    const EncodeResult e = encode(s, "ply");
    DecodeOptions opt;
    const Scene back = decode(ByteView(e.files[0].bytes.data(), e.files[0].bytes.size()), "m.ply", opt);
    CHECK(e.losses.size() >= 1);  // the transform is reported; the winding is not a loss
    CHECK(compare::differences(f, compare::flatten(back), compare::options_for(compare::capability_of("ply", "ascii"))).empty());
}

TEST_CASE("cause: flatten under the identity keeps non-finite coordinates (0 * inf is not 0)") {
    Mesh m = triangle();
    m.positions[0] = -std::numeric_limits<float>::infinity();
    const Scene f = compare::flatten(flat({m}));
    CHECK(std::isinf(f.meshes[0].positions[0]));
    CHECK(f.meshes[0].positions[1] == 0.0f);
}

TEST_CASE("cause: nodes are visited parents first and children in order") {
    Scene s;
    s.nodes.resize(4);
    s.nodes[0].children = {1, 2};
    s.nodes[1].children = {3};
    s.nodes[0].name = "a";
    s.nodes[1].name = "b";
    s.nodes[2].name = "c";
    s.nodes[3].name = "d";
    std::string order;
    for_each_node(s, [&](const Node& n, const Matrix4&) { order += n.name; });
    CHECK(order == "abdc");
}

TEST_CASE("cause: exact triangle matching counts duplicates, ignores the start corner, keeps orientation, never matches NaN") {
    const WorldTriangle t = {0, 0, 0, 1, 0, 0, 0, 1, 0};
    const WorldTriangle rotated = {1, 0, 0, 0, 1, 0, 0, 0, 0};
    const WorldTriangle reversed = {0, 0, 0, 0, 1, 0, 1, 0, 0};
    CHECK(match_triangles({t, t, t}, {rotated, t, rotated}, 0).identical());
    const MatchReport two_of_three = match_triangles({t, t, t}, {t, t}, 0);
    CHECK(two_of_three.unmatched_a == 1);
    CHECK(two_of_three.unmatched_b == 0);
    CHECK(!match_triangles({t}, {reversed}, 0).identical());
    WorldTriangle nan = t;
    nan[4] = std::numeric_limits<double>::quiet_NaN();
    const MatchReport r = match_triangles({nan}, {nan}, 0);
    CHECK(r.unmatched_a == 1);
    CHECK(r.unmatched_b == 1);
    // many identical triangles (instances of one part): linear, not quadratic, in their count
    const auto t0 = std::chrono::steady_clock::now();
    const std::vector<WorldTriangle> many(60000, t);
    CHECK(match_triangles(many, many, 0).identical());
    CHECK(std::chrono::steady_clock::now() - t0 < std::chrono::seconds(5));
    const MatchReport pts = match_points({{1, 2, 3}, {1, 2, 3}, {4, 5, 6}}, {{4, 5, 6}, {1, 2, 3}}, 0);
    CHECK(pts.unmatched_a == 1);
    CHECK(pts.unmatched_b == 0);
}

TEST_CASE("cause: a reported loss exempts exactly what it names, and only a loss the source really has") {
    const std::vector<Pair> pairs = encoder_pairs();
    const Pair& ply = pair_named(pairs, "ply/ascii");
    const Pair& stl = pair_named(pairs, "stl/binary");
    // a wrapped encoder: the scene the real encoder sees is changed by `edit`, and `losses` are what it reports
    auto tampered = [](const Pair& base, std::function<void(Scene&)> edit, std::vector<std::string> losses) {
        Pair p = base;
        p.encode = [base, edit, losses](const Scene& in, unsigned threads) {
            Scene copy = in;
            edit(copy);
            Encoded e = base.encode(copy, threads);
            e.losses = losses;
            return e;
        };
        return p;
    };
    // one mesh with normals and vertex colours, one without either: PLY gives the second ones of 0 0 0 and its mesh colour
    Mesh a = triangle(), b = triangle(1.0f);
    a.normals = {0, 0, 1, 0, 0, 1, 0, 0, 1};
    a.colors = {9, 9, 9, 255, 8, 8, 8, 255, 7, 7, 7, 255};
    const Scene mixed = flat({a, b});
    CHECK(run_pair(ply, mixed, 1).ok());  // the real encoder reports normals and vertex colours, and the model accounts for both
    // reporting "normals" while also dropping the colours: only the normals are exempt
    const Outcome both = run_pair(tampered(ply, [](Scene& s) { s.meshes[0].colors.clear(); }, {"normals: x"}), mixed, 1);
    CHECK(both.stage == "preserved");
    // a loss the source does not have
    const Outcome unreal = run_pair(tampered(ply, [](Scene&) {}, {"units: x"}), flat({triangle()}), 1);
    CHECK(unreal.stage == "losses");
    // the quantisation of binary STL colours is the format's: other colours fail although "color-precision" is reported
    Mesh c = triangle();
    c.color = {10, 20, 30, 255};
    c.groups = {{0, 1, {13, 100, 200, 255}}};
    const Scene coloured = flat({c});
    CHECK(run_pair(stl, coloured, 1).ok());
    const Outcome coarse = run_pair(tampered(stl, [](Scene& s) { s.meshes[0].groups[0].color = {255, 0, 0, 255}; }, {"color-precision: x"}), coloured, 1);
    CHECK(coarse.stage == "preserved");
    // a loss the format may report but no model knows (the report cannot be checked)
    CHECK(run_pair(tampered(ply, [](Scene&) {}, {"line-color: x"}), coloured, 1).stage == "losses");
}

// --- decoders ------------------------------------------------------------------------------------------

TEST_CASE("cause: OFF reads normals and colours per vertex, ASCII and binary, and folds one colour run into Mesh::color") {
    const Scene a = decode_text("CNOFF\n3 1 0\n0 0 0 0 0 1 1 0 0 1\n1 0 0 0 0 1 0 1 0 0.5\n0 1 0 0 0 1 0 0 1 1\n3 0 1 2 0 1 0\n", "a.off");
    REQUIRE(a.meshes.size() == 1);
    CHECK(a.meshes[0].normals.size() == 9);
    CHECK(a.meshes[0].normals[2] == 1.0f);
    CHECK((a.meshes[0].colors == std::vector<std::uint8_t>{255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255}));
    CHECK(a.meshes[0].groups.empty());
    CHECK((a.meshes[0].color == Color{0, 255, 0, 255}));

    std::vector<std::uint8_t> b;
    const std::string head = "CNOFF BINARY\n";
    b.insert(b.end(), head.begin(), head.end());
    for (std::uint32_t v : {3u, 1u, 0u}) be32(b, v);
    for (int i = 0; i < 3; ++i) {
        for (float f : {float(i), 0.0f, 0.0f}) bef(b, f);
        for (float f : {0.0f, 0.0f, 1.0f}) bef(b, f);
        for (float f : {1.0f, 0.5f, 0.0f, 1.0f}) bef(b, f);
    }
    be32(b, 3);
    for (std::uint32_t v : {0u, 1u, 2u}) be32(b, v);
    be32(b, 4);
    for (float f : {0.0f, 1.0f, 0.0f, 1.0f}) bef(b, f);
    const Scene s = decode(ByteView(b.data(), b.size()), "b.off");
    REQUIRE(s.meshes.size() == 1);
    CHECK(s.meshes[0].normals.size() == 9);
    CHECK((s.meshes[0].colors == std::vector<std::uint8_t>{255, 128, 0, 255, 255, 128, 0, 255, 255, 128, 0, 255}));
    CHECK(s.meshes[0].groups.empty());  // as in ASCII: one coloured run is the mesh colour
    CHECK((s.meshes[0].color == Color{0, 255, 0, 255}));
}

TEST_CASE("cause: an OFF file without faces is a point cloud") {
    const Scene a = decode_text("OFF\n2 0 0\n1 2 3\n4 5 6\n", "p.off");
    REQUIRE(a.meshes.size() == 1);
    CHECK(a.meshes[0].topology == Topology::Points);
    CHECK(a.meshes[0].vertex_count() == 2);
}

TEST_CASE("cause: PLY vertices that only end edges belong to the polylines, not to the mesh or the point cloud") {
    const std::string head = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n";
    // faces use vertices 0-2; the edge 0-3 ends at vertex 3, which no face uses
    const Scene a = decode_text(head + "element face 1\nproperty list uchar uint vertex_indices\nelement edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 0\n1 0 0\n0 1 0\n5 5 5\n3 0 1 2\n0 3\n", "a.ply");
    REQUIRE(a.meshes.size() == 1);
    CHECK(a.meshes[0].vertex_count() == 3);
    CHECK(a.meshes[0].topology == Topology::Triangles);
    REQUIRE(a.polylines.size() == 1);
    CHECK((a.polylines[0].points == std::vector<float>{0, 0, 0, 5, 5, 5}));
    // no faces: the edge's vertices are not points, the others are
    const Scene b = decode_text(head + "element edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 0\n1 0 0\n0 1 0\n5 5 5\n0 3\n", "b.ply");
    REQUIRE(b.meshes.size() == 1);
    CHECK(b.meshes[0].topology == Topology::Points);
    CHECK((b.meshes[0].positions == std::vector<float>{1, 0, 0, 0, 1, 0}));
    CHECK(b.polylines.size() == 1);
    // edges only: no mesh at all
    const Scene c = decode_text("ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\nelement edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 0\n1 1 1\n0 1\n", "c.ply");
    CHECK(c.meshes.empty());
    CHECK(c.polylines.size() == 1);
}

TEST_CASE("cause: a PLY header whose lines end in a lone CR (old Mac software) is read") {
    const Scene a = decode_text("ply\rformat ascii 1.0\relement vertex 3\rproperty float x\rproperty float y\rproperty float z\relement face 1\rproperty list uchar uint vertex_indices\rend_header\r0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n", "cr.ply");
    REQUIRE(a.meshes.size() == 1);
    CHECK(a.meshes[0].triangle_count() == 1);
}

TEST_CASE("cause: OBJ polyline colours are the material of the l statements; a file without vertices is an empty scene") {
    DecodeOptions opt;
    opt.load_resource = [](std::string_view path) -> std::optional<std::vector<std::uint8_t>> {
        if (path != "m.mtl") return std::nullopt;
        const std::string t = "newmtl red\nKd 1 0 0\nd 0.5\nnewmtl blue\nKd 0 0 1\n";
        return std::vector<std::uint8_t>(t.begin(), t.end());
    };
    const Scene s = decode_text("mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 2 0 0\nl 1 2\nusemtl red\nl 2 3\nusemtl blue\nl 1 3\n", "l.obj", opt);
    REQUIRE(s.polylines.size() == 3);
    CHECK((s.polylines[0].color == Color{0, 0, 0, 255}));
    CHECK((s.polylines[1].color == Color{255, 0, 0, 128}));
    CHECK((s.polylines[2].color == Color{0, 0, 255, 255}));
    const Scene e = decode_text("# nothing\n", "e.obj");
    CHECK(e.meshes.empty());
    CHECK(e.polylines.empty());
}

TEST_CASE("cause: an ASCII STL of very many solids decodes in little memory (no reservation per solid of the size of the whole text)") {
#ifdef __linux__
    // In a child with 1 GiB of address space: a reservation of (text size / 200) facets for each of the 40000 solids would need ~30 GiB.
    std::string text;
    for (int i = 0; i < 40000; ++i) text += "solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid s\n";
    const pid_t child = fork();
    REQUIRE(child >= 0);
    if (child == 0) {
        const rlimit lim{1u << 30, 1u << 30};
        int code = 2;
        if (setrlimit(RLIMIT_AS, &lim) == 0) {
            try {
                const Scene s = decode_text(text, "many.stl");
                code = s.meshes.size() == 40000 && s.meshes[39999].triangle_count() == 1 ? 0 : 1;
            } catch (...) {
                code = 3;
            }
        }
        _exit(code);
    }
    int status = 0;
    waitpid(child, &status, 0);
    CHECK(WIFEXITED(status));
    CHECK(WEXITSTATUS(status) == 0);
#endif
}

TEST_CASE("cause: a DXF without drawable entities says so; a block that is never inserted draws nothing") {
    const Scene a = decode_text("0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n", "a.dxf");
    CHECK(a.meshes.empty());
    CHECK(a.warnings.empty());
    REQUIRE(!a.notes.empty());
    CHECK(a.notes.back().find("no drawable entity") != std::string::npos);
    // a block definition holding a line, without an INSERT of it
    const Scene b = decode_text("0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n30\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n", "b.dxf");
    CHECK(b.polylines.empty());
    const Scene c = decode_text("0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n30\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nB\n8\n0\n10\n0\n20\n0\n30\n0\n0\nENDSEC\n0\nEOF\n", "c.dxf");
    CHECK(c.polylines.size() == 1);  // inserted: drawn
}

TEST_CASE("cause: binary STL facet colours are face groups") {
    std::vector<std::uint8_t> f(84 + 2 * 50, 0);
    f[80] = 2;
    const float tri[9] = {0, 0, 0, 1, 0, 0, 0, 1, 0};
    for (int t = 0; t < 2; ++t) std::memcpy(f.data() + 84 + 50 * t + 12, tri, 36);
    f[84 + 48] = 0x1F;  // facet 0: bit 15 set (a valid colour, VisCAM), blue 31
    f[84 + 49] = 0x80;
    // facet 1: bit 15 clear: the default colour
    const Scene s = decode(ByteView(f.data(), f.size()), "c.stl");
    REQUIRE(s.meshes.size() == 1);
    CHECK(s.meshes[0].colors.empty());
    REQUIRE(s.meshes[0].groups.size() == 2);
    CHECK((s.meshes[0].groups[0].color == Color{0, 0, 255, 255}));
    CHECK((s.meshes[0].groups[1].color == Color{200, 200, 200, 255}));
}

// --- encoders --------------------------------------------------------------------------------------------

TEST_CASE("cause: STL reports what it cannot hold: vertex colours, zero normals, point clouds") {
    Mesh m = triangle();
    m.colors = {1, 2, 3, 255, 1, 2, 3, 255, 1, 2, 3, 255};
    m.normals.assign(9, 0.0f);
    Mesh p;
    p.topology = Topology::Points;
    p.positions = {1, 2, 3};
    const Scene s = flat({m, p});
    for (const char* v : {"binary", "ascii"}) {
        const EncodeResult r = encode(s, "stl", {v, "m"});
        CAPTURE(v);
        CHECK(has_feature(r, "normals"));
        CHECK(has_feature(r, "point-clouds"));
    }
    CHECK(has_feature(encode(s, "stl", {"binary", "m"}), "vertex-colors"));
    CHECK(has_feature(encode(s, "stl", {"ascii", "m"}), "colors"));
    // non-zero normals are stored
    Mesh n = triangle();
    n.normals = {0, 0, 1, 0, 0, 1, 0, 0, 1};
    CHECK(!has_feature(encode(flat({n}), "stl"), "normals"));
}

TEST_CASE("cause: encoders report the decode warnings of the scene and meshes without vertices") {
    Scene s = flat({triangle(), Mesh()});
    s.warnings.push_back("text is not rendered");
    for (const char* id : {"stl", "obj", "ply", "off"}) {
        const EncodeResult r = encode(s, id);
        CAPTURE(id);
        CHECK(has_feature(r, "warnings"));
        CHECK(has_feature(r, "empty-meshes"));
    }
}

TEST_CASE("cause: OBJ stores no normals for points, writes a mesh without triangles as points, never writes an empty file") {
    Mesh p;
    p.topology = Topology::Points;
    p.positions = {1, 2, 3};
    p.normals = {0, 0, 1};
    Mesh bare;
    bare.positions = {4, 5, 6};
    const EncodeResult r = encode(flat({p, bare}), "obj");
    CHECK(has_feature(r, "point-normals"));
    CHECK(has_feature(r, "topology"));
    const EncodeResult none = encode(flat({}), "obj");
    CHECK(!none.files[0].bytes.empty());
    const Scene back = decode(ByteView(none.files[0].bytes.data(), none.files[0].bytes.size()), "model.obj");
    CHECK(back.meshes.empty());
}

TEST_CASE("cause: PLY and OFF report vertex colours that meshes without them are given") {
    Mesh a = triangle(), b = triangle(1.0f);
    a.colors = {1, 2, 3, 255, 1, 2, 3, 255, 1, 2, 3, 255};
    for (const char* id : {"ply", "off"}) {
        const EncodeResult r = encode(flat({a, b}), id);
        CAPTURE(id);
        CHECK(has_feature(r, "vertex-colors"));
    }
}

TEST_CASE("cause: every encoder variant writes a scene without geometry, and the file decodes to the same") {
    Scene empty;
    empty.make_flat_root();
    Scene only_warning = empty;
    only_warning.warnings.push_back("not decoded");
    for (const Pair& p : encoder_pairs())
        for (const Scene* s : {&empty, &only_warning}) {
            CAPTURE(p.name);
            const Outcome o = run_pair(p, *s, 1);
            const std::string what = o.describe();
            CAPTURE(what);
            CHECK(o.ok());
        }
}

TEST_CASE("cause: PLY edges never end at a point of a point cloud") {
    Mesh p;
    p.topology = Topology::Points;
    p.positions = {0, 0, 0, 1, 1, 1};
    Polyline l;
    l.points = {0, 0, 0, 2, 2, 2};  // starts at a point of the cloud
    const Scene s = flat({p}, {l});
    const EncodeResult e = encode(s, "ply", {"ascii", "m"});
    const Scene back = decode(ByteView(e.files[0].bytes.data(), e.files[0].bytes.size()), "m.ply");
    REQUIRE(back.meshes.size() == 1);
    CHECK(back.meshes[0].vertex_count() == 2);  // both points are still points
    REQUIRE(back.polylines.size() == 1);
    CHECK((back.polylines[0].points == l.points));
}


TEST_CASE("cause: 3DXML uvr reports and models every loss of binary representations (kinds, names, mesh colour, normals, degenerate and non-finite, an empty representation)") {
    Scene s;
    Mesh solid = triangle();
    solid.kind = BodyKind::Solid;
    solid.name = "solid";
    solid.normals = {0.6f, 0.8f, 0.0f, 0, 0, 1, 0.1f, 0.2f, 0.3f, 0, 0, 0};
    solid.positions.insert(solid.positions.end(), {5, 5, 5});           // a point no triangle uses: kept (its zero normal reads back as +z)
    solid.indices.insert(solid.indices.end(), {0, 0, 1, 2, 1, 0});     // one degenerate triangle
    solid.groups = {{0, 1, {9, 8, 7, 255}}};                            // a gap in the mesh colour after it
    Mesh open = triangle(1);
    open.positions[4] = std::numeric_limits<float>::quiet_NaN();
    Mesh flat = triangle(2);
    flat.indices = {0, 1, 1};                                           // every triangle degenerate: not written
    s.meshes = {solid, open, flat};
    s.polylines = {{{0, 0, 0, std::numeric_limits<float>::infinity(), 1, 1}, {1, 2, 3, 128}}};
    s.nodes.resize(6);
    s.nodes[0].name = "product";
    s.nodes[0].children = {1};
    s.nodes[1].name = "product";
    s.nodes[1].children = {2, 3, 4, 5};
    s.nodes[2].name = "a";
    s.nodes[2].meshes = {0, 1};
    s.nodes[2].polylines = {0};
    s.nodes[3].name = "b";
    s.nodes[3].meshes = {2};                                            // left without geometry: the decoder warns
    s.nodes[4].name = "c";
    s.nodes[5].name = "d";
    s.nodes[5].meshes = {1};
    const Outcome o = run_pair(pair_named(encoder_pairs(), "3dxml/uvr"), s);
    const std::string what = o.describe();
    CAPTURE(what);
    CHECK(o.ok());
    for (const char* f : {"body-kind", "mesh-names", "mesh-color", "normal-quantization", "degenerate-triangles", "unreferenced-vertices", "non-finite", "groups", "mesh-instancing"}) {
        CAPTURE(f);
        bool seen = false;
        for (const std::string& l : o.losses) seen |= l.compare(0, std::string(f).size() + 1, std::string(f) + ":") == 0;
        CHECK(seen);
    }
    for (const char* f : {"mesh-file-names", "warnings"}) {
        CAPTURE(f);
        for (const std::string& l : o.losses) CHECK(l.compare(0, std::string(f).size() + 1, std::string(f) + ":") != 0);
    }
    std::string problem;
    for (const auto& [id, variant, f] : std::vector<std::tuple<std::string, std::string, std::string>>{
             {"3mf", "", "mesh-color"}, {"3dxml", "xml", "mesh-color"}, {"3dxml", "", "mesh-color"}, {"3dxml", "uvr", "mesh-file-names"}, {"gltf", "", "degenerate-triangles"}}) {
        problem.clear();
        testsupport::rt::apply_losses(s, id, variant, {f}, problem);
        CAPTURE(id);
        CAPTURE(f);
        CHECK(!problem.empty());
    }
}

TEST_CASE("cause: 3DXML uvr decodes what it encodes for a product in decoder form with only the decoder's mesh names") {
    Scene s;
    s.meshes = {triangle(), triangle(3)};
    s.meshes[0].groups = {{0, 1, {1, 2, 3, 4}}};
    s.meshes[0].color = {1, 2, 3, 4};
    s.meshes[0].kind = BodyKind::Solid;
    s.meshes[1].groups = {{0, 1, {5, 6, 7, 255}}};
    s.meshes[1].color = {5, 6, 7, 255};
    s.meshes[1].kind = BodyKind::Surface;
    s.nodes.resize(3);
    s.nodes[0].name = s.nodes[1].name = "product";
    s.nodes[0].children = {1};
    s.nodes[1].children = {2};
    s.nodes[2].name = "part rep";
    s.nodes[2].meshes = {0, 1};
    const Outcome o = run_pair(pair_named(encoder_pairs(), "3dxml/uvr"), s);
    const std::string what = o.describe();
    CAPTURE(what);
    CHECK(o.ok());
    CHECK(o.losses.empty());
}

#endif

// --- glTF ---------------------------------------------------------------------------------------------------

namespace {

Scene gltf_awkward() {
    Mesh a = triangle(), b = triangle(1.0f), c;
    a.name = "a";
    b.name = "b";
    a.color = {1, 2, 3, 255};
    a.groups = {{0, 1, {9, 9, 9, 255}}};                 // one group: read back as the mesh colour
    b.normals = {0, 0, 1, 0, 0, 1, 0, 0, 1};
    b.colors = {1, 1, 1, 255, 2, 2, 2, 200, 3, 3, 3, 255};
    c.topology = Topology::Points;
    c.positions = {1, 2, 3};
    Polyline lone;
    lone.points = {1, 2, 3};                              // one point: no line strip
    Scene s;
    s.meshes = {a, b, c, Mesh{}, triangle(2.0f)};         // 3: empty, 4: unreferenced
    s.polylines = {lone};
    s.nodes.resize(5);
    s.nodes[0].name = "product";
    s.nodes[0].transform = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 5, 0, 0, 1};
    s.nodes[0].meshes = {0};                              // the root holds geometry
    s.nodes[0].children = {1, 2};
    s.nodes[1].name = "x";
    s.nodes[1].meshes = {1, 2, 3};                        // two names in one node, an empty mesh
    s.nodes[1].children = {3};
    s.nodes[1].properties = {{"a", "b"}};
    s.nodes[2].meshes = {0};
    s.nodes[2].polylines = {0};
    s.nodes[2].children = {3};                            // node 3 has two parents
    s.nodes[3].name = std::string("bad \xFF utf8");
    s.nodes[3].transform = {2, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};  // sheared: not a glTF matrix
    s.nodes[3].meshes = {1};
    s.nodes[4].meshes = {};                               // unreachable
    return s;
}

}  // namespace

TEST_CASE("cause: glTF reports and models every structural loss (root, shared nodes, matrices, names, empty and unreferenced meshes)") {
    const std::vector<Pair> pairs = encoder_pairs();
    Scene s = gltf_awkward();
    s.meshes[1].positions[3] = std::numeric_limits<float>::infinity();
    for (const char* name : {"gltf/gltf", "gltf/glb"}) {
        const Pair& p = pair_named(pairs, name);
        const Outcome o = run_pair(p, s, 1);
        const std::string what = o.describe();
        CAPTURE(name);
        CAPTURE(what);
        CHECK(o.ok());
        for (const char* f : {"root-node", "shared-nodes", "node-matrix", "mesh-name-sharing", "name-encoding", "empty-meshes", "unreferenced-meshes", "polylines",
                              "groups", "node-properties", "non-finite"}) {
            CAPTURE(f);
            bool seen = false;
            for (const std::string& l : o.losses) seen |= l.compare(0, std::string(f).size() + 1, std::string(f) + ":") == 0;
            CHECK(seen);
        }
    }
}

TEST_CASE("cause: glTF decodes what it encodes for a plain tree without any loss") {
    Scene s;
    s.meshes = {triangle()};
    s.nodes.resize(2);
    s.nodes[0].name = "root";
    s.nodes[0].children = {1};
    s.nodes[1].name = "part";
    s.nodes[1].meshes = {0};
    for (const char* name : {"gltf/gltf", "gltf/glb"}) {
        const Outcome o = run_pair(pair_named(encoder_pairs(), name), s);
        CHECK(o.ok());
        CHECK(o.losses.empty());
    }
}

// --- 3MF ----------------------------------------------------------------------------------------------------------

TEST_CASE("cause: 3MF reports and models every structural loss (root, mesh nodes, empty nodes, unnamed meshes, degenerate triangles, shared nodes, matrices, names)") {
    Scene s = gltf_awkward();
    s.meshes[1].positions[3] = std::numeric_limits<float>::infinity();
    s.meshes[0].indices.insert(s.meshes[0].indices.end(), {1, 1, 2});
    s.meshes[0].groups = {{0, 1, {9, 9, 9, 255}}, {1, 1, {9, 9, 9, 255}}};
    s.meshes[1].name.clear();
    s.nodes[3].transform[3] = 0.25;   // not affine
    const Outcome o = run_pair(pair_named(encoder_pairs(), "3mf"), s);
    const std::string what = o.describe();
    CAPTURE(what);
    CHECK(o.ok());
    for (const char* f : {"root-node", "shared-nodes", "node-matrix", "mesh-nodes", "name-encoding", "empty-meshes", "unreferenced-meshes", "polylines", "groups",
                          "node-properties", "non-finite", "point-clouds", "unnamed-meshes", "degenerate-triangles", "normals", "vertex-colors"}) {
        CAPTURE(f);
        bool seen = false;
        for (const std::string& l : o.losses) seen |= l.compare(0, std::string(f).size() + 1, std::string(f) + ":") == 0;
        CHECK(seen);
    }
}

TEST_CASE("cause: 3MF decodes what it encodes for a plain tree without any loss, and loss keys of 3MF are refused for other formats") {
    Scene s;
    s.meshes = {triangle()};
    s.meshes[0].name = "part";
    s.nodes.resize(2);
    s.nodes[0].name = "build";
    s.nodes[0].children = {1};
    s.nodes[1].name = "part";
    s.nodes[1].meshes = {0};
    const Outcome o = run_pair(pair_named(encoder_pairs(), "3mf"), s);
    CHECK(o.ok());
    CHECK(o.losses.empty());
    std::string problem;
    for (const char* f : {"empty-nodes", "mesh-nodes", "unnamed-meshes", "degenerate-triangles"}) {
        problem.clear();
        testsupport::rt::apply_losses(s, "ply", "ascii", {f}, problem);
        CAPTURE(f);
        CHECK(!problem.empty());
    }
}

// --- DXF ----------------------------------------------------------------------------------------------------------

namespace {

Scene dxf_awkward() {
    Scene s = gltf_awkward();
    s.meshes[1].positions[3] = std::numeric_limits<float>::infinity();
    s.meshes[0].groups = {{0, 1, {9, 9, 9, 255}}};
    s.meshes[2].name = "cloud";
    s.meshes[2].color = {4, 5, 6, 255};
    s.meshes.push_back(triangle(3.0f));                         // 5: shares the name of mesh 0 in another block
    s.meshes.back().name = "a";
    s.meshes.back().kind = BodyKind::Solid;
    s.nodes.push_back({});                                      // 5: same name and content as 2 but another transform: an instance
    s.nodes[5] = s.nodes[2];
    s.nodes[5].transform[12] = 4;
    s.nodes[0].children.push_back(5);
    s.nodes.push_back({});                                      // 6: a case-insensitive name clash with node 1
    s.nodes[6].name = "X";
    s.nodes[6].meshes = {5};
    s.nodes[0].children.push_back(6);
    s.nodes[3].transform = {0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 3, 4, 5, 1};   // a rotation, storable
    s.nodes[4].meshes = {};
    s.polylines.push_back({{0, 0, 0, 1, 1, 1}, {1, 2, 3, 100}});
    s.nodes[2].polylines = {0, 1};
    return s;
}

}  // namespace

TEST_CASE("cause: DXF reports and models every structural loss (root, mesh nodes, node blocks, equal blocks, names, collisions, point colours, matrices)") {
    const std::vector<Pair> pairs = encoder_pairs();
    Scene s = dxf_awkward();
    s.nodes[2].transform = {1, 0, 0, 0, 0.5, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};   // sheared: no INSERT
    for (const char* name : {"dxf/ascii", "dxf/binary"}) {
        const Outcome o = run_pair(pair_named(pairs, name), s, 1);
        const std::string what = o.describe();
        CAPTURE(name);
        CAPTURE(what);
        CHECK(o.ok());
        for (const char* f : {"root-node", "node-matrix", "mesh-nodes", "node-blocks", "name-encoding", "name-collisions", "point-colors", "point-mesh-names", "empty-meshes",
                              "polylines", "groups", "node-properties", "non-finite", "normals", "vertex-colors", "body-kind", "equal-blocks", "unreferenced-meshes"}) {
            CAPTURE(f);
            bool seen = false;
            for (const std::string& l : o.losses) seen |= l.compare(0, std::string(f).size() + 1, std::string(f) + ":") == 0;
            CHECK(seen);
        }
    }
}

TEST_CASE("cause: DXF decodes what it encodes for a tree in decoder form without any loss, and its loss keys are refused for other formats") {
    Scene s;
    s.meshes = {triangle()};
    s.meshes[0].name = "part";
    s.meshes[0].kind = BodyKind::Surface;
    s.nodes.resize(3);
    s.nodes[0].name = "Model space";
    s.nodes[0].children = {1};
    s.nodes[1].name = "part";
    s.nodes[1].transform[12] = 2;
    s.nodes[1].children = {2};
    s.nodes[2].name = "part";
    s.nodes[2].meshes = {0};
    for (const char* name : {"dxf/ascii", "dxf/binary"}) {
        const Outcome o = run_pair(pair_named(encoder_pairs(), name), s);
        CHECK(o.ok());
        CHECK(o.losses.empty());
    }
    std::string problem;
    for (const char* f : {"node-blocks", "equal-blocks", "name-collisions", "point-colors", "point-mesh-names"}) {
        problem.clear();
        testsupport::rt::apply_losses(s, "3mf", "", {f}, problem);
        CAPTURE(f);
        CHECK(!problem.empty());
    }
}

// --- 3D XML -------------------------------------------------------------------------------------------------------

TEST_CASE("cause: 3DXML reports and models every structural loss (root, reference nodes, shared nodes, instancing, file names, matrices, names)") {
    Scene s = gltf_awkward();
    s.meshes[1].positions[3] = std::numeric_limits<float>::infinity();   // written as INF: no loss
    s.meshes[0].indices.insert(s.meshes[0].indices.end(), {1, 1, 2});    // degenerate: kept
    s.nodes[2].transform[3] = 0.25;                                      // not affine
    s.nodes[3].transform = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 7, 0, 0, 1};  // an instance under two parents
    const Outcome o = run_pair(pair_named(encoder_pairs(), "3dxml/xml"), s);
    const std::string what = o.describe();
    CAPTURE(what);
    CHECK(o.ok());
    for (const char* f : {"root-node", "reference-nodes", "shared-nodes", "mesh-instancing", "mesh-file-names", "node-matrix", "name-encoding", "empty-meshes",
                          "unreferenced-meshes", "groups", "node-properties", "point-clouds", "vertex-colors"}) {
        CAPTURE(f);
        bool seen = false;
        for (const std::string& l : o.losses) seen |= l.compare(0, std::string(f).size() + 1, std::string(f) + ":") == 0;
        CHECK(seen);
    }
    for (const char* f : {"non-finite", "degenerate-triangles", "normals", "polylines"}) {
        CAPTURE(f);
        for (const std::string& l : o.losses) CHECK(l.compare(0, std::string(f).size() + 1, std::string(f) + ":") != 0);
    }
}

TEST_CASE("cause: 3DXML decodes what it encodes for a product in decoder form without any loss, and its loss keys are refused for other formats") {
    Scene s;
    s.meshes = {triangle()};
    s.meshes[0].name = "part.3DRep";
    s.meshes[0].groups = {{0, 1, {1, 2, 3, 4}}};
    s.nodes.resize(5);
    s.nodes[0].name = "product";
    s.nodes[0].children = {1};
    s.nodes[1].name = "product";
    s.nodes[1].children = {2};
    s.nodes[2].name = "part.1";
    s.nodes[2].transform[12] = 2;
    s.nodes[2].children = {3};
    s.nodes[3].name = "part";
    s.nodes[3].children = {4};
    s.nodes[4].name = "part rep";
    s.nodes[4].meshes = {0};
    const Outcome o = run_pair(pair_named(encoder_pairs(), "3dxml/xml"), s);
    const std::string what = o.describe();
    CAPTURE(what);
    CHECK(o.ok());
    CHECK(o.losses.empty());
    std::string problem;
    for (const char* f : {"reference-nodes", "mesh-file-names"}) {
        problem.clear();
        testsupport::rt::apply_losses(s, "3mf", "", {f}, problem);
        CAPTURE(f);
        CHECK(!problem.empty());
    }
}
