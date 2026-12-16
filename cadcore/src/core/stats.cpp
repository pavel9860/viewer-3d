#include "cadcore/stats.hpp"

#include <algorithm>
#include <bit>
#include <cmath>
#include <cstring>

#include "cadcore/error.hpp"

namespace cadcore {

static void accumulate(const Mesh& m, const Matrix4& t, SceneStats& st) {
    const std::size_t nv = m.vertex_count();
    std::vector<double> w(nv * 3);
    for (std::size_t i = 0; i < nv; ++i) {
        const double x = m.positions[i * 3], y = m.positions[i * 3 + 1], z = m.positions[i * 3 + 2];
        for (int r = 0; r < 3; ++r) w[i * 3 + r] = t[r] * x + t[4 + r] * y + t[8 + r] * z + t[12 + r];
    }
    for (std::size_t i = 0; i < nv; ++i)
        for (int r = 0; r < 3; ++r) {
            if (st.empty) st.min[r] = st.max[r] = w[i * 3 + r];
            st.min[r] = std::min(st.min[r], w[i * 3 + r]);
            st.max[r] = std::max(st.max[r], w[i * 3 + r]);
            if (r == 2) st.empty = false;
        }
    const bool flip = mirrors(t);  // a mirrored instance keeps its outward side with the winding reversed
    for (std::size_t k = 0; k + 2 < m.indices.size(); k += 3) {
        const double* a = &w[m.indices[k] * 3];
        const double* b = &w[m.indices[k + (flip ? 2 : 1)] * 3];
        const double* c = &w[m.indices[k + (flip ? 1 : 2)] * 3];
        const double u[3] = {b[0] - a[0], b[1] - a[1], b[2] - a[2]}, v[3] = {c[0] - a[0], c[1] - a[1], c[2] - a[2]};
        const double n[3] = {u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]};
        st.area += 0.5 * std::sqrt(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
        st.signed_volume += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0;
    }
    st.triangles += m.triangle_count();
    st.instances += 1;
}

SceneStats measure(const Scene& scene) {
    SceneStats st;
    for_each_node(scene, [&](const Node& n, const Matrix4& world) {
        for (auto mi : n.meshes) accumulate(scene.meshes.at(mi), world, st);
    });
    return st;
}

namespace {
struct Hasher {
    std::uint64_t h = 0x9E3779B97F4A7C15ull;
    void word(std::uint64_t w) {
        h = (h ^ w) * 0xFF51AFD7ED558CCDull;
        h ^= h >> 32;
    }
    void bytes(const void* p, std::size_t n) {
        word(n);
        const auto* b = static_cast<const std::uint8_t*>(p);
        std::size_t i = 0;
        for (; i + 8 <= n; i += 8) {
            std::uint64_t w;
            std::memcpy(&w, b + i, 8);
            word(w);
        }
        std::uint64_t t = 0;
        if (i < n) std::memcpy(&t, b + i, n - i);
        word(t);
    }
    template <class T> void vec(const std::vector<T>& v) { bytes(v.data(), v.size() * sizeof(T)); }
    void str(const std::string& s) { bytes(s.data(), s.size()); }
    void color(const Color& c) { word(std::uint64_t(c.r) | std::uint64_t(c.g) << 8 | std::uint64_t(c.b) << 16 | std::uint64_t(c.a) << 24); }
};
}  // namespace

std::uint64_t scene_hash(const Scene& s) {
    Hasher H;
    H.str(s.format);
    H.word(std::bit_cast<std::uint64_t>(s.unit_to_mm));
    for (const Mesh& m : s.meshes) {
        H.str(m.name);
        H.vec(m.positions); H.vec(m.normals); H.vec(m.triangle_normals); H.vec(m.colors); H.vec(m.indices);
        for (const FaceGroup& g : m.groups) { H.word(g.first); H.word(g.count); H.color(g.color); }
        H.word(m.groups.size());
        H.color(m.color);
        H.word(std::uint64_t(m.kind) | std::uint64_t(m.topology) << 8);
        if (!m.uvs.empty()) H.vec(m.uvs);  // only when present: scenes without texture coordinates keep their hash
    }
    for (const Polyline& p : s.polylines) { H.vec(p.points); H.color(p.color); }
    for (const Node& n : s.nodes) {
        H.str(n.name);
        H.bytes(n.transform.data(), sizeof n.transform);
        H.vec(n.meshes); H.vec(n.polylines); H.vec(n.children);
        for (const auto& [k, v] : n.properties) { H.str(k); H.str(v); }
        H.word(n.properties.size());
    }
    for (const auto& w : s.warnings) H.str(w);
    H.word(s.warnings.size());
    for (const auto& w : s.notes) H.str(w);
    // feature trees: only when present, so scenes without one keep their hash
    for (const PartFeatures& pf : s.part_features) {
        H.word(pf.node); H.str(pf.container); H.str(pf.release); H.word(pf.complete); H.word(pf.features.size());
        for (const Feature& f : pf.features) {
            H.word(f.id); H.word(f.kind); H.str(f.type); H.str(f.name); H.word(std::uint64_t(std::int64_t(f.parent)));
            for (const auto c : f.children) H.word(std::uint64_t(std::int64_t(c)));
            H.word(f.children.size());
            for (const auto& p : f.params) { H.str(p.name); H.str(p.type); H.str(p.value); H.str(p.unit); }
            H.word(f.params.size());
            for (const auto& l : f.links) { H.str(l.attr); for (const auto t : l.to) H.word(std::uint64_t(std::int64_t(t))); H.word(l.to.size()); H.str(l.other); }
            H.word(f.links.size());
        }
    }
    return H.h;
}

}  // namespace cadcore
