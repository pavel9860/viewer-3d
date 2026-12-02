#include "support/loss_model.hpp"

#include <algorithm>
#include <cstring>
#include <functional>
#include <map>
#include <set>

#include "cadcore/traverse.hpp"
#include "core/scene_compare.hpp"

namespace testsupport::rt {

using namespace cadcore;

namespace {

constexpr Color kDefault{200, 200, 200, 255};

struct Ctx {
    Scene& s;
    const Scene& src;  // the source as given: whether a loss is real is judged here, not on what earlier losses left
    std::string id, variant;
    std::vector<std::uint32_t> instances;  // reachable mesh instances, in tree order
    std::set<std::uint32_t> meshes;        // the meshes among them
    bool is(const char* encoder) const { return id == encoder; }
};

std::vector<Color> face_colors(const Mesh& m) { return compare::triangle_colors(m, false); }

// The runs colour_runs() of the encoders writes: groups in order, gaps in the mesh colour; later groups win over earlier
// ones when they overlap. `exact` is false for overlapping or unordered groups.
struct Run {
    std::uint32_t first, count;
    Color color;
};
std::vector<Run> runs_of(const Mesh& m, bool& exact) {
    const std::uint32_t tris = std::uint32_t(m.triangle_count());
    std::vector<Run> runs;
    exact = true;
    std::uint32_t cursor = 0;
    for (const FaceGroup& g : m.groups) {
        if (g.count == 0) continue;
        if (g.first < cursor) { exact = false; break; }
        if (g.first > cursor) runs.push_back({cursor, g.first - cursor, m.color});
        runs.push_back({g.first, g.count, g.color});
        cursor = g.first + g.count;
    }
    if (exact) {
        if (cursor < tris) runs.push_back({cursor, tris - cursor, m.color});
        return runs;
    }
    std::vector<Color> per(tris, m.color);
    for (const FaceGroup& g : m.groups)
        for (std::uint32_t t = g.first; t < g.first + g.count; ++t) per[t] = g.color;
    runs.clear();
    for (std::uint32_t t = 0; t < tris; ++t) {
        if (!runs.empty() && runs.back().color == per[t]) ++runs.back().count;
        else runs.push_back({t, 1, per[t]});
    }
    return runs;
}

void set_groups(Mesh& m, const std::vector<Run>& runs) {
    m.groups.clear();
    for (const Run& r : runs) m.groups.push_back({r.first, r.count, r.color});
}

// Every triangle with its own three vertices (positions, normals, colours follow).
void unshare(Mesh& m) {
    Mesh out = m;
    out.positions.clear();
    out.normals.clear();
    out.colors.clear();
    for (std::size_t i = 0; i < m.indices.size(); ++i) {
        const std::size_t v = m.indices[i];
        out.positions.insert(out.positions.end(), &m.positions[v * 3], &m.positions[v * 3] + 3);
        if (!m.normals.empty()) out.normals.insert(out.normals.end(), &m.normals[v * 3], &m.normals[v * 3] + 3);
        if (!m.colors.empty()) out.colors.insert(out.colors.end(), &m.colors[v * 4], &m.colors[v * 4] + 4);
        out.indices[i] = std::uint32_t(i);
    }
    m = std::move(out);
}

bool is_bare(const Mesh& m) { return m.topology == Topology::Triangles && m.indices.empty() && !m.positions.empty(); }

// Rebuilds the polylines of the reachable nodes through `fn` (one polyline in, any number out).
bool map_polylines(Scene& s, const std::function<std::vector<Polyline>(const Polyline&)>& fn) {
    std::vector<Polyline> out;
    bool changed = false;
    for (Node& n : s.nodes) {
        std::vector<std::uint32_t> refs;
        for (std::uint32_t li : n.polylines) {
            const std::vector<Polyline> made = fn(s.polylines.at(li));
            changed |= made.size() != 1 || made[0].points != s.polylines[li].points;
            for (const Polyline& p : made) {
                refs.push_back(std::uint32_t(out.size()));
                out.push_back(p);
            }
        }
        n.polylines = std::move(refs);
    }
    s.polylines = std::move(out);
    return changed;
}

// Binary STL keeps one object colour (the first triangle mesh's, with alpha); every other facet colour is 5 bits per channel
// without alpha. Calls fn on every stored face colour of the triangle meshes; `used` is false for a colour no triangle shows.
Color object_colour(const Ctx& c) {
    for (std::uint32_t mi : c.instances)
        if (c.s.meshes[mi].topology != Topology::Points) return c.s.meshes[mi].color;
    return kDefault;
}

std::uint8_t channel5(std::uint8_t v) {
    const auto q = std::uint16_t((v * 31 + 127) / 255);
    return std::uint8_t(q * 255 / 31);
}

// Applies `edit` to the face colours of the triangle meshes that differ from the object colour; true when a colour a triangle
// shows changed.
bool edit_facet_colours(Ctx& c, const std::function<Color(Color)>& edit) {
    const Color object = object_colour(c);
    bool changed = false;
    for (std::uint32_t mi : c.meshes) {
        Mesh& m = c.s.meshes[mi];
        if (m.topology == Topology::Points) continue;
        const std::vector<Color> shown = face_colors(m);
        for (Color col : shown)
            if (!(col == object) && !(edit(col) == col)) { changed = true; break; }
        if (!(m.color == object)) m.color = edit(m.color);
        for (FaceGroup& g : m.groups)
            if (!(g.color == object)) g.color = edit(g.color);
    }
    return changed;
}

bool facet_normals_zero(const Mesh& m) {
    for (std::size_t t = 0; t < m.triangle_count(); ++t) {
        const float* n = &m.normals[std::size_t(m.indices[t * 3]) * 3];
        if (n[0] != 0.0f || n[1] != 0.0f || n[2] != 0.0f) return false;
    }
    return true;
}

using Handler = std::function<bool(Ctx&, std::string&)>;  // returns whether the source contains the loss

// Handlers in the order they must apply.
const std::vector<std::pair<std::string, Handler>>& handlers() {
    static const std::vector<std::pair<std::string, Handler>> table = {
        {"units", [](Ctx& c, std::string&) { const bool r = c.s.unit_to_mm != 1.0; c.s.unit_to_mm = 1.0; return r; }},
        {"warnings", [](Ctx& c, std::string&) { const bool r = !c.s.warnings.empty(); c.s.warnings.clear(); return r; }},
        {"body-kind", [](Ctx& c, std::string&) {
             bool r = false;
             for (Mesh& m : c.s.meshes) { r |= m.kind != BodyKind::Unknown; m.kind = BodyKind::Unknown; }
             return r;
         }},
        {"empty-meshes", [](Ctx& c, std::string&) {
             for (std::uint32_t mi : c.instances) if (c.s.meshes[mi].positions.empty()) return true;
             return false;
         }},
        {"mesh-names", [](Ctx& c, std::string&) {
             for (std::uint32_t mi : c.instances) if (!c.s.meshes[mi].name.empty()) return true;
             return false;
         }},
        {"node-tree", [](Ctx& c, std::string&) { return c.s.nodes.size() > 1; }},
        {"transforms", [](Ctx& c, std::string&) {
             for (const Node& n : c.s.nodes) if (n.transform != kIdentity) return true;
             return false;
         }},
        {"node-properties", [](Ctx& c, std::string&) {
             for (const Node& n : c.s.nodes) if (!n.properties.empty()) return true;
             return false;
         }},
        {"unreferenced-meshes", [](Ctx& c, std::string&) { return c.meshes.size() < c.s.meshes.size(); }},
        {"unreferenced-polylines", [](Ctx& c, std::string&) {
             std::set<std::uint32_t> used;
             for (const Node& n : c.s.nodes) used.insert(n.polylines.begin(), n.polylines.end());
             return used.size() < c.s.polylines.size();
         }},
        {"mesh-boundaries", [](Ctx& c, std::string&) { return c.instances.size() > 1; }},
        {"topology", [](Ctx& c, std::string&) {
             bool points = false, triangles = false, bare = false;
             for (std::uint32_t mi : c.instances) {
                 const Mesh& m = c.src.meshes[mi];
                 (m.topology == Topology::Points ? points : triangles) |= !m.positions.empty();
                 bare |= is_bare(m);
             }
             return bare || (!c.is("obj") && points && triangles);
         }},
        {"point-clouds", [](Ctx& c, std::string& problem) {
             if (!c.is("stl")) return problem = "point-clouds is not a loss of this format", false;
             bool r = false;
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology != Topology::Points) continue;
                 r |= !m.positions.empty();
                 m.positions.clear();
                 m.normals.clear();
                 m.colors.clear();
             }
             return r;
         }},
        {"point-normals", [](Ctx& c, std::string& problem) {
             if (!c.is("obj")) return problem = "point-normals is a loss of OBJ only", false;
             bool r = false;
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points || m.indices.empty()) { r |= !m.normals.empty(); m.normals.clear(); }
             }
             return r;
         }},
        {"colors", [](Ctx& c, std::string& problem) {
             if (!(c.is("stl") && c.variant == "ascii")) return problem = "colors is a loss of ASCII STL only", false;
             bool r = false;
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points) continue;
                 r |= !m.colors.empty() || !m.groups.empty() || !(m.color == kDefault);
                 m.colors.clear();
                 m.groups.clear();
                 m.color = kDefault;
             }
             return r;
         }},
        {"vertex-colors", [](Ctx& c, std::string& problem) {
             bool r = false;
             if (c.is("stl")) {  // a facet has one colour: the first corner's
                 for (std::uint32_t mi : c.meshes) {
                     Mesh& m = c.s.meshes[mi];
                     if (m.topology == Topology::Points || m.colors.empty()) continue;
                     std::vector<Run> runs;
                     for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                         const std::uint8_t* col = &m.colors[std::size_t(m.indices[t * 3]) * 4];
                         const Color cc{col[0], col[1], col[2], col[3]};
                         if (!runs.empty() && runs.back().color == cc) ++runs.back().count;
                         else runs.push_back({std::uint32_t(t), 1, cc});
                     }
                     m.colors.clear();
                     set_groups(m, runs);
                     r = true;
                 }
             } else if (c.is("ply") || c.is("off")) {  // one vertex list: meshes without colours are given their mesh colour
                 std::size_t with = 0;
                 for (std::uint32_t mi : c.instances) with += !c.s.meshes[mi].colors.empty();
                 r = with > 0 && with < c.instances.size();
                 if (r)
                     for (std::uint32_t mi : c.meshes) {
                         Mesh& m = c.s.meshes[mi];
                         if (!m.colors.empty()) continue;
                         for (std::size_t v = 0; v < m.vertex_count(); ++v) m.colors.insert(m.colors.end(), {m.color.r, m.color.g, m.color.b, m.color.a});
                     }
             } else {
                 problem = "vertex-colors is not a loss of this format";
             }
             return r;
         }},
        {"color-precision", [](Ctx& c, std::string& problem) {
             if (!(c.is("stl") && c.variant != "ascii")) return problem = "color-precision is a loss of binary STL only", false;
             return edit_facet_colours(c, [](Color k) { return Color{channel5(k.r), channel5(k.g), channel5(k.b), k.a}; });
         }},
        {"alpha", [](Ctx& c, std::string& problem) {
             if (c.is("stl") && c.variant != "ascii") return edit_facet_colours(c, [](Color k) { k.a = 255; return k; });
             if (!c.is("obj")) return problem = "alpha is not a loss of this format", false;
             bool r = false;  // OBJ vertex colours are r g b
             for (std::uint32_t mi : c.meshes)
                 for (std::size_t i = 3; i < c.s.meshes[mi].colors.size(); i += 4) { r |= c.s.meshes[mi].colors[i] != 255; c.s.meshes[mi].colors[i] = 255; }
             return r;
         }},
        {"groups", [](Ctx& c, std::string&) {
             bool r = false;
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points || m.groups.empty()) continue;
                 bool exact;
                 const std::vector<Run> runs = runs_of(m, exact);
                 if (exact) continue;
                 set_groups(m, runs);
                 r = true;
             }
             return r;
         }},
        {"group-boundaries", [](Ctx& c, std::string& problem) {
             if (c.is("obj")) return problem = "OBJ stores every group boundary (one usemtl per run)", false;
             for (std::uint32_t mi : c.meshes) {
                 const Mesh& m = c.src.meshes[mi];
                 if (m.topology == Topology::Points || m.groups.empty()) continue;
                 bool exact;
                 const std::vector<Run> runs = runs_of(m, exact);
                 for (std::size_t k = 1; k < runs.size(); ++k)
                     if (runs[k].color == runs[k - 1].color) return true;
             }
             return false;
         }},
        {"normals", [](Ctx& c, std::string& problem) {
             if (c.is("ply") || c.is("off")) {  // one vertex list: meshes without normals get 0 0 0
                 std::size_t with = 0;
                 for (std::uint32_t mi : c.instances) with += !c.s.meshes[mi].normals.empty();
                 return with > 0 && with < c.instances.size();
             }
             if (!c.is("stl")) return problem = "normals is not a loss of this format", false;
             bool r = false;
             for (std::uint32_t mi : c.meshes) {  // one normal per facet: the first corner's
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points || m.normals.empty()) continue;
                 bool differs = false;
                 for (std::size_t t = 0; t < m.triangle_count() && !differs; ++t)
                     for (std::size_t k = 1; k < 3; ++k)
                         differs |= std::memcmp(&m.normals[std::size_t(m.indices[t * 3]) * 3], &m.normals[std::size_t(m.indices[t * 3 + k]) * 3], 12) != 0;
                 if (!differs) continue;
                 unshare(m);
                 for (std::size_t t = 0; t < m.triangle_count(); ++t)
                     for (std::size_t k = 1; k < 3; ++k) std::memcpy(&m.normals[(t * 3 + k) * 3], &m.normals[t * 3 * 3], 12);
                 r = true;
             }
             // facet normals of 0 0 0 mean "unset": binary reads one mesh (all zero = no normals), ASCII one per solid
             std::vector<std::uint32_t> with;
             for (std::uint32_t mi : c.meshes)
                 if (c.s.meshes[mi].topology != Topology::Points && !c.s.meshes[mi].normals.empty()) with.push_back(mi);
             bool all_zero = !with.empty();
             for (std::uint32_t mi : with) all_zero &= facet_normals_zero(c.s.meshes[mi]);
             for (std::uint32_t mi : with)
                 if (c.variant == "ascii" ? facet_normals_zero(c.s.meshes[mi]) : all_zero) { c.s.meshes[mi].normals.clear(); r = true; }
             return r;
         }},
        {"polylines", [](Ctx& c, std::string& problem) {
             if (c.is("stl") || c.is("off")) return map_polylines(c.s, [](const Polyline&) { return std::vector<Polyline>(); });
             if (c.is("obj")) return map_polylines(c.s, [](const Polyline& p) { return p.points.size() >= 6 ? std::vector<Polyline>{p} : std::vector<Polyline>(); });
             if (c.is("ply"))  // edges of two points: longer polylines are split, shorter ones dropped
                 return map_polylines(c.s, [](const Polyline& p) {
                     std::vector<Polyline> out;
                     for (std::size_t i = 0; i + 5 < p.points.size(); i += 3) out.push_back({{p.points.begin() + std::ptrdiff_t(i), p.points.begin() + std::ptrdiff_t(i) + 6}, p.color});
                     return out;
                 });
             return problem = "polylines is not a loss of this format", false;
         }},
    };
    return table;
}

}  // namespace

Scene apply_losses(const Scene& input, const std::string& encoder, const std::string& variant, const std::vector<std::string>& features, std::string& problem) {
    Scene s = input;
    Ctx c{s, input, encoder, variant, {}, {}};
    for_each_node(s, [&](const Node& n, const Matrix4&) {
        for (std::uint32_t mi : n.meshes) {
            c.instances.push_back(mi);
            c.meshes.insert(mi);
        }
    });
    std::set<std::string> left(features.begin(), features.end());
    for (const auto& [name, handler] : handlers()) {
        if (!left.erase(name)) continue;
        std::string why;
        const bool real = handler(c, why);
        if (!why.empty() && problem.empty()) problem = why;
        else if (!real && problem.empty()) problem = "the encoder reported '" + name + "' but the source scene has nothing of it to lose";
    }
    for (const std::string& f : left)
        if (problem.empty()) problem = "the encoder reported '" + f + "', which has no model of what it loses";
    return s;
}

}  // namespace testsupport::rt
