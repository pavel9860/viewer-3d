#include "core/scene_compare.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <map>
#include <sstream>

#include "cadcore/compare.hpp"
#include "cadcore/traverse.hpp"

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

bool same_color(Color a, Color b, int tol) {
    return std::abs(a.r - b.r) <= tol && std::abs(a.g - b.g) <= tol && std::abs(a.b - b.b) <= tol && std::abs(a.a - b.a) <= tol;
}

void compare_color(Diff& d, const std::string& path, Color a, Color b, int tol) {
    if (!same_color(a, b, tol)) d.add(path, hex(a) + " vs " + hex(b) + " (tolerance " + std::to_string(tol) + ")");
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

std::vector<Color> triangle_colors(const Mesh& m) {
    const std::size_t n = m.triangle_count();
    std::vector<Color> out(n, m.color);
    if (!m.colors.empty())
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

// Corner by corner in triangle order: position, normal, vertex colour (a missing array must be missing on both sides).
void compare_corners(Diff& d, const std::string& path, const Mesh& a, const Mesh& b, const CompareOptions& o) {
    if (a.topology == Topology::Points || b.topology == Topology::Points) {
        compare_floats(d, path + ".positions", a.positions, b.positions, o.position, 3);
        return;
    }
    if (a.indices.size() != b.indices.size()) {
        d.add(path + ".indices.size()", std::to_string(a.indices.size()) + " vs " + std::to_string(b.indices.size()));
        return;
    }
    auto has = [](const std::vector<float>& v) { return !v.empty(); };
    const bool normals = o.normals && has(a.normals) && has(b.normals), colors = o.vertex_colors && !a.colors.empty() && !b.colors.empty();
    if (o.normals && has(a.normals) != has(b.normals)) d.add(path + ".normals", "present in only one scene");
    if (o.vertex_colors && a.colors.empty() != b.colors.empty()) d.add(path + ".colors", "present in only one scene");
    for (std::size_t i = 0; i < a.indices.size() && !d.full(); ++i) {
        const std::size_t va = a.indices[i], vb = b.indices[i];
        const std::string corner = path + ".triangle[" + std::to_string(i / 3) + "].corner[" + std::to_string(i % 3) + "]";
        if (3 * va + 2 >= a.positions.size() || 3 * vb + 2 >= b.positions.size()) {
            d.add(corner, "index out of range");
            return;
        }
        for (int k = 0; k < 3; ++k) {
            const std::size_t ka = 3 * va + std::size_t(k), kb = 3 * vb + std::size_t(k);
            if (!same_number(a.positions[ka], b.positions[kb], o.position)) { d.add(corner + ".position." + "xyz"[k], num(a.positions[ka]) + " vs " + num(b.positions[kb]) + " (tolerance " + num(o.position) + ")"); return; }
            if (normals && ka < a.normals.size() && kb < b.normals.size() && !same_number(a.normals[ka], b.normals[kb], o.normal)) { d.add(corner + ".normal." + "xyz"[k], num(a.normals[ka]) + " vs " + num(b.normals[kb])); return; }
        }
        if (colors)
            for (std::size_t k = 0; k < 4; ++k)
                if (4 * va + k < a.colors.size() && 4 * vb + k < b.colors.size() && std::abs(int(a.colors[4 * va + k]) - int(b.colors[4 * vb + k])) > o.color) { d.add(corner + ".color." + "rgba"[k], std::to_string(a.colors[4 * va + k]) + " vs " + std::to_string(b.colors[4 * vb + k])); return; }
    }
}

void compare_mesh(Diff& d, const std::string& path, const Mesh& a, const Mesh& b, const CompareOptions& o) {
    if (o.names && a.name != b.name) d.add(path + ".name", "'" + a.name + "' vs '" + b.name + "'");
    if (o.kinds) {
        if (a.kind != b.kind) d.add(path + ".kind", std::to_string(int(a.kind)) + " vs " + std::to_string(int(b.kind)));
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
        if (o.normals) compare_floats(d, path + ".normals", a.normals, b.normals, o.normal, 3);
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
            else compare_color(d, gp + ".color", a.groups[i].color, b.groups[i].color, o.color);
        }
    if (o.mesh_color) compare_color(d, path + ".color", a.color, b.color, o.color);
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
    if (same_size(d, "meshes", a.meshes, b.meshes))
        for (std::size_t i = 0; i < a.meshes.size() && !d.full(); ++i) compare_mesh(d, "meshes[" + std::to_string(i) + "]", a.meshes[i], b.meshes[i], o);
    if (o.polylines && same_size(d, "polylines", a.polylines, b.polylines))
        for (std::size_t i = 0; i < a.polylines.size() && !d.full(); ++i) {
            const std::string p = "polylines[" + std::to_string(i) + "]";
            compare_floats(d, p + ".points", a.polylines[i].points, b.polylines[i].points, o.position, 3);
            if (o.mesh_color) compare_color(d, p + ".color", a.polylines[i].color, b.polylines[i].color, o.color);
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
    static const Row table[] = {
        //            colors tree  names normals props polylines groups unit  position
        {"stl", {false, false, false, false, false, false, false, false, 0}},
        {"obj", {false, false, true, true, false, true, false, false, 0}},
        {"ply", {true, false, false, true, false, false, false, false, 0}},
        {"off", {true, false, false, false, false, false, false, false, 0}},
        {"gltf", {true, true, true, true, false, false, true, true, 0}},
        {"glb", {true, true, true, true, false, false, true, true, 0}},
        {"3mf", {true, true, true, false, false, false, true, true, 0}},
        {"dxf", {true, true, true, false, false, true, true, true, 0}},
    };
    const std::string key = std::string(encoder) + "/" + std::string(variant);
    const Row* best = nullptr;
    for (const Row& r : table)
        if (key.rfind(r.key, 0) == 0 && (!best || std::strlen(r.key) > std::strlen(best->key))) best = &r;
    return best ? best->c : Capability{};
}

CompareOptions options_for(const Capability& cap) {
    CompareOptions o;
    o.position = cap.position;
    o.triangle_set = true;
    o.triangle_colors = cap.colors;
    o.names = cap.names;
    o.tree = cap.tree;
    o.normals = cap.normals;
    o.properties = cap.properties;
    o.polylines = cap.polylines;
    o.vertex_colors = o.mesh_color = cap.colors;
    o.groups = cap.groups;
    o.kinds = false;  // body kind (solid/surface) is a CATIA notion
    o.unit = 1e-9;
    o.unit_check = cap.unit;
    return o;
}

std::vector<std::string> allowed_losses(const Capability& cap) {
    std::vector<std::string> out = {"body-kind", "topology"};
    auto allow = [&](bool held, std::initializer_list<const char*> features) {
        if (!held) out.insert(out.end(), features.begin(), features.end());
    };
    allow(cap.colors, {"colors", "vertex-colors", "alpha", "color-precision"});
    allow(cap.groups, {"groups", "group-boundaries"});
    allow(cap.tree, {"node-tree", "transforms", "unreferenced-meshes", "unreferenced-polylines", "mesh-boundaries"});
    allow(cap.unit, {"units"});
    allow(cap.names, {"mesh-names"});
    allow(cap.normals, {"normals"});
    allow(cap.properties, {"node-properties"});
    allow(cap.polylines, {"polylines", "polyline-vertices", "line-color"});
    return out;
}

Scene flatten(const Scene& scene) {
    Scene out;
    out.format = "flat";
    out.unit_to_mm = scene.unit_to_mm;
    out.warnings = scene.warnings;
    out.notes = scene.notes;
    Mesh tris, pts;
    pts.topology = Topology::Points;
    for_each_node(scene, [&](const Node& n, const Matrix4& world) {
        for (std::uint32_t mi : n.meshes) {
            const Mesh& m = scene.meshes.at(mi);
            Mesh& dst = m.topology == Topology::Points ? pts : tris;
            const std::uint32_t base = std::uint32_t(dst.positions.size() / 3);
            for (std::size_t v = 0; v + 2 < m.positions.size(); v += 3) {
                const auto p = apply(world, &m.positions[v]);
                for (double c : p) dst.positions.push_back(float(c));
            }
            if (m.topology == Topology::Points) continue;
            const std::vector<Color> tc = triangle_colors(m);
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                const Color c = tc[t];
                if (dst.groups.empty() || !(dst.groups.back().color == c)) dst.groups.push_back({std::uint32_t(dst.indices.size() / 3), 0, c});
                ++dst.groups.back().count;
                for (int k = 0; k < 3; ++k) dst.indices.push_back(base + m.indices[3 * t + std::size_t(k)]);
            }
        }
    });
    if (!tris.indices.empty()) out.meshes.push_back(std::move(tris));
    if (!pts.positions.empty()) out.meshes.push_back(std::move(pts));
    out.make_flat_root();
    return out;
}

}  // namespace cadcore::compare
