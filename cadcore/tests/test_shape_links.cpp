// CATProduct shape links (CGR documents), glTF normals and texture coordinates, normals in the display file. All inputs are built here.
#include <cmath>
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>

#include "cadcore/decode.hpp"
#include "cadcore/stats.hpp"
#include "cadcore/viewmesh.hpp"
#ifdef CADCORE_HAS_ENCODE
#include "cadcore/encode.hpp"
#endif
#include "formats/catia/document.hpp"
#include "harness.hpp"

using namespace cadcore;
namespace cat = cadcore::formats::catia;

namespace {

cat::Uuid id_of(std::uint8_t session, unsigned counter) {
    cat::Uuid u{};
    for (int i = 0; i < 8; ++i) u[std::size_t(i)] = std::uint8_t(session + i);
    u[12] = std::uint8_t(counter & 255);
    u[13] = std::uint8_t(counter >> 8);
    return u;
}

std::string base64(const std::vector<std::uint8_t>& b) {
    static const char* k = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string o;
    for (std::size_t i = 0; i < b.size(); i += 3) {
        const std::uint32_t v = std::uint32_t(b[i]) << 16 | (i + 1 < b.size() ? std::uint32_t(b[i + 1]) << 8 : 0) | (i + 2 < b.size() ? b[i + 2] : 0u);
        o += k[v >> 18 & 63]; o += k[v >> 12 & 63];
        o += i + 1 < b.size() ? k[v >> 6 & 63] : '='; o += i + 2 < b.size() ? k[v & 63] : '=';
    }
    return o;
}

template <class T> void put(std::vector<std::uint8_t>& b, T v) {
    std::uint8_t t[sizeof v];
    std::memcpy(t, &v, sizeof v);
    b.insert(b.end(), t, t + sizeof v);
}

// One triangle; NORMAL as `ncomp` (5126 float, 5120 normalized byte), TEXCOORD_0 as `ucomp` (5126, 5123 normalized ushort, 5121 normalized ubyte).
Scene gltf(int ncomp, int ucomp, bool with_uv = true, bool with_normal = true) {
    std::vector<std::uint8_t> b;
    for (float f : {0.f, 0.f, 0.f, 1.f, 0.f, 0.f, 0.f, 1.f, 0.f}) put(b, f);              // 0..36 positions
    std::size_t noff = b.size();
    if (ncomp == 5126) for (float f : {0.f, 0.f, 1.f, 0.f, 0.f, 1.f, 0.f, 0.f, 1.f}) put(b, f);
    else { for (int8_t c : {0, 0, 127, 0, 0, 127, 0, 0, 127}) put(b, c); put(b, std::int8_t(0)); put(b, std::int8_t(0)); put(b, std::int8_t(0)); }
    while (b.size() % 4) b.push_back(0);
    std::size_t uoff = b.size();
    if (ucomp == 5126) for (float f : {0.f, 0.f, 1.f, 0.f, 0.f, 0.5f}) put(b, f);
    else if (ucomp == 5123) for (std::uint16_t c : {0, 0, 65535, 0, 0, 32768}) put(b, c);
    else { for (std::uint8_t c : {0, 0, 255, 0, 0, 128}) put(b, c); put(b, std::uint8_t(0)); put(b, std::uint8_t(0)); }
    std::string j = R"({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0)";
    if (with_normal) j += R"(,"NORMAL":1)";
    if (with_uv) j += R"(,"TEXCOORD_0":2)";
    j += R"(}}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},)";
    j += R"({"bufferView":1,"componentType":)" + std::to_string(ncomp) + (ncomp == 5126 ? "" : R"(,"normalized":true)") + R"(,"count":3,"type":"VEC3"},)";
    j += R"({"bufferView":2,"componentType":)" + std::to_string(ucomp) + (ucomp == 5126 ? "" : R"(,"normalized":true)") + R"(,"count":3,"type":"VEC2"}],)";
    j += R"("bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":)" + std::to_string(noff) + R"(,"byteLength":)" + std::to_string(uoff - noff) +
         R"(},{"buffer":0,"byteOffset":)" + std::to_string(uoff) + R"(,"byteLength":)" + std::to_string(b.size() - uoff) + R"(}],"buffers":[{"byteLength":)" + std::to_string(b.size()) +
         R"(,"uri":"data:application/octet-stream;base64,)" + base64(b) + R"("}]})";
    return decode(ByteView(reinterpret_cast<const std::uint8_t*>(j.data()), j.size()), "t.gltf");
}

// Length of the NRM stream of the first chunk of a KINS2 file.
std::uint32_t nrm_length(const std::vector<std::uint8_t>& f) {
    auto u = [&](std::size_t o) { std::uint32_t v; std::memcpy(&v, &f[o], 4); return v; };
    const std::uint32_t n = u(84);
    for (std::uint32_t i = 0; i < n; ++i) {
        const std::size_t e = 92 + 32 * i;
        if (std::memcmp(&f[e], "CHNK", 4) == 0) return u(u(e + 12) + 4 + 4);
    }
    return 0xffffffffu;
}

}  // namespace

TEST_CASE("glTF: NORMAL and TEXCOORD_0 reach the scene in every component type") {
    for (const int nc : {5126, 5120})
        for (const int uc : {5126, 5123, 5121}) {
            CAPTURE(nc);
            CAPTURE(uc);
            const Scene s = gltf(nc, uc);
            REQUIRE(s.meshes.size() == 1);
            const Mesh& m = s.meshes[0];
            REQUIRE(m.normals.size() == 9);
            REQUIRE(m.uvs.size() == 6);
            for (int v = 0; v < 3; ++v) {
                CHECK(std::fabs(m.normals[std::size_t(v) * 3 + 2] - 1.0f) < 1e-6f);
                CHECK(m.normals[std::size_t(v) * 3] == 0.0f);
            }
            CHECK(std::fabs(m.uvs[2] - 1.0f) < 1e-6f);
            CHECK(std::fabs(m.uvs[5] - 0.5f) < 0.005f);
        }
}

TEST_CASE("glTF: a primitive without NORMAL or TEXCOORD_0 has neither") {
    const Scene s = gltf(5126, 5126, false, false);
    CHECK(s.meshes.at(0).normals.empty());
    CHECK(s.meshes.at(0).uvs.empty());
    CHECK(!s.meshes.at(0).has_normals());
}

TEST_CASE("glTF: texture coordinates are part of the scene hash, their absence leaves it") {
    Scene a = gltf(5126, 5126), b = a;
    CHECK(scene_hash(a) == scene_hash(b));
    b.meshes[0].uvs[0] += 0.25f;
    CHECK(scene_hash(a) != scene_hash(b));
    b.meshes[0].uvs.clear();
    Scene c = b;
    CHECK(scene_hash(b) == scene_hash(c));
}

TEST_CASE("display file: file normals are written, none are invented") {
    const ViewMesh with = view_mesh(gltf(5126, 5126));
    const ViewMesh without = view_mesh(gltf(5126, 5126, true, false));
    CHECK(nrm_length(with.bytes) > 0);
    CHECK(nrm_length(with.bytes) != 0xffffffffu);
    CHECK(nrm_length(without.bytes) == 0);
}

TEST_CASE("shape links: CGRs of the product's session in counter order take the link indices in order") {
    const cat::Uuid self = id_of(10, 200);
    std::vector<cat::ShapeCgr> cgrs = {{id_of(10, 102), "c.cgr"}, {id_of(10, 100), "a.cgr"}, {id_of(10, 101), "b.cgr"}, {id_of(50, 100), "other.cgr"}};
    std::string why;
    auto m = cat::match_shape_links({6, 7, 8}, self, cgrs, why);
    REQUIRE(m.size() == 3);
    CHECK(m.at(6) == "a.cgr");
    CHECK(m.at(7) == "b.cgr");
    CHECK(m.at(8) == "c.cgr");
    // a count mismatch, a gap in the links and a gap in the counters are reported, not guessed
    CHECK(cat::match_shape_links({6, 7}, self, cgrs, why).empty());
    CHECK(!why.empty());
    CHECK(cat::match_shape_links({6, 8, 9}, self, cgrs, why).empty());
    cgrs[0].id = id_of(10, 150);
    CHECK(cat::match_shape_links({6, 7, 8}, self, cgrs, why).empty());
    CHECK(cat::match_shape_links({6}, id_of(99, 1), cgrs, why).empty());
    CHECK(why.find("no CGR") != std::string::npos);
}

#ifdef CADCORE_HAS_ENCODE
TEST_CASE("CGR root storage id: read from the catalog of an encoded CGR") {
    Scene s = gltf(5126, 5126);
    const auto bytes = encode(s, "cgr").files.at(0).bytes;
    const auto id = cat::root_storage_id(ByteView(bytes.data(), bytes.size()));
    REQUIRE(id.has_value());
    CHECK(cat::root_storage_id(ByteView(bytes.data(), 16)) == std::nullopt);
}
#endif
