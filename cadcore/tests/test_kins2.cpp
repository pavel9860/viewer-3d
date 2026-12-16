// The display file writer against the vectors shared with the Rust writer (kernel/meshio/tests/kins2_vectors.rs): the same input
// gives the same bytes. Edges and further levels are written by the Rust side only; the vector `normals` has per-corner normals.
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iterator>
#include <sstream>
#include <string>
#include <vector>

#include "cadcore/kins2.hpp"
#include "cadcore/scene.hpp"
#include "cadcore/viewmesh.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"
#include "cadcore/decode.hpp"

using namespace cadcore;

static std::vector<std::uint8_t> slurp(const std::string& path) {
    std::ifstream f(path, std::ios::binary);
    return std::vector<std::uint8_t>(std::istreambuf_iterator<char>(f), std::istreambuf_iterator<char>());
}

// `p x y z`, `t a b c face`, `tree JSON`
static std::vector<std::uint8_t> encode_vector(const std::string& text) {
    KinsPart part;
    std::string tree;
    std::uint32_t faces = 0;
    std::istringstream in(text);
    for (std::string l; std::getline(in, l);) {
        if (l.rfind("p ", 0) == 0) {
            float x, y, z;
            std::sscanf(l.c_str() + 2, "%f %f %f", &x, &y, &z);
            part.pos.insert(part.pos.end(), {x, y, z});
        } else if (l.rfind("t ", 0) == 0) {
            unsigned a, b, c, f;
            std::sscanf(l.c_str() + 2, "%u %u %u %u", &a, &b, &c, &f);
            part.tri.insert(part.tri.end(), {a, b, c});
            part.face.push_back(f);
            faces = std::max(faces, f + 1);
        } else if (l.rfind("n ", 0) == 0) {
            float v[9];
            std::sscanf(l.c_str() + 2, "%f %f %f %f %f %f %f %f %f", v, v + 1, v + 2, v + 3, v + 4, v + 5, v + 6, v + 7, v + 8);
            part.nrm.insert(part.nrm.end(), v, v + 9);
        } else if (l.rfind("tree ", 0) == 0) {
            tree = l.substr(5);
        }
    }
    return kins2_bytes(part, tree, faces);
}

TEST_CASE("kins2: the writer's bytes are the vectors shared with the Rust writer") {
    for (const char* name : {"tri", "grid", "empty", "normals"}) {
        CAPTURE(name);
        const std::string base = std::string(KINS2_VECTORS_DIR) + "/" + name;
        const auto in = slurp(base + ".in"), want = slurp(base + ".kin2");
        REQUIRE(!in.empty());
        REQUIRE(!want.empty());
        const auto got = encode_vector(std::string(in.begin(), in.end()));
        CHECK(got.size() == want.size());
        CHECK(got == want);
    }
}

TEST_CASE("kins2: the declared quantization is the file's header") {
    KinsPart part;
    part.pos = {0, 0, 0, 1, 0, 0, 0, 1, 0};
    part.tri = {0, 1, 2};
    part.face = {0};
    const auto b = kins2_bytes(part, "", 1);
    auto u = [&](std::size_t o) { return std::uint32_t(b[o]) | std::uint32_t(b[o + 1]) << 8 | std::uint32_t(b[o + 2]) << 16 | std::uint32_t(b[o + 3]) << 24; };
    CHECK(std::string(b.begin(), b.begin() + 4) == "KIN2");
    CHECK(u(4) == 2);
    CHECK(u(24) == kKinsQuantBits);
    CHECK(u(28) == kKinsNormalBits);
    CHECK(kKinsQuantBits == 16);   // the Rust side declares the same numbers (kcore::kins2); the vectors would differ otherwise
}

// ---- parts shown from their exact B-rep: the triangles the page meshes (kernel/cgmir) are attached to the scene

TEST_CASE("brep parts: attached triangles join the part's node, drop its loss warning and reach the display file") {
    Scene s;
    s.format = "catproduct";
    s.nodes.resize(3);
    s.nodes[0].children = {1, 2};
    s.warnings = {"a.CATPart: exact B-rep only; decode with decode_brep", "b.CATPart: exact B-rep only; decode with decode_brep", "other note"};
    s.brep_parts.push_back({1, s.warnings[0], {1, 2, 3}});
    s.brep_parts.push_back({2, s.warnings[1], {4}});
    const std::vector<float> pos = {0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0};
    s.attach_brep_mesh(0, pos, {0, 1, 2, 2, 1, 3}, {1, 1});
    CHECK(s.meshes.size() == 1);
    CHECK(s.nodes[1].meshes == std::vector<std::uint32_t>{0});
    CHECK(s.nodes[2].meshes.empty());
    CHECK(s.meshes[0].groups.size() == 2);
    CHECK(s.brep_parts[0].ir.empty());
    REQUIRE(s.warnings.size() == 2);
    CHECK(s.warnings[0].rfind("b.CATPart", 0) == 0);   // only the attached part's warning went
    const ViewMesh v = view_mesh(s);
    CHECK(v.triangles == 2);
    CHECK(v.instances == 1);
}

TEST_CASE("brep parts: a flat scene gets a root and the mesh") {
    Scene s;
    s.format = "catpart";
    s.warnings = {"exact B-rep only; decode with decode_brep"};
    s.brep_parts.push_back({kNoNode, s.warnings[0], {1}});
    s.attach_brep_mesh(0, {0, 0, 0, 1, 0, 0, 0, 1, 0}, {0, 1, 2}, {1});
    CHECK(s.warnings.empty());
    REQUIRE(s.nodes.size() == 1);
    CHECK(s.nodes[0].meshes.size() == 1);
    CHECK(view_mesh(s).triangles == 1);
}

TEST_CASE("brep parts: a CATPart without stored tessellation hands over its exact B-rep only when asked (corpus)") {
    for (const char* key : {"catpart.brep_only.1", "catpart.brep_only.2"}) {
        CAPTURE(key);
        const auto bytes = testsupport::read_file(testsupport::local(key));
        DecodeOptions o;
        o.threads = 1;
        const Scene plain = decode(ByteView(bytes.data(), bytes.size()), "x.CATPart", o);
        CHECK(plain.meshes.empty());
        CHECK(plain.brep_parts.empty());
        CHECK(plain.warnings.size() == 1);
        o.exact_brep = true;
        const Scene s = decode(ByteView(bytes.data(), bytes.size()), "x.CATPart", o);
        CHECK(s.meshes.empty());                       // meshing is the caller's
        REQUIRE(s.brep_parts.size() == 1);
        CHECK(s.brep_parts[0].node == kNoNode);
        CHECK(s.brep_parts[0].ir.size() > 16);
        CHECK(s.brep_parts[0].warning == s.warnings[0]);
    }
}
