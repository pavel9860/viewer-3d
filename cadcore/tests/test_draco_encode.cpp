// Draco encoder (codec level): the entropy coders against their decoders, and decode(encode(mesh)) corner by corner
// for meshes of every connectivity kind (open, closed, several components, non-manifold, repeated points) in every
// form the encoder writes. Quantized values are checked against the dequantization of the documented quantizer.
#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <map>
#include <string>
#include <vector>

#include "codec/draco.hpp"
#include "codec/draco/bitstream.hpp"
#include "codec/draco/octahedron.hpp"
#include "codec/draco/quantization.hpp"
#include "codec/draco/writer.hpp"
#include "codec/draco_encode.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"

using namespace cadcore;
using namespace cadcore::codec::draco;
using DMesh = cadcore::codec::draco::Mesh;

namespace {

std::uint32_t lcg(std::uint32_t& s) {
    s = s * 1664525u + 1013904223u;
    return s >> 8;
}

Stream stream_of(const std::vector<std::uint8_t>& b) {
    Stream s(b.data(), b.size());
    s.ver = version(2, 2);
    return s;
}

struct Geometry {
    std::vector<float> positions, normals;
    std::vector<std::uint8_t> colors;
    std::vector<std::uint32_t> faces;
    std::uint32_t points() const { return std::uint32_t(positions.size() / 3); }
};

// A k x k grid of quads (open surface with a boundary), positions with a random height, normals and colours per point.
Geometry grid(int k, std::uint32_t seed) {
    Geometry g;
    std::uint32_t s = seed;
    for (int y = 0; y <= k; ++y)
        for (int x = 0; x <= k; ++x) {
            g.positions.insert(g.positions.end(), {float(x) * 0.5f, float(y) * 0.25f, float(lcg(s) % 1000) / 997.0f});
            const float n[3] = {float(int(lcg(s) % 200) - 100), float(int(lcg(s) % 200) - 100), 50.0f};
            const float len = std::sqrt(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
            g.normals.insert(g.normals.end(), {n[0] / len, n[1] / len, n[2] / len});
            g.colors.insert(g.colors.end(), {std::uint8_t(lcg(s)), std::uint8_t(lcg(s)), std::uint8_t(x * 9), 255});
        }
    auto id = [&](int x, int y) { return std::uint32_t(y * (k + 1) + x); };
    for (int y = 0; y < k; ++y)
        for (int x = 0; x < k; ++x) g.faces.insert(g.faces.end(), {id(x, y), id(x + 1, y), id(x + 1, y + 1), id(x, y), id(x + 1, y + 1), id(x, y + 1)});
    return g;
}

// A closed surface: the octahedron subdivided once (interior start faces, no boundary).
Geometry sphere() {
    Geometry g;
    const float v[6][3] = {{1, 0, 0}, {-1, 0, 0}, {0, 1, 0}, {0, -1, 0}, {0, 0, 1}, {0, 0, -1}};
    for (auto& p : v) g.positions.insert(g.positions.end(), p, p + 3);
    const std::uint32_t f[8][3] = {{0, 2, 4}, {2, 1, 4}, {1, 3, 4}, {3, 0, 4}, {2, 0, 5}, {1, 2, 5}, {3, 1, 5}, {0, 3, 5}};
    std::map<std::pair<std::uint32_t, std::uint32_t>, std::uint32_t> mid;
    auto midpoint = [&](std::uint32_t a, std::uint32_t b) {
        const auto key = std::minmax(a, b);
        if (auto it = mid.find(key); it != mid.end()) return it->second;
        for (int k = 0; k < 3; ++k) g.positions.push_back((g.positions[a * 3 + std::uint32_t(k)] + g.positions[b * 3 + std::uint32_t(k)]) / 2);
        return mid[key] = g.points() - 1;
    };
    for (auto& t : f) {
        const std::uint32_t ab = midpoint(t[0], t[1]), bc = midpoint(t[1], t[2]), ca = midpoint(t[2], t[0]);
        g.faces.insert(g.faces.end(), {t[0], ab, ca, ab, t[1], bc, ca, bc, t[2], ab, bc, ca});
    }
    return g;
}

// Non-manifold content: three faces on one edge, a bowtie vertex, a face with reversed orientation, two copies of one
// face, an isolated triangle, and an unreferenced point.
Geometry non_manifold() {
    Geometry g;
    for (int i = 0; i < 14; ++i) g.positions.insert(g.positions.end(), {float(i % 4), float(i / 4), float(i % 3) * 0.5f});
    g.faces = {0, 1, 2, 1, 0, 3, 0, 1, 4,  // three faces on edge 0-1
               2, 5, 6, 2, 7, 8,           // bowtie at 2
               5, 7, 2,                    // reversed against its neighbours
               9, 10, 11, 9, 10, 11,       // a face twice
               3, 4, 12};                  // point 13 is used by no face
    return g;
}

struct Corner {
    std::array<float, 3> p{}, n{};
    std::array<float, 4> c{};
};

// Corner values of a decoded mesh in decoded face order.
std::vector<Corner> corners_of(const DMesh& m) {
    const Attribute* pos = nullptr;
    const Attribute* nrm = nullptr;
    const Attribute* col = nullptr;
    for (const Attribute& a : m.attributes) (a.type == 0 ? pos : a.type == 1 ? nrm : col) = &a;
    std::vector<Corner> out;
    auto point = [&](std::uint32_t p) {
        Corner c;
        for (int k = 0; k < 3; ++k) c.p[std::size_t(k)] = pos->values[p * 3 + std::uint32_t(k)];
        if (nrm)
            for (int k = 0; k < 3; ++k) c.n[std::size_t(k)] = nrm->values[p * 3 + std::uint32_t(k)];
        if (col)
            for (int k = 0; k < 4; ++k) c.c[std::size_t(k)] = col->values[p * 4 + std::uint32_t(k)];
        return c;
    };
    if (m.faces.empty())
        for (std::uint32_t p = 0; p < m.num_points; ++p) out.push_back(point(p));
    for (std::uint32_t p : m.faces) out.push_back(point(p));
    return out;
}

// What the decoder must return for input point p: quantized values dequantized as documented.
Corner expected(const Geometry& g, std::uint32_t p, const EncodeSettings& st, const Quantization& q) {
    Corner c;
    for (int k = 0; k < 3; ++k) c.p[std::size_t(k)] = st.position_bits ? q.value(q.quantize(g.positions[p * 3 + std::uint32_t(k)], k), k) : g.positions[p * 3 + std::uint32_t(k)];
    if (!g.normals.empty()) {
        if (st.normal_bits) {
            Octahedron oct;
            oct.set_bits(st.normal_bits);
            std::int32_t s, t;
            oct.from_vector(&g.normals[p * 3], s, t);
            oct.to_unit_vector(s, t, c.n.data());
        } else {
            for (int k = 0; k < 3; ++k) c.n[std::size_t(k)] = g.normals[p * 3 + std::uint32_t(k)];
        }
    }
    if (!g.colors.empty())
        for (int k = 0; k < 4; ++k) c.c[std::size_t(k)] = float(double(g.colors[p * 4 + std::uint32_t(k)]) * (1.0 / 255));
    return c;
}

bool same(const Corner& a, const Corner& b) { return a.p == b.p && a.n == b.n && a.c == b.c; }

// Encodes, decodes and checks every corner (EdgeBreaker: through the reported face order); returns the stream size.
std::size_t check_cycle(const Geometry& g, const EncodeSettings& st, const char* what) {
    CAPTURE(what);
    CAPTURE(st.position_bits);
    CAPTURE(int(st.method));
    EncodeInput in;
    in.num_points = g.points();
    in.positions = g.positions.data();
    in.normals = g.normals.empty() ? nullptr : g.normals.data();
    in.colors = g.colors.empty() ? nullptr : g.colors.data();
    in.faces = g.faces;
    EncodeInfo info;
    std::vector<std::uint8_t> bytes;
    REQUIRE_NOTHROW(bytes = encode(in, st, &info));
    DMesh m;
    REQUIRE_NOTHROW(m = decode(ByteView(bytes.data(), bytes.size())));
    // The quantizer the encoder used: fitted to the points it stores (EdgeBreaker: the points of faces).
    std::vector<char> used(g.points(), g.faces.empty() || st.method == Method::Sequential);
    for (std::uint32_t p : g.faces) used[p] = 1;
    std::vector<float> stored;
    for (std::uint32_t p = 0; p < g.points(); ++p)
        if (used[p]) stored.insert(stored.end(), &g.positions[p * 3], &g.positions[p * 3] + 3);
    const Quantization q = Quantization::fit(stored.data(), stored.size() / 3, 3, st.position_bits ? st.position_bits : 1);
    const std::vector<Corner> got = corners_of(m);
    std::vector<std::uint32_t> want_points;
    if (g.faces.empty()) {
        for (std::uint32_t p = 0; p < g.points(); ++p) want_points.push_back(p);
    } else if (st.method == Method::EdgeBreaker) {
        REQUIRE(info.face_source.size() == g.faces.size() / 3);
        for (std::size_t f = 0; f < info.face_source.size(); ++f)
            for (std::uint32_t k = 0; k < 3; ++k) want_points.push_back(g.faces[info.face_source[f] * 3 + (info.face_rotation[f] + k) % 3]);
        std::vector<std::uint32_t> sorted = info.face_source;
        std::sort(sorted.begin(), sorted.end());
        for (std::size_t f = 0; f < sorted.size(); ++f) CHECK(sorted[f] == f);  // every face once
    } else {
        want_points = g.faces;
        CHECK(m.num_points == g.points());  // sequential keeps every point
    }
    REQUIRE(got.size() == want_points.size());
    std::size_t bad = 0;
    for (std::size_t i = 0; i < got.size(); ++i) bad += !same(got[i], expected(g, want_points[i], st, q));
    CHECK(bad == 0);
    return bytes.size();
}

const EncodeSettings kForms[] = {{Method::EdgeBreaker, 0, 0}, {Method::EdgeBreaker, 16, 12}, {Method::EdgeBreaker, 11, 8},
                                 {Method::Sequential, 0, 0},  {Method::Sequential, 16, 12}};

}  // namespace

TEST_CASE("draco encode: rANS symbols (raw and tagged) and rABS bits decode to what was written") {
    std::uint32_t seed = 7;
    for (const std::uint32_t max : {1u, 2u, 200u, (1u << 17) + 5, (1u << 18) - 1, 1u << 18, 0xFFFFFFFFu})
        for (int nc : {1, 3}) {
            CAPTURE(max);
            CAPTURE(nc);
            std::vector<std::uint32_t> v(3000);
            for (std::size_t i = 0; i < v.size(); ++i) v[i] = i % 7 == 0 ? max : std::uint32_t(lcg(seed) % (std::uint64_t(max) + 1) / (i % 3 + 1));
            Writer w;
            encode_symbols(w, v.data(), v.size(), nc);
            w.u8(0xAB);  // what follows must be found where the symbols end
            Stream s = stream_of(w.out);
            std::vector<std::uint32_t> got(v.size());
            REQUIRE_NOTHROW(decode_symbols(s, std::uint32_t(got.size()), nc, got.data()));
            CHECK(got == v);
            CHECK(s.u8() == 0xAB);
        }
    for (int zeros_in_100 : {0, 1, 50, 99, 100}) {
        BitEncoder enc;
        std::vector<bool> bits;
        for (int i = 0; i < 5000; ++i) bits.push_back(int(lcg(seed) % 100) >= zeros_in_100);
        for (bool b : bits) enc.add(b);
        Writer w;
        enc.finish(w);
        Stream s = stream_of(w.out);
        BitDecoder dec;
        dec.start(s);
        std::size_t wrong = 0;
        for (bool b : bits) wrong += dec.next() != b;
        CHECK(wrong == 0);
        CHECK(s.remaining() == 0);
    }
}

TEST_CASE("draco encode: octahedral quantization of a decoded normal gives it back; zero and non-finite vectors become +x") {
    Octahedron oct;
    oct.set_bits(12);
    std::uint32_t seed = 3;
    for (int i = 0; i < 20000; ++i) {
        const float v[3] = {float(int(lcg(seed) % 2001) - 1000), float(int(lcg(seed) % 2001) - 1000), float(int(lcg(seed) % 2001) - 1000)};
        std::int32_t s, t, s2, t2;
        oct.from_vector(v, s, t);
        float u[3], u2[3];
        oct.to_unit_vector(s, t, u);
        oct.from_vector(u, s2, t2);
        oct.to_unit_vector(s2, t2, u2);
        CHECK(std::memcmp(u, u2, sizeof u) == 0);
    }
    for (const std::array<float, 3> v : {std::array<float, 3>{0, 0, 0}, std::array<float, 3>{NAN, 0, 0}}) {
        std::int32_t s, t;
        float u[3];
        oct.from_vector(v.data(), s, t);
        oct.to_unit_vector(s, t, u);
        CHECK(u[0] > 0.999f);
    }
}

TEST_CASE("draco encode: every form decodes to the input corners (grid, sphere, non-manifold, point cloud)") {
    const Geometry g = grid(12, 1), ball = sphere(), nm = non_manifold();
    Geometry cloud = grid(5, 2);
    cloud.faces.clear();
    for (const EncodeSettings& st : kForms) {
        check_cycle(g, st, "grid");
        check_cycle(ball, st, "sphere");
        check_cycle(nm, st, "non-manifold");
        check_cycle(cloud, st, "point cloud");
        Geometry one;
        one.positions = {0, 0, 0, 1, 0, 0, 0, 1, 0};
        one.faces = {0, 1, 2};
        check_cycle(one, st, "one triangle");
    }
}

TEST_CASE("draco encode: EdgeBreaker with quantization is smaller than sequential, and lossless forms keep the float bits") {
    const Geometry g = grid(40, 9);
    const std::size_t eb = check_cycle(g, {Method::EdgeBreaker, 11, 8}, "grid"), seq = check_cycle(g, {Method::Sequential, 11, 8}, "grid");
    CAPTURE(eb);
    CAPTURE(seq);
    CHECK(eb < seq);
    Geometry odd = sphere();
    odd.positions[0] = -0.0f;
    odd.positions[1] = 1e-45f;
    odd.positions[2] = 3.4e38f;
    check_cycle(odd, {Method::EdgeBreaker, 0, 0}, "special floats");
    check_cycle(odd, {Method::Sequential, 0, 0}, "special floats");
}

TEST_CASE("draco encode: Draco's own test meshes re-encode in every form (corpus)") {
    const std::string dir = std::string(CADCORE_SAMPLES_DIR) + "/draco-testdata/";
    for (const char* f : {"test_nm.obj.edgebreaker.cl10.2.2.drc", "bunny_gltf.drc", "cube_att.obj.edgebreaker.cl10.2.2.drc", "car.drc"}) {
        CAPTURE(f);
        const auto bytes = testsupport::read_file(dir + f);
        if (bytes.empty()) SKIP("draco-testdata absent");
        const DMesh src = decode(ByteView(bytes.data(), bytes.size()));
        Geometry g;
        for (const Attribute& a : src.attributes) {
            if (a.type == 0 && g.positions.empty()) g.positions = a.values;
            if (a.type == 1 && g.normals.empty() && a.components == 3) g.normals = a.values;
        }
        // Points used twice in one face (possible in Draco input) are not EdgeBreaker input: such faces are left out.
        for (std::size_t i = 0; i < src.faces.size(); i += 3)
            if (src.faces[i] != src.faces[i + 1] && src.faces[i + 1] != src.faces[i + 2] && src.faces[i] != src.faces[i + 2])
                g.faces.insert(g.faces.end(), &src.faces[i], &src.faces[i] + 3);
        for (const EncodeSettings& st : kForms) check_cycle(g, st, f);
    }
}
