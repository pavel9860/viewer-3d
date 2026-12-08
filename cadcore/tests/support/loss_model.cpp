#include "support/loss_model.hpp"

#include <algorithm>
#include <cmath>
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
    std::set<std::uint32_t> dropped;       // meshes a format cannot write (removed after all losses are applied, so indices stay valid)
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


// --- glTF -------------------------------------------------------------------------------------------------------------

// A "matrix" the glTF spec accepts (3.5.3: last row 0 0 0 1, no zero column, |det| of the normalised 3x3 about 1).
bool gltf_matrix_ok(const Matrix4& m) {
    for (double v : m)
        if (!std::isfinite(v)) return false;
    if (m[3] != 0 || m[7] != 0 || m[11] != 0 || m[15] != 1) return false;
    double c[3][3];
    for (int i = 0; i < 3; ++i) {
        const double len = std::sqrt(m[i * 4] * m[i * 4] + m[i * 4 + 1] * m[i * 4 + 1] + m[i * 4 + 2] * m[i * 4 + 2]);
        if (len == 0) return false;
        for (int k = 0; k < 3; ++k) c[i][k] = m[i * 4 + k] / len;
    }
    const double det = c[0][0] * (c[1][1] * c[2][2] - c[2][1] * c[1][2]) - c[1][0] * (c[0][1] * c[2][2] - c[2][1] * c[0][2]) +
                       c[2][0] * (c[0][1] * c[1][2] - c[1][1] * c[0][2]);
    return std::fabs(std::fabs(det) - 1.0) < 1e-5;
}

// JSON text is UTF-8: every byte that does not belong to a well-formed sequence reads back as U+FFFD.
std::string utf8_clean(const std::string& s) {
    std::string out;
    for (std::size_t i = 0; i < s.size();) {
        const auto c = static_cast<unsigned char>(s[i]);
        if (c < 0x80) { out += char(c); ++i; continue; }
        const std::size_t n = c >= 0xF0 && c <= 0xF4 ? 4 : c >= 0xE0 && c < 0xF0 ? 3 : c >= 0xC2 && c < 0xE0 ? 2 : 0;
        bool ok = n != 0 && i + n <= s.size();
        for (std::size_t k = 1; ok && k < n; ++k) ok = (static_cast<unsigned char>(s[i + k]) & 0xC0) == 0x80;
        if (ok && n == 3) {
            const unsigned cp = (c & 15u) << 12 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 6 | (static_cast<unsigned char>(s[i + 2]) & 63u);
            ok = cp >= 0x800 && (cp < 0xD800 || cp > 0xDFFF);
        }
        if (ok && n == 4) {
            const unsigned cp = (c & 7u) << 18 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 12 | (static_cast<unsigned char>(s[i + 2]) & 63u) << 6 |
                                (static_cast<unsigned char>(s[i + 3]) & 63u);
            ok = cp >= 0x10000 && cp <= 0x10FFFF;
        }
        if (ok) { out.append(s, i, n); i += n; }
        else { out += "\xEF\xBF\xBD"; ++i; }
    }
    return out;
}

// What a reader makes of a mesh's colour runs: one run is the mesh colour, several are groups and the first run's colour is
// the mesh colour (a glTF mesh has no colour of its own, only its primitives' materials).
bool gltf_decoder_form(Mesh& m) {
    if (m.topology == Topology::Points || m.indices.empty()) {
        const bool changed = !m.groups.empty();
        m.groups.clear();
        return changed;
    }
    bool exact;
    const std::vector<Run> runs = runs_of(m, exact);
    const Color color = runs.front().color;
    std::vector<FaceGroup> groups;
    if (runs.size() > 1)
        for (const Run& r : runs) groups.push_back({r.first, r.count, r.color});
    const bool changed = !(color == m.color) || groups.size() != m.groups.size() || !std::equal(groups.begin(), groups.end(), m.groups.begin(), [](const FaceGroup& a, const FaceGroup& b) { return a.first == b.first && a.count == b.count && a.color == b.color; });
    m.color = color;
    m.groups = std::move(groups);
    return changed;
}

// The source's node tree as a tree (a node under several parents once per path), nodes in preorder.
bool gltf_unshare(Scene& s) {
    std::vector<int> seen(s.nodes.size(), 0);
    std::vector<Node> out;
    bool shared = false;
    auto copy = [&](auto&& self, std::uint32_t id) -> std::uint32_t {
        shared |= seen[id]++ > 0;
        const auto at = std::uint32_t(out.size());
        out.push_back(s.nodes[id]);
        std::vector<std::uint32_t> children;
        for (std::uint32_t c : s.nodes[id].children) children.push_back(self(self, c));
        out[at].children = std::move(children);
        return at;
    };
    if (!s.nodes.empty()) copy(copy, 0);
    if (shared) s.nodes = std::move(out);
    return shared;
}

// The root as a scene of a tree format holds it: its children are the scene's roots and the root keeps nothing; what the root held moves to an
// extra last child, its transform goes to its children too.
bool gltf_root(Scene& s, const char* root_name) {
    if (s.nodes.empty()) {
        s.nodes.emplace_back();
        for (std::uint32_t i = 0; i < s.meshes.size(); ++i) s.nodes[0].meshes.push_back(i);
        for (std::uint32_t i = 0; i < s.polylines.size(); ++i) s.nodes[0].polylines.push_back(i);
        s.nodes[0].name.clear();
    }
    Node root = s.nodes[0];
    const bool geometry = !root.meshes.empty() || !root.polylines.empty();
    const bool real = geometry || root.transform != kIdentity || root.name != root_name;
    if (root.transform != kIdentity)
        for (std::uint32_t c : root.children) s.nodes[c].transform = multiply(root.transform, s.nodes[c].transform);
    if (geometry) {
        Node payload;
        payload.name = root.name;
        payload.transform = root.transform;
        payload.meshes = root.meshes;
        payload.polylines = root.polylines;
        root.children.push_back(std::uint32_t(s.nodes.size()));
        s.nodes.push_back(std::move(payload));
    }
    root.name = root_name;
    root.transform = kIdentity;
    root.meshes.clear();
    root.polylines.clear();
    s.nodes[0] = std::move(root);
    return real;
}


// --- 3MF --------------------------------------------------------------------------------------------------------------

// A transform 3MF holds: finite, fourth column 0 0 0 1 (3.3).
bool threemf_matrix_ok(const Matrix4& m) {
    for (double v : m)
        if (!std::isfinite(v)) return false;
    return m[3] == 0 && m[7] == 0 && m[11] == 0 && m[15] == 1;
}

// XML 1.0 text: UTF-8 of the characters #x9 #xA #xD [#x20-#xD7FF] [#xE000-#xFFFD] [#x10000-#x10FFFF]; every other byte reads back as U+FFFD.
std::string xml_clean(const std::string& s) {
    std::string out;
    for (std::size_t i = 0; i < s.size();) {
        const auto c = static_cast<unsigned char>(s[i]);
        if (c < 0x80) { out += (c >= 0x20 || c == 9 || c == 10 || c == 13) ? std::string(1, char(c)) : std::string("\xEF\xBF\xBD"); ++i; continue; }
        const std::size_t n = c >= 0xF0 && c <= 0xF4 ? 4 : c >= 0xE0 && c < 0xF0 ? 3 : c >= 0xC2 && c < 0xE0 ? 2 : 0;
        bool ok = n != 0 && i + n <= s.size();
        for (std::size_t k = 1; ok && k < n; ++k) ok = (static_cast<unsigned char>(s[i + k]) & 0xC0) == 0x80;
        if (ok && n == 3) {
            const unsigned cp = (c & 15u) << 12 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 6 | (static_cast<unsigned char>(s[i + 2]) & 63u);
            ok = cp >= 0x800 && (cp < 0xD800 || cp > 0xDFFF) && cp != 0xFFFE && cp != 0xFFFF;
        }
        if (ok && n == 4) {
            const unsigned cp = (c & 7u) << 18 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 12 | (static_cast<unsigned char>(s[i + 2]) & 63u) << 6 |
                                (static_cast<unsigned char>(s[i + 3]) & 63u);
            ok = cp >= 0x10000 && cp <= 0x10FFFF;
        }
        if (ok) { out.append(s, i, n); i += n; }
        else { out += "\xEF\xBF\xBD"; ++i; }
    }
    return out;
}

// What a reader makes of the colours of a mesh: a group at every colour change (equal neighbours are one group), one run is
// the mesh colour with no groups, several keep the mesh colour (it is the object's colour in the file).
bool threemf_decoder_form(Mesh& m) {
    bool exact;
    std::vector<Run> runs;
    for (const Run& r : runs_of(m, exact)) {
        if (!runs.empty() && runs.back().color == r.color) runs.back().count += r.count;
        else runs.push_back(r);
    }
    if (runs.empty()) return false;
    std::vector<FaceGroup> groups;
    Color color = m.color;
    if (runs.size() == 1) color = runs[0].color;
    else
        for (const Run& r : runs) groups.push_back({r.first, r.count, r.color});
    const bool changed = !(color == m.color) || groups.size() != m.groups.size() ||
                         !std::equal(groups.begin(), groups.end(), m.groups.begin(), [](const FaceGroup& a, const FaceGroup& b) { return a.first == b.first && a.count == b.count && a.color == b.color; });
    m.color = color;
    m.groups = std::move(groups);
    return changed;
}

// The written meshes of a node: those the format could write (not dropped).
std::vector<std::uint32_t> written_meshes(const Ctx& c, const Node& n) {
    std::vector<std::uint32_t> out;
    for (std::uint32_t mi : n.meshes)
        if (!c.dropped.count(mi)) out.push_back(mi);
    return out;
}

// Nodes reachable from the root, preorder, each once.
std::vector<std::uint32_t> reachable_nodes(const Scene& s) {
    std::vector<std::uint32_t> order, stack{0};
    std::vector<char> seen(s.nodes.size(), 0);
    while (!stack.empty() && !s.nodes.empty()) {
        const std::uint32_t id = stack.back();
        stack.pop_back();
        if (seen[id]) continue;
        seen[id] = 1;
        order.push_back(id);
        for (std::size_t k = s.nodes[id].children.size(); k-- > 0;) stack.push_back(s.nodes[id].children[k]);
    }
    return order;
}

// Nodes without a written mesh in them or below them are not written: they leave their parents' child lists.
bool threemf_prune(Ctx& c) {
    std::vector<signed char> nonempty(c.s.nodes.size(), -1);
    auto ne = [&](auto&& self, std::uint32_t x) -> bool {
        if (nonempty[x] >= 0) return nonempty[x];
        nonempty[x] = 0;
        bool r = !written_meshes(c, c.s.nodes[x]).empty();
        for (std::uint32_t k : c.s.nodes[x].children) r |= self(self, k);
        nonempty[x] = r;
        return r;
    };
    bool changed = false;
    for (std::uint32_t id : reachable_nodes(c.s)) {
        std::vector<std::uint32_t> kept;
        for (std::uint32_t k : c.s.nodes[id].children) {
            if (ne(ne, k)) kept.push_back(k);
            else changed = true;
        }
        c.s.nodes[id].children = std::move(kept);
    }
    return changed;
}

// A node is its mesh's object when it has that mesh only and the same name; any other node with meshes gets a child node per mesh.
bool threemf_mesh_nodes(Ctx& c) {
    bool changed = false;
    for (std::uint32_t id : reachable_nodes(c.s)) {
        if (id == 0) continue;
        const std::vector<std::uint32_t> wm = written_meshes(c, c.s.nodes[id]);
        if (wm.empty()) continue;
        if (wm.size() == 1 && c.s.nodes[id].children.empty() && c.s.nodes[id].name == c.s.meshes[wm[0]].name) continue;
        std::vector<std::uint32_t> kids;
        for (std::uint32_t mi : wm) {
            Node w;
            w.name = c.s.meshes[mi].name;
            w.meshes = {mi};
            kids.push_back(std::uint32_t(c.s.nodes.size()));
            c.s.nodes.push_back(std::move(w));
        }
        Node& n = c.s.nodes[id];
        kids.insert(kids.end(), n.children.begin(), n.children.end());
        n.children = std::move(kids);
        n.meshes.clear();
        changed = true;
    }
    return changed;
}

// A mesh without a name is named "object <id>" by its object's id, the number of the mesh in order of first use (1-based); its node, which is the same object, too.
bool threemf_unnamed(Ctx& c) {
    std::map<std::uint32_t, std::size_t> rank;
    bool changed = false;
    for (std::uint32_t id : reachable_nodes(c.s))
        for (std::uint32_t mi : c.s.nodes[id].meshes)
            if (!c.dropped.count(mi) && !rank.count(mi)) rank.emplace(mi, rank.size() + 1);
    for (const auto& [mi, r] : rank)
        if (c.s.meshes[mi].name.empty()) {
            c.s.meshes[mi].name = "object " + std::to_string(r);
            changed = true;
        }
    for (std::uint32_t id : reachable_nodes(c.s)) {
        Node& n = c.s.nodes[id];
        if (n.name.empty() && n.meshes.size() == 1 && n.children.empty() && !c.dropped.count(n.meshes[0]) && id != 0) n.name = c.s.meshes[n.meshes[0]].name;
    }
    return changed;
}

// Removes the meshes in `drop` from the scene and from the nodes, the later ones move up.
void remove_meshes(Scene& s, const std::set<std::uint32_t>& drop) {
    std::vector<std::uint32_t> at(s.meshes.size());
    std::vector<Mesh> kept;
    for (std::uint32_t i = 0; i < s.meshes.size(); ++i) {
        at[i] = std::uint32_t(kept.size());
        if (!drop.count(i)) kept.push_back(std::move(s.meshes[i]));
    }
    s.meshes = std::move(kept);
    for (Node& n : s.nodes) {
        std::vector<std::uint32_t> refs;
        for (std::uint32_t m : n.meshes)
            if (!drop.count(m)) refs.push_back(at[m]);
        n.meshes = std::move(refs);
    }
}

// A mesh or polyline that nodes use in different lists is read as one copy per list: the glTF mesh is the list of primitives.
bool gltf_instancing(Ctx& c) {
    using Key = std::pair<std::vector<std::uint32_t>, std::vector<std::uint32_t>>;
    std::map<Key, Key> made;  // list as in the source -> list of the copies used for it
    std::map<std::uint32_t, Key> owner;
    std::map<std::uint32_t, Key> line_owner;
    bool r = false;
    for (Node& n : c.s.nodes) {
        Key key;
        for (std::uint32_t mi : n.meshes) if (!c.dropped.count(mi)) key.first.push_back(mi);
        key.second = n.polylines;
        if (key.first.empty() && key.second.empty()) continue;
        auto it = made.find(key);
        if (it == made.end()) {
            Key copy = key;
            for (std::uint32_t& mi : copy.first) {
                const auto o = owner.find(mi);
                if (o == owner.end()) owner.emplace(mi, key);
                else {
                    c.s.meshes.push_back(c.s.meshes[mi]);
                    mi = std::uint32_t(c.s.meshes.size() - 1);
                    r = true;
                }
            }
            for (std::uint32_t& li : copy.second) {
                const auto o = line_owner.find(li);
                if (o == line_owner.end()) line_owner.emplace(li, key);
                else {
                    c.s.polylines.push_back(c.s.polylines[li]);
                    li = std::uint32_t(c.s.polylines.size() - 1);
                    r = true;
                }
            }
            it = made.emplace(key, copy).first;
        }
        n.meshes = it->second.first;
        n.polylines = it->second.second;
    }
    return r;
}

using Handler = std::function<bool(Ctx&, std::string&)>;  // returns whether the source contains the loss

// Handlers in the order they must apply.
const std::vector<std::pair<std::string, Handler>>& handlers() {
    static const std::vector<std::pair<std::string, Handler>> table = {
        {"units", [](Ctx& c, std::string&) { const bool r = c.s.unit_to_mm != 1.0; c.s.unit_to_mm = 1.0; return r; }},
        {"warnings", [](Ctx& c, std::string&) { const bool r = !c.s.warnings.empty(); c.s.warnings.clear(); return r; }},
        {"shared-nodes", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf") && !c.is("3mf")) return problem = "shared-nodes is a loss of glTF and 3MF only", false;
             return gltf_unshare(c.s);
         }},
        {"root-node", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf") && !c.is("3mf")) return problem = "root-node is a loss of glTF and 3MF only", false;
             return gltf_root(c.s, c.is("3mf") ? "build" : "root");
         }},
        {"node-matrix", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf") && !c.is("3mf")) return problem = "node-matrix is a loss of glTF and 3MF only", false;
             bool r = false;
             for (Node& n : c.s.nodes)
                 if (!(c.is("3mf") ? threemf_matrix_ok(n.transform) : gltf_matrix_ok(n.transform)) && n.transform != kIdentity) { n.transform = kIdentity; r = true; }
             return r;
         }},
        {"non-finite", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf") && !c.is("3mf")) return problem = "non-finite is a loss of glTF and 3MF only", false;
             bool r = false;
             auto zero = [&](std::vector<float>& v) { for (float& f : v) if (!std::isfinite(f)) { f = 0.0f; r = true; } };
             for (std::uint32_t mi : c.meshes) { zero(c.s.meshes[mi].positions); zero(c.s.meshes[mi].normals); }
             for (Polyline& p : c.s.polylines) zero(p.points);
             return r;
         }},
        {"body-kind", [](Ctx& c, std::string&) {
             bool r = false;
             for (Mesh& m : c.s.meshes) { r |= m.kind != BodyKind::Unknown; m.kind = BodyKind::Unknown; }
             return r;
         }},
        {"degenerate-triangles", [](Ctx& c, std::string& problem) {
             if (!c.is("3mf")) return problem = "degenerate-triangles is a loss of 3MF only", false;
             bool r = false;  // triangles with a repeated index go; a group keeps the triangles that remain of it
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points) continue;
                 std::vector<std::uint32_t> before(m.triangle_count() + 1, 0), kept;
                 for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                     const std::uint32_t* i = &m.indices[t * 3];
                     const bool keep = i[0] != i[1] && i[1] != i[2] && i[0] != i[2];
                     before[t + 1] = before[t] + keep;
                     if (keep) kept.insert(kept.end(), i, i + 3);
                 }
                 if (kept.size() == m.indices.size()) continue;
                 r = true;
                 for (FaceGroup& g : m.groups) g = {before[g.first], before[g.first + g.count] - before[g.first], g.color};
                 m.indices = std::move(kept);
             }
             return r;
         }},
        {"empty-meshes", [](Ctx& c, std::string&) {
             bool r = false;
             for (std::uint32_t mi : c.instances)
                 if (c.s.meshes[mi].positions.empty()) {
                     r = true;
                     if (c.is("gltf")) c.dropped.insert(mi);  // a primitive has at least one vertex
                 }
             if (c.is("3mf"))  // a mesh needs vertices and triangles (a point cloud is the loss point-clouds)
                 for (std::uint32_t mi : c.instances) {
                     const Mesh& m = c.s.meshes[mi];
                     if ((m.topology == Topology::Points && m.positions.empty()) || (m.topology == Topology::Triangles && m.indices.empty())) { r = true; c.dropped.insert(mi); }
                 }
             return r;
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
        {"unreferenced-meshes", [](Ctx& c, std::string&) {
             if (c.is("gltf") || c.is("3mf"))
                 for (std::uint32_t i = 0; i < c.src.meshes.size(); ++i)
                     if (!c.meshes.count(i)) c.dropped.insert(i);  // a glTF mesh is instantiated by nodes only
             return c.meshes.size() < c.src.meshes.size();
         }},
        {"unreferenced-polylines", [](Ctx& c, std::string&) {
             std::set<std::uint32_t> used;
             for (const Node& n : c.s.nodes) used.insert(n.polylines.begin(), n.polylines.end());
             const bool r = used.size() < c.s.polylines.size();
             if (c.is("gltf") || c.is("3mf")) map_polylines(c.s, [](const Polyline& p) { return std::vector<Polyline>{p}; });  // only the referenced ones remain
             return r;
         }},
        {"mesh-boundaries", [](Ctx& c, std::string&) { return c.instances.size() > 1; }},
        {"topology", [](Ctx& c, std::string&) {
             bool points = false, triangles = false, bare = false;
             for (std::uint32_t mi : c.instances) {
                 const Mesh& m = c.src.meshes[mi];
                 (m.topology == Topology::Points ? points : triangles) |= !m.positions.empty();
                 bare |= is_bare(m);
             }
             if (c.is("gltf")) {  // a triangle mesh without triangles is written as points; meshes of both kinds are separate primitives
                 for (std::uint32_t mi : c.meshes)
                     if (is_bare(c.s.meshes[mi])) c.s.meshes[mi].topology = Topology::Points;
                 return bare;
             }
             return bare || (!c.is("obj") && points && triangles);
         }},
        {"point-clouds", [](Ctx& c, std::string& problem) {
             if (c.is("3mf")) {  // a mesh needs triangles
                 bool dropped = false;
                 for (std::uint32_t mi : c.meshes)
                     if (c.s.meshes[mi].topology == Topology::Points && !c.s.meshes[mi].positions.empty()) { c.dropped.insert(mi); dropped = true; }
                 return dropped;
             }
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
             if (c.is("stl") || c.is("3mf")) {  // a facet has one colour: the first corner's
                 for (std::uint32_t mi : c.meshes) {
                     Mesh& m = c.s.meshes[mi];
                     if (m.topology == Topology::Points || m.colors.empty() || c.dropped.count(mi)) continue;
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
             if (c.is("gltf") || c.is("3mf")) {
                 for (std::uint32_t mi : c.meshes)
                     if (!c.dropped.count(mi)) r |= c.is("3mf") ? threemf_decoder_form(c.s.meshes[mi]) : gltf_decoder_form(c.s.meshes[mi]);
                 return r;
             }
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
             if (c.is("3mf")) {  // the core specification has no normals
                 bool r = false;
                 for (std::uint32_t mi : c.meshes)
                     if (!c.dropped.count(mi) && !c.s.meshes[mi].normals.empty()) { c.s.meshes[mi].normals.clear(); r = true; }
                 return r;
             }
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
             if (c.is("gltf")) return map_polylines(c.s, [](const Polyline& p) { return p.points.size() >= 6 ? std::vector<Polyline>{p} : std::vector<Polyline>(); });
             if (c.is("3mf")) return map_polylines(c.s, [](const Polyline&) { return std::vector<Polyline>(); });
             if (c.is("obj")) return map_polylines(c.s, [](const Polyline& p) { return p.points.size() >= 6 ? std::vector<Polyline>{p} : std::vector<Polyline>(); });
             if (c.is("ply"))  // edges of two points: longer polylines are split, shorter ones dropped
                 return map_polylines(c.s, [](const Polyline& p) {
                     std::vector<Polyline> out;
                     for (std::size_t i = 0; i + 5 < p.points.size(); i += 3) out.push_back({{p.points.begin() + std::ptrdiff_t(i), p.points.begin() + std::ptrdiff_t(i) + 6}, p.color});
                     return out;
                 });
             return problem = "polylines is not a loss of this format", false;
         }},
        {"mesh-instancing", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf")) return problem = "mesh-instancing is a loss of glTF only", false;
             return gltf_instancing(c);
         }},
        {"mesh-name-sharing", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf")) return problem = "mesh-name-sharing is a loss of glTF only", false;
             bool r = false;  // the meshes of a node are the primitives of one glTF mesh, named after the first
             for (const Node& n : c.s.nodes) {
                 std::vector<std::uint32_t> kept;
                 for (std::uint32_t mi : n.meshes) if (!c.dropped.count(mi)) kept.push_back(mi);
                 for (std::uint32_t mi : kept)
                     if (c.s.meshes[mi].name != c.s.meshes[kept.front()].name) {
                         r = true;
                         c.s.meshes[mi].name = c.s.meshes[kept.front()].name;
                     }
             }
             return r;
         }},
        {"empty-nodes", [](Ctx& c, std::string& problem) {
             if (!c.is("3mf")) return problem = "empty-nodes is a loss of 3MF only", false;
             return threemf_prune(c);
         }},
        {"mesh-nodes", [](Ctx& c, std::string& problem) {
             if (!c.is("3mf")) return problem = "mesh-nodes is a loss of 3MF only", false;
             return threemf_mesh_nodes(c);
         }},
        {"unnamed-meshes", [](Ctx& c, std::string& problem) {
             if (!c.is("3mf")) return problem = "unnamed-meshes is a loss of 3MF only", false;
             return threemf_unnamed(c);
         }},
        {"name-encoding", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf") && !c.is("3mf")) return problem = "name-encoding is a loss of glTF and 3MF only", false;
             bool r = false;
             for (Node& n : c.s.nodes) { const std::string k = c.is("3mf") ? xml_clean(n.name) : utf8_clean(n.name); r |= k != n.name; n.name = k; }
             for (Mesh& m : c.s.meshes) { const std::string k = c.is("3mf") ? xml_clean(m.name) : utf8_clean(m.name); r |= k != m.name; m.name = k; }
             return r;
         }},
        {"mesh-names", [](Ctx& c, std::string&) {
             for (std::uint32_t mi : c.instances) if (!c.s.meshes[mi].name.empty()) return true;
             return false;
         }},
    };
    return table;
}

}  // namespace

Scene apply_losses(const Scene& input, const std::string& encoder, const std::string& variant, const std::vector<std::string>& features, std::string& problem) {
    Scene s = input;
    Ctx c{s, input, encoder, variant, {}, {}, {}};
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
    if (!c.dropped.empty()) remove_meshes(s, c.dropped);
    for (const std::string& f : left)
        if (problem.empty()) problem = "the encoder reported '" + f + "', which has no model of what it loses";
    return s;
}

}  // namespace testsupport::rt
