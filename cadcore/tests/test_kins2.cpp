// The display file writer against the vectors shared with the Rust writer (kernel/meshio/tests/kins2_vectors.rs): the same input
// gives the same bytes. Normals, edges and further levels are written by the Rust side only, so the vectors have none.
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iterator>
#include <sstream>
#include <string>
#include <vector>

#include "cadcore/kins2.hpp"
#include "harness.hpp"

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
        } else if (l.rfind("tree ", 0) == 0) {
            tree = l.substr(5);
        }
    }
    return kins2_bytes(part, tree, faces);
}

TEST_CASE("kins2: the writer's bytes are the vectors shared with the Rust writer") {
    for (const char* name : {"tri", "grid", "empty"}) {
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
