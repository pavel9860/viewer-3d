#include "core/scene_compare.hpp"

#include <iterator>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <map>
#include <sstream>

#include "cadcore/compare.hpp"
#include "cadcore/traverse.hpp"
#include "codec/draco/quantization.hpp"

namespace cadcore::compare {
namespace {


std::string num(double v) {
    char buf[40];
    std::snprintf(buf, sizeof buf, "%.17g", v);
    return buf;
}
std::string hex(Color c) {
    char buf[16];
    std::snprintf(buf, sizeof buf, "#%02x%02x%02x%02x", c.r, c.g, c.b, c.a);
    return buf;
}

// Collects differences until the limit is reached.
class Diff {
public:
    explicit Diff(std::size_t limit) : limit_(limit) {}
    bool full() const { return out_.size() >= limit_; }
    void add(std::string path, std::string detail) {
        if (!full()) out_.push_back({std::move(path), std::move(detail)});
    }
    std::vector<Difference> take() { return std::move(out_); }

private:
    std::size_t limit_;
    std::vector<Difference> out_;
};

bool same_number(double a, double b, double tol) {
    if (std::isnan(a) || std::isnan(b)) return std::isnan(a) && std::isnan(b);
    return tol > 0 ? std::fabs(a - b) <= tol : a == b;
}

template <class T>
bool same_size(Diff& d, const std::string& path, const std::vector<T>& a, const std::vector<T>& b) {
    if (a.size() == b.size()) return true;
    d.add(path + ".size()", std::to_string(a.size()) + " vs " + std::to_string(b.size()));
    return false;
}

// Floats: first element out of tolerance, reported with its element index and component.
void compare_floats(Diff& d, const std::string& path, const std::vector<float>& a, const std::vector<float>& b, double tol, int stride) {
    if (!same_size(d, path, a, b)) return;
    for (std::size_t i = 0; i < a.size(); ++i)
        if (!same_number(a[i], b[i], tol)) {
            d.add(path + "[" + std::to_string(i / std::size_t(stride)) + "]." + "xyzw"[i % std::size_t(stride)],
                  num(a[i]) + " vs " + num(b[i]) + " (tolerance " + num(tol) + ")");
            return;
        }
}

template <class T>
void compare_exact(Diff& d, const std::string& path, const std::vector<T>& a, const std::vector<T>& b) {
    if (!same_size(d, path, a, b)) return;
    for (std::size_t i = 0; i < a.size(); ++i)
        if (!(a[i] == b[i])) {
            d.add(path + "[" + std::to_string(i) + "]", std::to_string(a[i]) + " vs " + std::to_string(b[i]));
            return;
        }
}

bool same_color(Color a, Color b, const CompareOptions& o) {
    const int tol = o.color;
    return std::abs(a.r - b.r) <= tol && std::abs(a.g - b.g) <= tol && std::abs(a.b - b.b) <= tol && (!o.alpha || std::abs(a.a - b.a) <= tol);
}

void compare_color(Diff& d, const std::string& path, Color a, Color b, const CompareOptions& o) {
    if (!same_color(a, b, o)) d.add(path, hex(a) + " vs " + hex(b) + " (tolerance " + std::to_string(o.color) + (o.alpha ? "" : ", alpha ignored") + ")");
}

std::uint32_t pack(Color c) { return std::uint32_t(c.r) << 24 | std::uint32_t(c.g) << 16 | std::uint32_t(c.b) << 8 | c.a; }

}  // namespace

Color triangle_color(const Mesh& m, std::size_t t) {
    for (const FaceGroup& g : m.groups)
        if (t >= g.first && t < std::size_t(g.first) + g.count) return g.color;
    if (!m.colors.empty()) {
        const std::size_t v = m.indices[3 * t];
        if (4 * v + 3 < m.colors.size()) return {m.colors[4 * v], m.colors[4 * v + 1], m.colors[4 * v + 2], m.colors[4 * v + 3]};
    }
    return m.color;
}

std::vector<Color> triangle_colors(const Mesh& m, bool vertex_fallback) {
    const std::size_t n = m.triangle_count();
    std::vector<Color> out(n, m.color);
    if (vertex_fallback && !m.colors.empty())
        for (std::size_t t = 0; t < n; ++t) {
            const std::size_t v = m.indices[3 * t];
            if (4 * v + 3 < m.colors.size()) out[t] = {m.colors[4 * v], m.colors[4 * v + 1], m.colors[4 * v + 2], m.colors[4 * v + 3]};
        }
    for (std::size_t g = m.groups.size(); g-- > 0;)  // the first group that holds a triangle wins
        for (std::size_t t = m.groups[g].first; t < std::min<std::size_t>(n, std::size_t(m.groups[g].first) + m.groups[g].count); ++t) out[t] = m.groups[g].color;
    return out;
}

namespace {

std::map<std::uint32_t, std::vector<WorldTriangle>> triangles_by_color(const Mesh& m, bool colors) {
    std::map<std::uint32_t, std::vector<WorldTriangle>> out;
    const std::vector<Color> tc = colors ? triangle_colors(m) : std::vector<Color>();
    for (std::size_t t = 0; t < m.triangle_count(); ++t) {
        WorldTriangle w;
        for (int c = 0; c < 3; ++c) {
            const std::size_t v = m.indices[3 * t + std::size_t(c)];
            for (int k = 0; k < 3; ++k) w[std::size_t(3 * c + k)] = v * 3 + std::size_t(k) < m.positions.size() ? m.positions[v * 3 + std::size_t(k)] : 0.0;
        }
        out[colors ? pack(tc[t]) : 0].push_back(w);
    }
    return out;
}

void compare_triangle_sets(Diff& d, const std::string& path, const Mesh& a, const Mesh& b, const CompareOptions& o) {
    if (a.topology == Topology::Points || b.topology == Topology::Points) {
        if (a.topology != b.topology) return;  // reported by the kinds comparison
        std::vector<std::array<double, 3>> pa, pb;
        for (std::size_t i = 0; i + 2 < a.positions.size(); i += 3) pa.push_back({a.positions[i], a.positions[i + 1], a.positions[i + 2]});
        for (std::size_t i = 0; i + 2 < b.positions.size(); i += 3) pb.push_back({b.positions[i], b.positions[i + 1], b.positions[i + 2]});
        const MatchReport r = match_points(pa, pb, o.position);
        if (!r.identical())
            d.add(path + ".points", std::to_string(r.unmatched_a) + " of " + std::to_string(r.a) + " unmatched in a, " + std::to_string(r.unmatched_b) + " of " +
                                        std::to_string(r.b) + " in b (tolerance " + num(o.position) + ")");
        return;
    }
    const auto ta = triangles_by_color(a, o.triangle_colors), tb = triangles_by_color(b, o.triangle_colors);
    std::vector<std::uint32_t> keys;
    for (const auto& [k, v] : ta) keys.push_back(k);
    for (const auto& [k, v] : tb) keys.push_back(k);
    std::sort(keys.begin(), keys.end());
    keys.erase(std::unique(keys.begin(), keys.end()), keys.end());
    static const std::vector<WorldTriangle> none;
    for (std::uint32_t k : keys) {
        const auto ia = ta.find(k), ib = tb.find(k);
        const auto& va = ia == ta.end() ? none : ia->second;
        const auto& vb = ib == tb.end() ? none : ib->second;
        const MatchReport r = match_triangles(va, vb, o.position);
        if (!r.identical())
            d.add(path + ".triangles[colour " + hex({std::uint8_t(k >> 24), std::uint8_t(k >> 16), std::uint8_t(k >> 8), std::uint8_t(k)}) + "]",
                  std::to_string(r.unmatched_a) + " of " + std::to_string(r.a) + " unmatched in a, " + std::to_string(r.unmatched_b) + " of " + std::to_string(r.b) +
                      " in b, max deviation of matched " + num(r.max_deviation) + " (tolerance " + num(o.position) + ")");
        if (d.full()) return;
    }
}

// One vertex of each mesh: position, normal (na, nb: the corner's normals, null when not compared), colour (a missing
// array must be missing on both sides, checked by the caller).
// Returns false (after reporting) when they differ. `at()` names the corner; called on a difference only.
template <class At>
bool compare_vertex(Diff& d, At&& at, const Mesh& a, std::size_t va, const Mesh& b, std::size_t vb, const CompareOptions& o, const float* na, const float* nb, bool colors) {
    if (3 * va + 2 >= a.positions.size() || 3 * vb + 2 >= b.positions.size()) {
        d.add(at(), "index out of range");
        return false;
    }
    for (std::size_t k = 0; k < 3; ++k) {
        const std::size_t ka = 3 * va + k, kb = 3 * vb + k;
        if (!same_number(a.positions[ka], b.positions[kb], o.position)) { d.add(at() + ".position." + "xyz"[k], num(a.positions[ka]) + " vs " + num(b.positions[kb]) + " (tolerance " + num(o.position) + ")"); return false; }
        if (na && nb && !same_number(na[k], nb[k], o.normal)) { d.add(at() + ".normal." + "xyz"[k], num(na[k]) + " vs " + num(nb[k])); return false; }
    }
    if (colors)
        for (std::size_t k = 0; k < (o.alpha ? 4u : 3u); ++k)
            if (std::abs(int(a.colors[4 * va + k]) - int(b.colors[4 * vb + k])) > o.color) { d.add(at() + ".color." + "rgba"[k], std::to_string(a.colors[4 * va + k]) + " vs " + std::to_string(b.colors[4 * vb + k])); return false; }
    return true;
}

// Value order of two vertices (position, then normal and colour when compared); NaN after every number, equal to NaN.
// Order of two triangle corners (indices into m.indices): position, corner normal, vertex colour.
int corner_order(const Mesh& m, std::size_t ca, std::size_t cb, bool normals, bool colors) {
    const std::size_t va = m.indices[ca], vb = m.indices[cb];
    auto cmp = [](float x, float y) {
        if (std::isnan(x) || std::isnan(y)) return std::isnan(x) == std::isnan(y) ? 0 : std::isnan(x) ? 1 : -1;
        return x < y ? -1 : y < x ? 1 : 0;
    };
    for (std::size_t k = 0; k < 3; ++k)
        if (int r = cmp(m.positions[3 * va + k], m.positions[3 * vb + k])) return r;
    if (normals) {
        const float* na = m.corner_normal(ca / 3, ca % 3);
        const float* nb = m.corner_normal(cb / 3, cb % 3);
        if (na && nb)
            for (std::size_t k = 0; k < 3; ++k)
                if (int r = cmp(na[k], nb[k])) return r;
    }
    if (colors)
        for (std::size_t k = 0; k < 4; ++k)
            if (m.colors[4 * va + k] != m.colors[4 * vb + k]) return m.colors[4 * va + k] < m.colors[4 * vb + k] ? -1 : 1;
    return 0;
}

// Positions in m.indices of the corners in canonical order: every triangle rotated to its smallest corner sequence, the
// triangles sorted by those sequences (CompareOptions::face_order). Indices must be in range.
std::vector<std::size_t> canonical_corners(const Mesh& m, bool normals, bool colors) {
    const std::size_t n = m.triangle_count();
    auto corner = [&](std::size_t t, std::size_t rot, std::size_t k) { return 3 * t + (rot + k) % 3; };
    auto seq_order = [&](std::size_t ta, std::size_t ra, std::size_t tb, std::size_t rb) {
        for (std::size_t k = 0; k < 3; ++k)
            if (int r = corner_order(m, corner(ta, ra, k), corner(tb, rb, k), normals, colors)) return r;
        return 0;
    };
    std::vector<std::size_t> rot(n, 0), tris(n);
    for (std::size_t t = 0; t < n; ++t) {
        tris[t] = t;
        for (std::size_t r = 1; r < 3; ++r)
            if (seq_order(t, r, t, rot[t]) < 0) rot[t] = r;
    }
    std::stable_sort(tris.begin(), tris.end(), [&](std::size_t x, std::size_t y) { return seq_order(x, rot[x], y, rot[y]) < 0; });
    std::vector<std::size_t> out;
    out.reserve(3 * n);
    for (std::size_t t : tris)
        for (std::size_t k = 0; k < 3; ++k) out.push_back(3 * t + (rot[t] + k) % 3);
    return out;
}

// Corner by corner in triangle order (a point cloud: vertex by vertex): position, normal, vertex colour.
void compare_corners(Diff& d, const std::string& path, const Mesh& a, const Mesh& b, const CompareOptions& o) {
    const bool points = a.topology == Topology::Points || b.topology == Topology::Points;
    if (!points && a.indices.size() != b.indices.size()) {
        d.add(path + ".indices.size()", std::to_string(a.indices.size()) + " vs " + std::to_string(b.indices.size()));
        return;
    }
    if (points && a.vertex_count() != b.vertex_count()) {
        d.add(path + ".positions.size()", std::to_string(a.positions.size()) + " vs " + std::to_string(b.positions.size()));
        return;
    }
    // Normals per corner, whichever way each mesh binds them (per vertex or per triangle).
    const bool normals = o.normals && a.has_normals() && b.has_normals(), colors = o.vertex_colors && !a.colors.empty() && !b.colors.empty();
    if (o.normals && a.has_normals() != b.has_normals()) d.add(path + ".normals", "present in only one scene");
    if (o.vertex_colors && a.colors.empty() != b.colors.empty()) d.add(path + ".colors", "present in only one scene");
    const std::size_t n = points ? a.vertex_count() : a.indices.size();
    std::vector<std::size_t> ca, cb;  // canonical corner order when the face order is the format's own
    if (!points && !o.face_order) {
        for (const Mesh* m : {&a, &b})
            for (std::uint32_t i : m->indices)
                if (3 * std::size_t(i) + 2 >= m->positions.size()) { d.add(path + ".indices", "index out of range"); return; }
        ca = canonical_corners(a, normals, colors);
        cb = canonical_corners(b, normals, colors);
    }
    for (std::size_t i = 0; i < n && !d.full(); ++i) {
        const std::size_t ia = ca.empty() ? i : ca[i], ib = cb.empty() ? i : cb[i];
        const std::size_t va = points ? i : a.indices[ia], vb = points ? i : b.indices[ib];
        const auto at = [&] {
            if (points) return path + ".point[" + std::to_string(i) + "]";
            const std::string where = path + ".triangle[" + std::to_string(ia / 3) + "].corner[" + std::to_string(ia % 3) + "]";
            return ca.empty() ? where : where + " (canonical order " + std::to_string(i / 3) + "; b: triangle " + std::to_string(ib / 3) + ")";
        };
        const float* na = !normals ? nullptr : points ? (a.normals.empty() ? nullptr : &a.normals[va * 3]) : a.corner_normal(ia / 3, ia % 3);
        const float* nb = !normals ? nullptr : points ? (b.normals.empty() ? nullptr : &b.normals[vb * 3]) : b.corner_normal(ib / 3, ib % 3);
        if (!compare_vertex(d, at, a, va, b, vb, o, na, nb, colors)) return;
    }
}

void compare_mesh(Diff& d, const std::string& path, const Mesh& a, const Mesh& b, const CompareOptions& o) {
    if (o.names && o.mesh_names && a.name != b.name) d.add(path + ".name", "'" + a.name + "' vs '" + b.name + "'");
    if (o.kinds) {
        if (o.body_kind && a.kind != b.kind) d.add(path + ".kind", std::to_string(int(a.kind)) + " vs " + std::to_string(int(b.kind)));
        if (a.topology != b.topology) d.add(path + ".topology", std::to_string(int(a.topology)) + " vs " + std::to_string(int(b.topology)));
    }
    if (o.triangle_set) {
        compare_triangle_sets(d, path, a, b, o);
        return;
    }
    if (o.expand_vertices) {
        compare_corners(d, path, a, b, o);
    } else {
        compare_floats(d, path + ".positions", a.positions, b.positions, o.position, 3);
        if (o.normals) {
            compare_floats(d, path + ".normals", a.normals, b.normals, o.normal, 3);
            compare_floats(d, path + ".triangle_normals", a.triangle_normals, b.triangle_normals, o.normal, 3);
        }
        if (o.vertex_colors && same_size(d, path + ".colors", a.colors, b.colors))
            for (std::size_t i = 0; i < a.colors.size(); ++i)
                if (std::abs(int(a.colors[i]) - int(b.colors[i])) > o.color) {
                    d.add(path + ".colors[" + std::to_string(i / 4) + "]." + "rgba"[i % 4], std::to_string(a.colors[i]) + " vs " + std::to_string(b.colors[i]));
                    break;
                }
        compare_exact(d, path + ".indices", a.indices, b.indices);
    }
    if (o.groups && same_size(d, path + ".groups", a.groups, b.groups))
        for (std::size_t i = 0; i < a.groups.size(); ++i) {
            const std::string gp = path + ".groups[" + std::to_string(i) + "]";
            if (a.groups[i].first != b.groups[i].first || a.groups[i].count != b.groups[i].count)
                d.add(gp, "range [" + std::to_string(a.groups[i].first) + "+" + std::to_string(a.groups[i].count) + ") vs [" + std::to_string(b.groups[i].first) + "+" +
                              std::to_string(b.groups[i].count) + ")");
            else compare_color(d, gp + ".color", a.groups[i].color, b.groups[i].color, o);
        }
    if (o.mesh_color) compare_color(d, path + ".color", a.color, b.color, o);
}

void compare_node(Diff& d, const std::string& path, const Node& a, const Node& b, const CompareOptions& o) {
    if (o.names && a.name != b.name) d.add(path + ".name", "'" + a.name + "' vs '" + b.name + "'");
    if (o.tree) {
        for (int i = 0; i < 16; ++i)
            if (!same_number(a.transform[std::size_t(i)], b.transform[std::size_t(i)], o.transform)) {
                d.add(path + ".transform[" + std::to_string(i) + "]", num(a.transform[std::size_t(i)]) + " vs " + num(b.transform[std::size_t(i)]) + " (tolerance " + num(o.transform) + ")");
                break;
            }
        compare_exact(d, path + ".meshes", a.meshes, b.meshes);
        compare_exact(d, path + ".polylines", a.polylines, b.polylines);
        compare_exact(d, path + ".children", a.children, b.children);
    }
    if (o.properties) {
        if (a.properties != b.properties) {
            std::size_t i = 0;
            while (i < a.properties.size() && i < b.properties.size() && a.properties[i] == b.properties[i]) ++i;
            const auto show = [&](const Node& n) { return i < n.properties.size() ? n.properties[i].first + "=" + n.properties[i].second : std::string("(none)"); };
            d.add(path + ".properties[" + std::to_string(i) + "]", show(a) + " vs " + show(b));
        }
    }
}

void compare_messages(Diff& d, const std::string& path, const std::vector<std::string>& a, const std::vector<std::string>& b, MessageRule rule) {
    if (rule == MessageRule::Ignore) return;
    if (rule == MessageRule::NoneInB) {
        if (!b.empty()) d.add(path, std::to_string(b.size()) + " in b, first: " + b.front());
        return;
    }
    std::vector<std::string> sa = a, sb = b;
    std::sort(sa.begin(), sa.end());
    std::sort(sb.begin(), sb.end());
    if (sa == sb) return;
    std::vector<std::string> only_a, only_b;
    std::set_difference(sa.begin(), sa.end(), sb.begin(), sb.end(), std::back_inserter(only_a));
    std::set_difference(sb.begin(), sb.end(), sa.begin(), sa.end(), std::back_inserter(only_b));
    d.add(path, only_a.empty() ? "only in b: " + only_b.front() : only_b.empty() ? "only in a: " + only_a.front() : "only in a: " + only_a.front() + " | only in b: " + only_b.front());
}

}  // namespace

std::vector<Difference> differences(const Scene& a, const Scene& b, const CompareOptions& o, std::size_t limit) {
    Diff d(limit);
    if (o.format && a.format != b.format) d.add("format", "'" + a.format + "' vs '" + b.format + "'");
    if (o.unit_check && !same_number(a.unit_to_mm, b.unit_to_mm, 0) && std::fabs(a.unit_to_mm - b.unit_to_mm) > o.unit * std::max(std::fabs(a.unit_to_mm), std::fabs(b.unit_to_mm)))
        d.add("unit_to_mm", num(a.unit_to_mm) + " vs " + num(b.unit_to_mm) + " (relative tolerance " + num(o.unit) + ")");
    if (o.points) {
        if (same_size(d, "meshes", a.meshes, b.meshes))
            for (std::size_t i = 0; i < a.meshes.size() && !d.full(); ++i) compare_mesh(d, "meshes[" + std::to_string(i) + "]", a.meshes[i], b.meshes[i], o);
    } else {  // without the point clouds: the remaining meshes pair up in order
        std::vector<std::size_t> ia, ib;
        for (std::size_t i = 0; i < a.meshes.size(); ++i) if (a.meshes[i].topology != Topology::Points) ia.push_back(i);
        for (std::size_t i = 0; i < b.meshes.size(); ++i) if (b.meshes[i].topology != Topology::Points) ib.push_back(i);
        if (ia.size() != ib.size()) d.add("meshes (without point clouds)", std::to_string(ia.size()) + " vs " + std::to_string(ib.size()));
        else
            for (std::size_t k = 0; k < ia.size() && !d.full(); ++k) compare_mesh(d, "meshes[" + std::to_string(ia[k]) + "]", a.meshes[ia[k]], b.meshes[ib[k]], o);
    }
    if (o.polylines && same_size(d, "polylines", a.polylines, b.polylines))
        for (std::size_t i = 0; i < a.polylines.size() && !d.full(); ++i) {
            const std::string p = "polylines[" + std::to_string(i) + "]";
            compare_floats(d, p + ".points", a.polylines[i].points, b.polylines[i].points, o.position, 3);
            if (o.mesh_color && o.line_colors) compare_color(d, p + ".color", a.polylines[i].color, b.polylines[i].color, o);
        }
    if ((o.tree || o.names || o.properties) && same_size(d, "nodes", a.nodes, b.nodes))
        for (std::size_t i = 0; i < a.nodes.size() && !d.full(); ++i) compare_node(d, "nodes[" + std::to_string(i) + "]", a.nodes[i], b.nodes[i], o);
    compare_messages(d, "warnings", a.warnings, b.warnings, o.warnings);
    compare_messages(d, "notes", a.notes, b.notes, o.notes);
    return d.take();
}

std::optional<Difference> first_difference(const Scene& a, const Scene& b, const CompareOptions& o) {
    auto d = differences(a, b, o, 1);
    if (d.empty()) return std::nullopt;
    return d.front();
}

std::string to_string(const Difference& d) { return d.path + ": " + d.detail; }


Capability capability_of(std::string_view encoder, std::string_view variant) {
    struct Row { const char* key; Capability c; };
    // What each format can store, from the format's own rules. A false entry is something the format cannot hold, so its
    // encoder may report the loss; the loss is then applied to the source (tests/support/loss_model.hpp) and everything
    // else is still compared.
    //  - STL: one normal per facet (not per vertex), colour only in the binary form (Materialise: 5 bits per channel, alpha
    //    only as the object colour), no tree, no names beyond the one header/solid name, no points, edges or units.
    //  - OBJ: vn per face corner, o/g names, usemtl per run (every group boundary, any colour with alpha as Kd/d) also for
    //    l statements, v-colour extension without alpha; a p statement has no normal index.
    //  - glTF / GLB (glTF 2.0 spec): COLOR_0, NORMAL, node tree with names and matrices, meshes with primitives per colour run,
    //    points and line strips are all held. False entries: properties (the decoder reads no extras, so named node
    //    properties are not stored); polylines (a line strip needs >= 2 vertices, 3.7.2.1 topology); unit (units are metres
    //    and there is no unit field, 3.4); unreferenced (a mesh is instantiated by a node, 3.7.3.1). Also reported, always
    //    possible: root-node (a scene has root nodes but no root of its own), node-matrix (a "matrix" must be
    //    decomposable into TRS), shared-nodes (a node has one parent), mesh-instancing (a glTF mesh is a node's list of primitives), mesh-name-sharing (the meshes of a node are the primitives of one named
    //    glTF mesh), name-encoding (JSON strings are UTF-8).
    //  - 3MF (Core Specification 1.4): node tree as components and build items with 3x4 transforms, base materials with
    //    #RRGGBBAA colours per object and per triangle, names on objects. False entries: normals (a triangle has none, 4.1.4);
    //    properties (the decoder reads no metadata); polylines (no lines in the core); unit (only the six units of the
    //    specification, other factors are reported); points (a mesh needs triangles, CT_Triangles); unreferenced (the build
    //    reaches objects only through items); vertex_colors (a triangle has one property index, base materials have no gradients,
    //    4.1.4.1). Also reported: root-node (the decoder's root is "build"), node-matrix (3x4 affine only), shared-nodes (the decoder
    //    reads one node per reference), mesh-nodes / empty-nodes / unnamed-meshes (an object holds a mesh or components and has one
    //    name; the decoder names an unnamed mesh "object <id>"), name-encoding (XML 1.0 characters).
    //  - DXF (Autodesk DXF Reference, R2010): MESH, POINT and 3D POLYLINE entities, true colour (420) and transparency (440),
    //    node tree as BLOCK + INSERT with names (the block's), $INSUNITS. False entries: normals (no entity has them); properties
    //    (the decoder reads no extended data); polylines (a polyline needs two points, so shorter ones are lost); unit (only the
    //    $INSUNITS list: another factor is reported); unreferenced (the decoder draws a block only where it is inserted);
    //    vertex_colors (an entity has one colour: a MESH one colour, the colour runs are one entity each). Transforms are read back
    //    from an INSERT's angle, extrusion and scales (tolerance 1e-6 = kInsertTolerance in formats/dxf/transform.hpp). Also reported: root-node (the model
    //    space has a fixed name and no transform), node-matrix (an INSERT is a translation, a rotation about an axis and scales),
    //    shared-nodes (every INSERT is a node), node-blocks (the decoder makes a node over the block's node for every INSERT),
    //    equal-blocks and mesh-instancing (nodes of equal content share one block, a block's geometry is its own copy), mesh-nodes
    //    (a block holds a triangle mesh and a point cloud named after it), name-encoding and name-collisions (block names),
    //    point-colors and point-mesh-names (a point cloud is POINT entities in a block), non-finite (a DXF number is finite), topology.
    //  - PLY / OFF: one vertex list with optional normals and colours for the whole file (meshes cannot differ in what they
    //    carry), face colours as runs of faces; PLY has edges, OFF has none.
    //  - Draco (bitstream 2.2): one mesh or point cloud with POSITION, NORMAL and COLOR per point (like PLY: one vertex list for
    //    the file). No face colours: face-colors (they become the colours of the triangles' corners). Quantized variants
    //    (sequential, edgebreaker): position_bits / normal_bits (draco/quantization.hpp), modelled exactly by the loss model.
    //    EdgeBreaker: face_order (triangles in traversal order, corners rotated), unreferenced_vertices and points (only the
    //    points of triangles are stored, unless there are no triangles: then the file is a point cloud).
    //  - CGR (CATIA V5 display tessellation, formats/catia/cgr_document.hpp): one geometry node per mesh instance in world
    //    coordinates (tree flattened), faces with one RGBA colour each, polylines with one colour per group. False entries: tree
    //    (one root and one group node, as in the corpus), names (the decoder names a body after its offset), normal_exact
    //    (an axis and two components truncated to 1/32767: formats/catia/tessellation_format.hpp), properties, unit (no
    //    unit field), points (a node is read through its faces), vertex_colors (a face has one colour), unreferenced_vertices (only the points of meshes with a triangle are written).
    //  - 3D XML (CATIA V5 3DXML 4.3, XML-tessellated representations, encode/threedxml.cpp): product structure as Reference3D /
    //    Instance3D (names, 3x4 matrices) and ReferenceRep / InstanceRep, faces with one RGBA colour each, mesh colour, normals,
    //    polylines with one colour per Edges element. False entries: properties (not read), unit (no unit field: millimetres),
    //    points (a polygonal representation is read through its faces), unreferenced (geometry is reached through
    //    representations), vertex_colors (a face has one colour), unreferenced_vertices (a mesh without triangles has no Face).
    //    Also reported: root-node, reference-nodes, shared-nodes, mesh-instancing, mesh-file-names (the structure the decoder gives
    //    back, encode/threedxml.cpp), node-matrix, name-encoding.
    //    Variant uvr (binary V5_CFV3 representations, formats/catia/uvr_document.hpp): the same structure, the representations
    //    as CGR's geometry and polyline nodes in the CFV3 grammar. False entries besides: normal_exact (the CFV3 normal block,
    //    as CGR's), mesh_names (the decoder names a mesh after its file and node offset), mesh_color (read back as the first
    //    face's colour). Also reported: body-kind only for unmarked meshes (faces carry the solid flag), degenerate-triangles,
    //    non-finite (the decoder refuses non-finite coordinates).
    static const Row table[] = {
        {"stl", {.colors = false, .tree = false, .names = false, .normals = false, .properties = false, .polylines = false, .groups = false, .unit = false, .points = false, .per_mesh = false}},
        {"stl/binary", {.colors = true, .tree = false, .names = false, .normals = false, .properties = false, .polylines = false, .groups = false, .unit = false, .color_exact = false, .points = false, .per_mesh = false}},
        {"obj", {.colors = true, .tree = false, .names = true, .normals = true, .properties = false, .polylines = false, .groups = true, .unit = false, .color_exact = false, .point_normals = false}},
        {"ply", {.colors = true, .tree = false, .names = false, .normals = true, .properties = false, .polylines = false, .groups = false, .unit = false, .per_mesh = false}},
        {"off", {.colors = true, .tree = false, .names = false, .normals = true, .properties = false, .polylines = false, .groups = false, .unit = false, .per_mesh = false}},
        {"gltf", {.colors = true, .tree = true, .names = true, .normals = true, .properties = false, .polylines = false, .unit = false, .unreferenced = false}},
        {"3mf", {.colors = true, .tree = true, .names = true, .normals = false, .properties = false, .polylines = false, .unit = false, .points = false, .unreferenced = false, .vertex_colors = false}},
        {"dxf", {.colors = true, .tree = true, .names = true, .normals = false, .properties = false, .polylines = false, .unit = false, .unreferenced = false, .vertex_colors = false, .transform = 1e-6}},
        {"drc", {.colors = true, .tree = false, .names = false, .normals = true, .properties = false, .polylines = false, .groups = false, .unit = false, .per_mesh = false,
                 .face_colors = false, .position_bits = codec::draco::kPositionQuantizationBits, .normal_bits = codec::draco::kNormalQuantizationBits}},
        {"drc/edgebreaker", {.colors = true, .tree = false, .names = false, .normals = true, .properties = false, .polylines = false, .groups = false, .unit = false, .points = false,
                             .per_mesh = false, .face_order = false, .face_colors = false, .unreferenced_vertices = false,
                             .position_bits = codec::draco::kPositionQuantizationBits, .normal_bits = codec::draco::kNormalQuantizationBits}},
        {"cgr", {.colors = true, .tree = false, .names = false, .normals = true, .properties = false, .polylines = true, .unit = false, .points = false,
                 .vertex_colors = false, .unreferenced_vertices = false, .normal_exact = false}},
        {"3dxml", {.colors = true, .tree = true, .names = true, .normals = true, .properties = false, .polylines = true, .unit = false, .points = false,
                   .unreferenced = false, .vertex_colors = false, .unreferenced_vertices = false}},
        {"3dxml/uvr", {.colors = true, .tree = true, .names = true, .normals = true, .properties = false, .polylines = true, .unit = false, .points = false,
                       .unreferenced = false, .vertex_colors = false, .unreferenced_vertices = false, .normal_exact = false, .mesh_names = false, .mesh_color = false}},
        {"drc/lossless", {.colors = true, .tree = false, .names = false, .normals = true, .properties = false, .polylines = false, .groups = false, .unit = false, .per_mesh = false,
                          .face_colors = false}},
    };
    const std::string key = std::string(encoder) + "/" + std::string(variant);
    const Row* best = nullptr;
    for (const Row& r : table)
        if (key.rfind(r.key, 0) == 0 && (!best || std::strlen(r.key) > std::strlen(best->key))) best = &r;
    return best ? best->c : Capability{};
}

CompareOptions options_for(const Capability& cap) {
    CompareOptions o;  // everything, exact, corner by corner
    o.position = cap.position;
    o.expand_vertices = true;
    o.unit = 1e-9;
    o.transform = cap.transform;
    o.face_order = cap.face_order;
    o.tree = cap.tree;
    o.names = cap.names;
    o.mesh_names = cap.mesh_names;
    o.properties = cap.properties;
    return o;
}

std::vector<std::string> allowed_losses(const Capability& cap) {
    // Always possible: the messages of the source's decode are not content of the format; solid / surface is a CATIA
    // notion no mesh format stores; point clouds and triangle meshes may be told apart by no flat format.
    // (overlapping groups: a face has one colour in every format)
    std::vector<std::string> out = {"warnings", "body-kind", "topology", "empty-meshes", "groups", "root-node", "node-matrix", "shared-nodes", "mesh-name-sharing", "name-encoding", "non-finite", "mesh-instancing", "empty-nodes", "mesh-nodes", "unnamed-meshes", "degenerate-triangles",
                                    "node-blocks", "equal-blocks", "name-collisions", "point-colors", "point-mesh-names", "reference-nodes", "mesh-file-names"};
    auto allow = [&](bool held, std::initializer_list<const char*> features) {
        if (!held) out.insert(out.end(), features.begin(), features.end());
    };
    allow(cap.colors, {"colors", "vertex-colors", "alpha", "color-precision"});
    allow(cap.color_exact, {"alpha", "color-precision"});
    allow(cap.per_mesh, {"normals", "vertex-colors"});
    allow(cap.vertex_colors, {"vertex-colors"});
    allow(cap.points, {"point-clouds"});
    allow(cap.groups, {"group-boundaries"});
    allow(cap.point_normals, {"point-normals"});
    allow(cap.tree, {"node-tree", "transforms", "mesh-boundaries"});
    allow(cap.tree && cap.unreferenced, {"unreferenced-meshes", "unreferenced-polylines"});
    allow(cap.unit, {"units"});
    allow(cap.names && cap.mesh_names, {"mesh-names"});
    allow(cap.mesh_color, {"mesh-color"});
    allow(cap.normals, {"normals"});
    allow(cap.properties, {"node-properties"});
    allow(cap.polylines, {"polylines", "polyline-vertices", "line-color"});
    allow(cap.face_order, {"face-order"});
    allow(cap.face_colors, {"face-colors"});
    allow(cap.unreferenced_vertices, {"unreferenced-vertices"});
    allow(cap.position_bits == 0, {"position-quantization"});
    allow(cap.normal_bits == 0 && cap.normal_exact, {"normal-quantization"});
    return out;
}

Scene renumbered(const Scene& scene) {
    if (scene.nodes.empty()) return scene;
    constexpr std::uint32_t kNone = 0xFFFFFFFFu;
    std::vector<std::uint32_t> node_id(scene.nodes.size(), kNone), order;
    std::vector<std::uint32_t> stack{0};
    while (!stack.empty()) {  // preorder, children in order
        const std::uint32_t id = stack.back();
        stack.pop_back();
        if (node_id[id] != kNone) continue;
        node_id[id] = std::uint32_t(order.size());
        order.push_back(id);
        const auto& ch = scene.nodes[id].children;
        for (std::size_t k = ch.size(); k-- > 0;) stack.push_back(ch[k]);
    }
    Scene out;
    out.format = scene.format;
    out.unit_to_mm = scene.unit_to_mm;
    out.warnings = scene.warnings;
    out.notes = scene.notes;
    std::vector<std::uint32_t> mesh_id(scene.meshes.size(), kNone), line_id(scene.polylines.size(), kNone);
    std::vector<std::uint32_t> mesh_order, line_order;
    auto number = [](std::vector<std::uint32_t>& ids, std::vector<std::uint32_t>& list, std::uint32_t i) {
        if (ids[i] == kNone) { ids[i] = std::uint32_t(list.size()); list.push_back(i); }
        return ids[i];
    };
    for (std::uint32_t id : order) {
        Node n = scene.nodes[id];
        for (auto& m : n.meshes) m = number(mesh_id, mesh_order, m);
        for (auto& l : n.polylines) l = number(line_id, line_order, l);
        for (auto& c : n.children) c = node_id[c];
        out.nodes.push_back(std::move(n));
    }
    for (std::uint32_t i = 0; i < scene.meshes.size(); ++i) number(mesh_id, mesh_order, i);
    for (std::uint32_t i = 0; i < scene.polylines.size(); ++i) number(line_id, line_order, i);
    for (std::uint32_t i : mesh_order) out.meshes.push_back(scene.meshes[i]);
    for (std::uint32_t i : line_order) out.polylines.push_back(scene.polylines[i]);
    return out;
}

Scene flatten(const Scene& scene, bool unreferenced_as_points) {
    Scene out;
    out.format = "flat";
    out.unit_to_mm = scene.unit_to_mm;
    out.warnings = scene.warnings;
    out.notes = scene.notes;
    // Per class (triangle meshes, point clouds): whether any mesh of the class has normals / vertex colours.
    bool tri_normals = false, tri_colors = false, pt_normals = false, pt_colors = false;
    for (const Mesh& m : scene.meshes) {
        (m.topology == Topology::Points ? pt_normals : tri_normals) |= m.has_normals();
        (m.topology == Topology::Points ? pt_colors : tri_colors) |= !m.colors.empty();
    }
    // The point list also takes the unreferenced vertices of triangle meshes then: its arrays must stay parallel.
    const bool pts_normals = pt_normals || (unreferenced_as_points && tri_normals), pts_colors = pt_colors || (unreferenced_as_points && tri_colors);
    Mesh tris, pts;
    pts.topology = Topology::Points;
    for_each_node(scene, [&](const Node& n, const Matrix4& world) {
        const NormalMap normal_map(world);
        const bool flip = mirrors(world), identity = world == kIdentity;  // a mirrored instance keeps its outward side with the winding reversed
        // Vertex v of `m` in world space, with its normal (`normal`, else the vertex's) and colour, appended to dst.
        auto emit = [&](const Mesh& m, std::size_t v, Mesh& dst, const float* normal = nullptr) {
            const bool to_points = dst.topology == Topology::Points;
            const bool normals = to_points ? pts_normals : tri_normals, colors = to_points ? pts_colors : tri_colors;
            if (identity) dst.positions.insert(dst.positions.end(), &m.positions[v * 3], &m.positions[v * 3] + 3);  // as the encoders: the identity must not touch non-finite values (0 * inf)
            else
                for (double c : apply(world, &m.positions[v * 3])) dst.positions.push_back(float(c));
            if (!normal && !m.normals.empty()) normal = &m.normals[v * 3];
            if (normals) {
                if (!normal) dst.normals.insert(dst.normals.end(), {0.0f, 0.0f, 0.0f});
                else if (identity) dst.normals.insert(dst.normals.end(), normal, normal + 3);
                else {
                    const auto nrm = normal_map(normal);
                    dst.normals.insert(dst.normals.end(), nrm.begin(), nrm.end());
                }
            }
            if (colors) {
                if (m.colors.empty()) dst.colors.insert(dst.colors.end(), {m.color.r, m.color.g, m.color.b, m.color.a});
                else dst.colors.insert(dst.colors.end(), m.colors.begin() + std::ptrdiff_t(v * 4), m.colors.begin() + std::ptrdiff_t(v * 4 + 4));
            }
        };
        for (std::uint32_t mi : n.meshes) {
            const Mesh& m = scene.meshes.at(mi);
            const bool is_points = m.topology == Topology::Points;
            Mesh& dst = is_points ? pts : tris;
            const std::uint32_t base = std::uint32_t(dst.positions.size() / 3);
            const std::size_t nv = m.vertex_count();
            // Triangle normals: every corner becomes its own vertex with its triangle's normal.
            const bool corners = !is_points && !m.triangle_normals.empty();
            if (corners)
                for (std::size_t i = 0; i < m.indices.size(); ++i) emit(m, m.indices[i], dst, &m.triangle_normals[i / 3 * 3]);
            else
                for (std::size_t v = 0; v < nv; ++v) emit(m, v, dst);
            if (is_points) continue;
            if (unreferenced_as_points) {  // formats with one vertex list cannot tell these from points
                std::vector<char> used(nv, 0);
                for (std::uint32_t i : m.indices) used[i] = 1;
                for (std::size_t v = 0; v < nv; ++v)
                    if (!used[v]) emit(m, v, pts);
            }
            const std::vector<Color> tc = triangle_colors(m, false);
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                const Color c = tc[t];
                if (dst.groups.empty() || !(dst.groups.back().color == c)) dst.groups.push_back({std::uint32_t(dst.indices.size() / 3), 0, c});
                ++dst.groups.back().count;
                for (std::size_t k = 0; k < 3; ++k) {
                    const std::size_t i = 3 * t + (flip && k ? 3 - k : k);
                    dst.indices.push_back(base + (corners ? std::uint32_t(i) : m.indices[i]));
                }
            }
        }
        for (std::uint32_t li : n.polylines) {
            Polyline pl = scene.polylines.at(li);
            if (!identity)
                for (std::size_t i = 0; i + 2 < pl.points.size(); i += 3) {
                    const auto p = cadcore::apply(world, &pl.points[i]);
                    for (std::size_t k = 0; k < 3; ++k) pl.points[i + k] = float(p[k]);
                }
            out.polylines.push_back(std::move(pl));
        }
    });
    if (!tris.indices.empty()) out.meshes.push_back(std::move(tris));
    if (!pts.positions.empty()) out.meshes.push_back(std::move(pts));
    out.make_flat_root();
    return out;
}

}  // namespace cadcore::compare
