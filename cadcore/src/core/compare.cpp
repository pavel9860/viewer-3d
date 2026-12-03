#include "cadcore/compare.hpp"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <unordered_map>

#include "cadcore/error.hpp"
#include "cadcore/stats.hpp"

namespace cadcore {
namespace {

template <class F>
void for_each_instance(const Scene& scene, F&& f) {
    for_each_node(scene, [&](const Node& n, const Matrix4& world) {
        for (auto mi : n.meshes) f(scene.meshes.at(mi), world);
    });
}

struct Grid {
    double cell;
    std::unordered_map<std::uint64_t, std::vector<std::size_t>> cells;
    static std::uint64_t key(std::int64_t x, std::int64_t y, std::int64_t z) {
        return (std::uint64_t(x) * 73856093u) ^ (std::uint64_t(y) * 19349663u) ^ (std::uint64_t(z) * 83492791u);
    }
    std::array<std::int64_t, 3> idx(const double* p) const {
        return {std::int64_t(std::floor(p[0] / cell)), std::int64_t(std::floor(p[1] / cell)), std::int64_t(std::floor(p[2] / cell))};
    }
};

double dist(const double* a, const double* b) {
    const double dx = a[0] - b[0], dy = a[1] - b[1], dz = a[2] - b[2];
    return std::sqrt(dx * dx + dy * dy + dz * dz);
}

template <std::size_t N, class Score>
MatchReport match(const std::vector<std::array<double, N>>& a, const std::vector<std::array<double, N>>& b, double tol, Score score) {
    MatchReport r;
    r.a = a.size();
    r.b = b.size();
    const double cell = tol > 0 ? tol * 2 : 1e-9;
    Grid g{cell, {}};
    auto centroid = [](const std::array<double, N>& e) {
        std::array<double, 3> c{0, 0, 0};
        for (std::size_t i = 0; i < N; ++i) c[i % 3] += e[i];
        for (auto& v : c) v /= double(N / 3);
        return c;
    };
    for (std::size_t i = 0; i < b.size(); ++i) {
        const auto c = centroid(b[i]);
        const auto k = g.idx(c.data());
        g.cells[Grid::key(k[0], k[1], k[2])].push_back(i);
    }
    // Matched elements leave their cell, and a perfect match (score 0) ends the scan: identical elements
    // (instances, duplicated faces) share a cell, and scanning past matched ones was quadratic in their count.
    std::size_t matched = 0;
    for (const auto& e : a) {
        const auto c = centroid(e);
        const auto k = g.idx(c.data());
        double best = -1;
        std::vector<std::size_t>* best_cell = nullptr;
        std::size_t best_at = 0;
        for (std::int64_t dx = -1; dx <= 1 && best != 0; ++dx)
            for (std::int64_t dy = -1; dy <= 1 && best != 0; ++dy)
                for (std::int64_t dz = -1; dz <= 1 && best != 0; ++dz) {
                    auto it = g.cells.find(Grid::key(k[0] + dx, k[1] + dy, k[2] + dz));
                    if (it == g.cells.end()) continue;
                    for (std::size_t n = 0; n < it->second.size(); ++n) {
                        const double s = score(e, b[it->second[n]]);
                        if (s <= tol && (best < 0 || s < best)) {
                            best = s; best_cell = &it->second; best_at = n;
                            if (s == 0) break;
                        }
                    }
                }
        if (best < 0) { ++r.unmatched_a; continue; }
        (*best_cell)[best_at] = best_cell->back();
        best_cell->pop_back();
        ++matched;
        r.max_deviation = std::max(r.max_deviation, best);
    }
    r.unmatched_b = b.size() - matched;
    return r;
}

// Exact matching (tolerance 0) as a multiset comparison: elements are brought to a canonical form, sorted and
// merged, O(n log n) with no per-element allocation. An element with a NaN never equals anything (as in the
// distance test of match()), so it counts as unmatched on its side.
template <std::size_t N>
MatchReport match_exact(std::vector<std::array<double, N>> a, std::vector<std::array<double, N>> b, std::size_t corners) {
    MatchReport r;
    r.a = a.size();
    r.b = b.size();
    auto canonical = [&](std::vector<std::array<double, N>>& v) {
        std::size_t nan = 0;
        std::size_t kept = 0;
        for (auto& e : v) {
            bool bad = false;
            for (double x : e) bad |= std::isnan(x);
            if (bad) { ++nan; continue; }
            if (corners == 3) {  // rotate so that the smallest corner comes first (orientation is kept)
                std::size_t first = 0;
                for (std::size_t c = 1; c < 3; ++c)
                    if (std::lexicographical_compare(e.begin() + std::ptrdiff_t(3 * c), e.begin() + std::ptrdiff_t(3 * c + 3), e.begin() + std::ptrdiff_t(3 * first), e.begin() + std::ptrdiff_t(3 * first + 3))) first = c;
                std::rotate(e.begin(), e.begin() + std::ptrdiff_t(3 * first), e.end());
            }
            v[kept++] = e;
        }
        v.resize(kept);
        std::sort(v.begin(), v.end());
        return nan;
    };
    r.unmatched_a = canonical(a);
    r.unmatched_b = canonical(b);
    std::size_t i = 0, j = 0;
    while (i < a.size() && j < b.size()) {
        if (a[i] == b[j]) { ++i; ++j; }
        else if (a[i] < b[j]) { ++r.unmatched_a; ++i; }
        else { ++r.unmatched_b; ++j; }
    }
    r.unmatched_a += a.size() - i;
    r.unmatched_b += b.size() - j;
    return r;
}

}  // namespace

std::vector<WorldTriangle> world_triangles(const Scene& scene) {
    std::vector<WorldTriangle> out;
    for_each_instance(scene, [&](const Mesh& m, const Matrix4& t) {
        if (m.topology != Topology::Triangles) return;
        const bool flip = mirrors(t);  // a mirrored instance keeps its outward side with the winding reversed
        for (std::size_t k = 0; k + 2 < m.indices.size(); k += 3) {
            WorldTriangle tri;
            for (int c = 0; c < 3; ++c) {
                const std::size_t corner = flip && c ? std::size_t(3 - c) : std::size_t(c);
                const auto p = apply(t, &m.positions[std::size_t(m.indices[k + corner]) * 3]);
                for (int i = 0; i < 3; ++i) tri[std::size_t(c * 3 + i)] = p[std::size_t(i)];
            }
            out.push_back(tri);
        }
    });
    return out;
}

std::vector<std::array<double, 3>> world_points(const Scene& scene) {
    std::vector<std::array<double, 3>> out;
    for_each_instance(scene, [&](const Mesh& m, const Matrix4& t) {
        if (m.topology != Topology::Points) return;
        for (std::size_t v = 0; v < m.vertex_count(); ++v) out.push_back(apply(t, &m.positions[v * 3]));
    });
    return out;
}

MatchReport match_triangles(const std::vector<WorldTriangle>& a, const std::vector<WorldTriangle>& b, double tolerance) {
    if (tolerance == 0) return match_exact<9>(a, b, 3);
    return match(a, b, tolerance, [](const WorldTriangle& x, const WorldTriangle& y) {
        double best = -1;
        for (int rot = 0; rot < 3; ++rot) {
            double worst = 0;
            for (int c = 0; c < 3; ++c) worst = std::max(worst, dist(&x[std::size_t(c * 3)], &y[std::size_t(((c + rot) % 3) * 3)]));
            if (best < 0 || worst < best) best = worst;
        }
        return best;
    });
}

MatchReport match_points(const std::vector<std::array<double, 3>>& a, const std::vector<std::array<double, 3>>& b, double tolerance) {
    if (tolerance == 0) return match_exact<3>(a, b, 1);
    return match(a, b, tolerance, [](const std::array<double, 3>& x, const std::array<double, 3>& y) { return dist(x.data(), y.data()); });
}

}  // namespace cadcore
