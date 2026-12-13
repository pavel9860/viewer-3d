#include "support/loss_model.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <functional>
#include <map>
#include <set>

#include "cadcore/traverse.hpp"
#include "codec/draco/octahedron.hpp"
#include "codec/draco/quantization.hpp"
#include "formats/dxf/transform.hpp"
#include "core/scene_compare.hpp"
#include "formats/catia/tessellation_format.hpp"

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
    bool skip = false;                     // set by a handler of another format's stage: the key is left for a later entry
    std::set<std::string> features;        // every key the encoder reported
    bool is(const char* encoder) const { return id == encoder; }
    bool uvr() const { return id == "3dxml" && variant == "uvr"; }  // 3DXML with binary (CFV3) representations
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

// Every triangle with its own three vertices (positions, normals, colours follow; per-triangle normals become per-corner ones).
void unshare(Mesh& m) {
    Mesh out = m;
    out.positions.clear();
    out.normals.clear();
    out.triangle_normals.clear();
    out.colors.clear();
    const bool normals = m.has_normals();
    for (std::size_t i = 0; i < m.indices.size(); ++i) {
        const std::size_t v = m.indices[i];
        out.positions.insert(out.positions.end(), &m.positions[v * 3], &m.positions[v * 3] + 3);
        if (normals) {
            const float* n = m.corner_normal(i / 3, i % 3);
            out.normals.insert(out.normals.end(), n, n + 3);
        }
        if (!m.colors.empty()) out.colors.insert(out.colors.end(), &m.colors[v * 4], &m.colors[v * 4] + 4);
        out.indices[i] = std::uint32_t(i);
    }
    m = std::move(out);
}

// The mesh as an encoder that stores normals per vertex receives it: per-triangle normals become vertex normals, a vertex whose
// triangles disagree gets a copy per distinct normal (appended after the mesh's vertices), unused vertices keep 0 0 0.
void facet_to_vertex_normals(Mesh& m) {
    if (m.triangle_normals.empty()) return;
    const std::size_t nv = m.vertex_count();
    std::vector<std::vector<std::pair<std::array<float, 3>, std::uint32_t>>> seen(nv);   // per vertex: normal -> vertex carrying it
    std::vector<float> normals(nv * 3, 0.0f);
    for (std::size_t t = 0; t < m.triangle_count(); ++t) {
        std::array<float, 3> n;
        std::memcpy(n.data(), &m.triangle_normals[t * 3], 12);
        for (std::size_t k = 0; k < 3; ++k) {
            std::uint32_t& v = m.indices[t * 3 + k];
            auto& list = seen[v];
            auto it = std::find_if(list.begin(), list.end(), [&](const auto& e) { return std::memcmp(e.first.data(), n.data(), 12) == 0; });
            if (it != list.end()) { v = it->second; continue; }
            const std::uint32_t at = list.empty() ? v : std::uint32_t(normals.size() / 3);
            if (!list.empty()) {
                m.positions.insert(m.positions.end(), m.positions.begin() + std::ptrdiff_t(v) * 3, m.positions.begin() + std::ptrdiff_t(v) * 3 + 3);
                if (!m.colors.empty()) m.colors.insert(m.colors.end(), m.colors.begin() + std::ptrdiff_t(v) * 4, m.colors.begin() + std::ptrdiff_t(v) * 4 + 4);
                normals.insert(normals.end(), n.begin(), n.end());
            } else {
                std::memcpy(&normals[std::size_t(v) * 3], n.data(), 12);
            }
            list.push_back({n, at});
            v = at;
        }
    }
    m.normals = std::move(normals);
    m.triangle_normals.clear();
}

bool facet_normals_zero(const Mesh& m) {
    for (std::size_t t = 0; t < m.triangle_count(); ++t) {
        const float* n = m.corner_normal(t, 0);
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

// The text with every byte that does not belong to a well-formed UTF-8 sequence of an accepted code point replaced by `replacement`.
std::string utf8_filter(const std::string& s, const char* replacement, const std::function<bool(unsigned)>& accept) {
    std::string out;
    for (std::size_t i = 0; i < s.size();) {
        const auto c = static_cast<unsigned char>(s[i]);
        const std::size_t n = c < 0x80 ? 1 : c >= 0xF0 && c <= 0xF4 ? 4 : c >= 0xE0 && c < 0xF0 ? 3 : c >= 0xC2 && c < 0xE0 ? 2 : 0;
        bool ok = n != 0 && i + n <= s.size();
        for (std::size_t k = 1; ok && k < n; ++k) ok = (static_cast<unsigned char>(s[i + k]) & 0xC0) == 0x80;
        unsigned cp = c;
        if (ok && n == 2) cp = (c & 31u) << 6 | (static_cast<unsigned char>(s[i + 1]) & 63u);
        if (ok && n == 3) {
            cp = (c & 15u) << 12 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 6 | (static_cast<unsigned char>(s[i + 2]) & 63u);
            ok = cp >= 0x800 && (cp < 0xD800 || cp > 0xDFFF);
        }
        if (ok && n == 4) {
            cp = (c & 7u) << 18 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 12 | (static_cast<unsigned char>(s[i + 2]) & 63u) << 6 | (static_cast<unsigned char>(s[i + 3]) & 63u);
            ok = cp >= 0x10000 && cp <= 0x10FFFF;
        }
        if (ok && accept(cp)) { out.append(s, i, n); i += n; }
        else { out += replacement; ++i; }
    }
    return out;
}

// JSON text is UTF-8: every byte that does not belong to a well-formed sequence reads back as U+FFFD.
std::string utf8_clean(const std::string& s) { return utf8_filter(s, "\xEF\xBF\xBD", [](unsigned) { return true; }); }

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
    return utf8_filter(s, "\xEF\xBF\xBD", [](unsigned cp) { return cp >= 0x20 || cp == 9 || cp == 10 || cp == 13 ? cp != 0xFFFE && cp != 0xFFFF : false; });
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


// --- DXF --------------------------------------------------------------------------------------------------------------
//
// The scene a decode of a DXF gives, step by step (each step is the effect of one loss key; the file is: a block per node, an
// INSERT per child, the decoder makes a node over the block's node for every INSERT).

constexpr const char* kDxfModelSpace = "Model space";
constexpr const char* kPointsSuffix = " (points)";

bool dxf_matrix_ok(const Matrix4& m) {
    formats::autocad::InsertPlacement p;
    return formats::autocad::decompose_insert(m, p);
}

// A block name: no control characters or < > / \ " : ; ? * | , = `, only UTF-8, no blank at either end, not empty.
std::string dxf_name(const std::string& name) {
    std::string out = utf8_filter(name, "_", [](unsigned cp) { return cp >= 0x20 && !(cp < 0x80 && std::strchr("<>/\\\":;?*|,=`", int(cp)) != nullptr); });
    for (std::size_t i = 0; i < out.size() && out[i] == ' '; ++i) out[i] = '_';
    for (std::size_t i = out.size(); i-- > 0 && out[i] == ' ';) out[i] = '_';
    return out.empty() ? "unnamed" : out;
}

bool ends_with(const std::string& s, const std::string& suffix) { return s.size() >= suffix.size() && s.compare(s.size() - suffix.size(), suffix.size(), suffix) == 0; }

// A mesh a DXF holds as POINT entities: a point cloud, or a triangle mesh without triangles (a mesh without vertices is not written).
bool dxf_points(const Mesh& m) { return !m.positions.empty() && (m.topology == Topology::Points || m.indices.empty()); }

// The root as the model space holds it: named "Model space", no transform (it multiplies into the children and the geometry moves to a node
// of its own), the geometry stays when the transform is the identity.
bool dxf_root(Scene& s) {
    bool r = false;
    if (s.nodes.empty()) {
        s.nodes.emplace_back();
        for (std::uint32_t i = 0; i < s.meshes.size(); ++i) s.nodes[0].meshes.push_back(i);
        for (std::uint32_t i = 0; i < s.polylines.size(); ++i) s.nodes[0].polylines.push_back(i);
        r = true;
    }
    if (s.nodes[0].transform != kIdentity) return gltf_root(s, kDxfModelSpace) || r;
    r |= s.nodes[0].name != kDxfModelSpace;
    s.nodes[0].name = kDxfModelSpace;
    return r;
}

// The meshes of a node a block holds: at most a triangle mesh named like the block and then a point cloud named like it + " (points)".
bool dxf_fits(const Ctx& c, const Node& n) {
    const std::vector<std::uint32_t> wm = written_meshes(c, n);
    std::size_t at = 0;
    if (at < wm.size() && !dxf_points(c.s.meshes[wm[at]])) {
        if (c.s.meshes[wm[at]].name != n.name) return false;
        ++at;
    }
    if (at < wm.size() && dxf_points(c.s.meshes[wm[at]])) {
        if (c.s.meshes[wm[at]].name != n.name + kPointsSuffix) return false;
        ++at;
    }
    return at == wm.size();
}

// Every other mesh gets a node of its own before the node's children, named like the mesh (a point cloud: without the suffix).
bool dxf_mesh_nodes(Ctx& c) {
    bool changed = false;
    for (std::uint32_t id : reachable_nodes(c.s)) {
        const std::vector<std::uint32_t> wm = written_meshes(c, c.s.nodes[id]);
        if (wm.empty() || dxf_fits(c, c.s.nodes[id])) continue;
        std::vector<std::uint32_t> kids;
        for (std::uint32_t mi : wm) {
            Node k;
            k.name = c.s.meshes[mi].name;
            if (dxf_points(c.s.meshes[mi]) && ends_with(k.name, kPointsSuffix)) k.name.resize(k.name.size() - std::strlen(kPointsSuffix));
            k.meshes = {mi};
            kids.push_back(std::uint32_t(c.s.nodes.size()));
            c.s.nodes.push_back(std::move(k));
        }
        Node& n = c.s.nodes[id];
        kids.insert(kids.end(), n.children.begin(), n.children.end());
        n.children = std::move(kids);
        n.meshes.clear();
        changed = true;
    }
    return changed;
}

// A node that is only the INSERT of its one child: no geometry, the child has no transform and the same name.
bool dxf_wrapper(const Ctx& c, const Node& x) {
    if (!written_meshes(c, x).empty() || !x.polylines.empty() || x.children.size() != 1) return false;
    const Node& k = c.s.nodes[x.children[0]];
    return k.transform == kIdentity && k.name == x.name;
}

// Every child of a block becomes an INSERT node over a node of its own block (nodes that are one already stay): a node with a transform
// is copied for it without, the node of a block has none.
bool dxf_blocks(Ctx& c) {
    bool changed = false;
    std::set<std::uint32_t> done;
    std::map<std::uint32_t, std::uint32_t> block_of;   // a node with a transform: its copy without
    auto process = [&](auto&& self, std::uint32_t b) -> void {
        if (!done.insert(b).second) return;
        for (std::size_t i = 0; i < c.s.nodes[b].children.size(); ++i) {
            const std::uint32_t x = c.s.nodes[b].children[i];
            if (dxf_wrapper(c, c.s.nodes[x])) {
                self(self, c.s.nodes[x].children[0]);
                continue;
            }
            std::uint32_t blk = x;
            if (c.s.nodes[x].transform != kIdentity) {
                auto it = block_of.find(x);
                if (it == block_of.end()) {
                    Node copy = c.s.nodes[x];
                    copy.transform = kIdentity;
                    c.s.nodes.push_back(std::move(copy));
                    it = block_of.emplace(x, std::uint32_t(c.s.nodes.size() - 1)).first;
                }
                blk = it->second;
            }
            Node w;
            w.name = c.s.nodes[x].name;
            w.transform = c.s.nodes[x].transform;
            w.children = {blk};
            c.s.nodes.push_back(std::move(w));
            c.s.nodes[b].children[i] = std::uint32_t(c.s.nodes.size() - 1);
            changed = true;
            self(self, blk);
        }
    };
    if (!c.s.nodes.empty()) process(process, 0);
    return changed;
}

// The blocks of the paired tree: INSERT nodes (children of a block) over block nodes. The block nodes in preorder, each once.
std::vector<std::uint32_t> dxf_block_nodes(const Scene& s) {
    std::vector<std::uint32_t> out;
    std::set<std::uint32_t> seen;
    auto visit = [&](auto&& self, std::uint32_t b) -> void {
        if (!seen.insert(b).second) return;
        out.push_back(b);
        for (std::uint32_t w : s.nodes[b].children)
            if (!s.nodes[w].children.empty()) self(self, s.nodes[w].children[0]);
    };
    if (!s.nodes.empty()) visit(visit, 0);
    return out;
}

// Block nodes with the same name, geometry and INSERTs (transform and block) are one block: the decoder reads an INSERT of a block as a
// node over the node of that block.
bool dxf_equal_blocks(Ctx& c) {
    std::map<std::vector<std::uint64_t>, std::uint32_t> classes;
    std::map<std::uint32_t, std::uint32_t> canonical;   // block node -> the node that stands for its class
    std::map<std::string, std::uint64_t> names;
    bool changed = false;
    auto name_id = [&](const std::string& n) { return names.emplace(n, names.size()).first->second; };
    auto visit = [&](auto&& self, std::uint32_t b) -> std::uint32_t {
        const auto known = canonical.find(b);
        if (known != canonical.end()) return known->second;
        Node& n = c.s.nodes[b];
        std::vector<std::uint64_t> key{name_id(n.name)};
        const std::vector<std::uint32_t> wm = written_meshes(c, n);
        key.push_back(wm.size());
        key.insert(key.end(), wm.begin(), wm.end());
        key.push_back(n.polylines.size());
        key.insert(key.end(), n.polylines.begin(), n.polylines.end());
        for (std::uint32_t w : c.s.nodes[b].children) {
            const std::uint32_t blk = self(self, c.s.nodes[w].children[0]);
            c.s.nodes[w].children[0] = blk;
            for (double v : c.s.nodes[w].transform) {
                std::uint64_t bits;
                std::memcpy(&bits, &v, 8);
                key.push_back(bits);
            }
            key.push_back(blk);
        }
        const auto it = classes.emplace(key, b);
        changed |= !it.second;
        return canonical[b] = it.first->second;
    };
    if (!c.s.nodes.empty()) visit(visit, 0);
    return changed;
}

// A mesh or polyline that several blocks (or one block twice) list is read back as one copy per block.
bool dxf_instancing(Ctx& c) {
    bool r = false;
    std::set<std::uint32_t> meshes, lines;
    for (std::uint32_t b : dxf_block_nodes(c.s)) {
        Node& n = c.s.nodes[b];
        for (std::uint32_t& mi : n.meshes) {
            if (c.dropped.count(mi) || meshes.insert(mi).second) continue;
            c.s.meshes.push_back(c.s.meshes[mi]);
            mi = std::uint32_t(c.s.meshes.size() - 1);
            r = true;
        }
        for (std::uint32_t& li : n.polylines) {
            if (lines.insert(li).second) continue;
            c.s.polylines.push_back(c.s.polylines[li]);
            li = std::uint32_t(c.s.polylines.size() - 1);
            r = true;
        }
    }
    return r;
}

// Blocks are named in order of first appearance; a name another block has (ignoring case) gets _2, _3, ...; the INSERT nodes, the block's
// triangle mesh and its point cloud take the block's name.
bool dxf_collisions(Ctx& c) {
    bool r = false;
    std::set<std::string> used;
    std::set<std::uint32_t> seen;
    auto upper = [](std::string n) { for (char& ch : n) if (ch >= 'a' && ch <= 'z') ch = char(ch - 'a' + 'A'); return n; };
    auto visit = [&](auto&& self, std::uint32_t b) -> void {
        if (!seen.insert(b).second) return;
        Node& n = c.s.nodes[b];
        if (b != 0) {
            std::string name = n.name;
            for (unsigned k = 2; used.count(upper(name)); ++k) name = n.name + "_" + std::to_string(k);
            used.insert(upper(name));
            if (name != n.name) {
                r = true;
                for (std::uint32_t mi : written_meshes(c, n)) c.s.meshes[mi].name = dxf_points(c.s.meshes[mi]) ? name + kPointsSuffix : name;
                n.name = name;
            }
        }
        for (std::uint32_t w : c.s.nodes[b].children) {
            const std::uint32_t blk = c.s.nodes[w].children[0];
            self(self, blk);
            c.s.nodes[w].name = c.s.nodes[blk].name;
        }
    };
    if (!c.s.nodes.empty()) visit(visit, 0);
    return r;
}

// What a reader makes of the colours of a triangle mesh: one run is the mesh colour, several are groups (equal neighbours merged) and the
// mesh colour is the default.
bool dxf_decoder_form(Mesh& m) {
    bool exact;
    std::vector<Run> runs;
    for (const Run& r : runs_of(m, exact)) {
        if (!runs.empty() && runs.back().color == r.color) runs.back().count += r.count;
        else runs.push_back(r);
    }
    if (runs.empty()) return false;
    std::vector<FaceGroup> groups;
    Color color = kDefault;
    if (runs.size() == 1) color = runs[0].color;
    else
        for (const Run& r : runs) groups.push_back({r.first, r.count, r.color});
    const bool changed = !(color == m.color) || groups.size() != m.groups.size() ||
                         !std::equal(groups.begin(), groups.end(), m.groups.begin(), [](const FaceGroup& a, const FaceGroup& b) { return a.first == b.first && a.count == b.count && a.color == b.color; });
    m.color = color;
    m.groups = std::move(groups);
    return changed;
}

// --- Draco -------------------------------------------------------------------------------------------------------------

// A triangle mesh with a face colour other than the default (groups as runs_of resolves them, else the mesh colour), or a
// point cloud / mesh without triangles whose own colour is not the default.
bool drc_face_colored(const Mesh& m) {
    if (m.topology == Topology::Triangles && !m.indices.empty()) {
        bool exact;
        for (const Run& r : runs_of(m, exact))
            if (!(r.color == kDefault)) return true;
        return false;
    }
    return !(m.color == kDefault);
}

// Colours where the mesh has none: the corners of a triangle mesh get the colour of their face (vertices of faces of
// several colours are split per corner, vertices no triangle uses keep the mesh colour), points their mesh colour.
void drc_fill_colors(Mesh& m) {
    const Color mc = m.color;
    if (m.topology != Topology::Triangles || m.indices.empty()) {
        for (std::size_t v = 0; v < m.vertex_count(); ++v) m.colors.insert(m.colors.end(), {mc.r, mc.g, mc.b, mc.a});
        return;
    }
    bool exact;
    std::vector<Color> fc;
    for (const Run& r : runs_of(m, exact)) fc.insert(fc.end(), r.count, r.color);
    std::vector<char> used(m.vertex_count(), 0);
    for (std::uint32_t i : m.indices) used[i] = 1;
    std::vector<float> spare_p, spare_n;
    for (std::size_t v = 0; v < m.vertex_count(); ++v)
        if (!used[v]) {
            spare_p.insert(spare_p.end(), &m.positions[v * 3], &m.positions[v * 3] + 3);
            if (!m.normals.empty()) spare_n.insert(spare_n.end(), &m.normals[v * 3], &m.normals[v * 3] + 3);
            else if (m.has_normals()) spare_n.insert(spare_n.end(), 3, 0.0f);   // facet normals: a vertex no facet uses has none
        }
    unshare(m);
    for (std::size_t t = 0; t < m.triangle_count(); ++t)
        for (int k = 0; k < 3; ++k) m.colors.insert(m.colors.end(), {fc[t].r, fc[t].g, fc[t].b, fc[t].a});
    m.positions.insert(m.positions.end(), spare_p.begin(), spare_p.end());
    m.normals.insert(m.normals.end(), spare_n.begin(), spare_n.end());
    for (std::size_t v = 0; v < spare_p.size() / 3; ++v) m.colors.insert(m.colors.end(), {mc.r, mc.g, mc.b, mc.a});
}

// Removes the vertices no triangle uses; true when there were any.
bool drc_drop_unused(Mesh& m) {
    std::vector<std::uint32_t> id(m.vertex_count(), 0xFFFFFFFFu);
    std::uint32_t k = 0;
    for (std::uint32_t i : m.indices) id[i] = 0;
    for (std::uint32_t& x : id) if (x == 0) x = k++;
    if (k == m.vertex_count()) return false;
    Mesh out = m;
    out.positions.clear();
    out.normals.clear();
    out.colors.clear();
    for (std::size_t v = 0; v < id.size(); ++v) {
        if (id[v] == 0xFFFFFFFFu) continue;
        out.positions.insert(out.positions.end(), &m.positions[v * 3], &m.positions[v * 3] + 3);
        if (!m.normals.empty()) out.normals.insert(out.normals.end(), &m.normals[v * 3], &m.normals[v * 3] + 3);
        if (!m.colors.empty()) out.colors.insert(out.colors.end(), &m.colors[v * 4], &m.colors[v * 4] + 4);
    }
    for (std::uint32_t& i : out.indices) i = id[i];
    m = std::move(out);
    return true;
}

// What a Draco reader returns, as compared: the scene merged in world space (one triangle mesh, one point list), the
// quantized variants with every position and normal as the documented quantizer
// writes and the decoder reads it (codec/draco/quantization.hpp, octahedron.hpp).
void drc_decoder_form(Ctx& c, std::string& problem) {
    Scene f = compare::flatten(c.s, c.features.count("topology") > 0);
    Mesh* tris = nullptr;
    Mesh* pts = nullptr;
    for (Mesh& m : f.meshes) (m.topology == Topology::Points ? pts : tris) = &m;
    auto note = [&](const std::string& p) { if (problem.empty()) problem = p; };
    const compare::Capability cap = compare::capability_of("drc", c.variant);
    std::vector<Mesh*> lists;
    for (Mesh* m : {tris, pts}) if (m) lists.push_back(m);
    // Quantization needs finite values: the encoder writes the others (world space) as 0.
    std::size_t non_finite = 0;
    if (cap.position_bits)
        for (Mesh* m : lists)
            for (auto* v : {&m->positions, &m->normals})
                for (float& x : *v)
                    if (!std::isfinite(x)) { x = 0.0f; ++non_finite; }
    if (c.features.count("non-finite") != (non_finite > 0))
        note(non_finite ? "non-finite values are changed without a report" : "the encoder reported 'non-finite' but every value is finite");
    std::vector<float> stored;  // the positions the encoder quantizes: every point it writes
    for (Mesh* m : lists) stored.insert(stored.end(), m->positions.begin(), m->positions.end());
    if (c.features.count("position-quantization") != (cap.position_bits && !stored.empty()))
        note("position-quantization reported " + std::string(c.features.count("position-quantization") ? "for nothing to quantize" : "nowhere, but positions are quantized"));
    if (cap.position_bits && !stored.empty()) {
        const codec::draco::Quantization q = codec::draco::Quantization::fit(stored.data(), stored.size() / 3, 3, cap.position_bits);
        for (Mesh* m : lists)
            for (std::size_t i = 0; i < m->positions.size(); ++i) m->positions[i] = q.value(q.quantize(m->positions[i], int(i % 3)), int(i % 3));
    }
    bool normals = false;
    for (Mesh* m : lists) normals |= !m->normals.empty();
    if (c.features.count("normal-quantization") != (cap.normal_bits && normals))
        note("normal-quantization reported " + std::string(c.features.count("normal-quantization") ? "without normals" : "nowhere, but normals are quantized"));
    if (cap.normal_bits && normals) {
        codec::draco::Octahedron oct;
        oct.set_bits(cap.normal_bits);
        for (Mesh* m : lists)
            for (std::size_t i = 0; i + 2 < m->normals.size(); i += 3) {
                std::int32_t st[2];
                oct.from_vector(&m->normals[i], st[0], st[1]);
                oct.to_unit_vector(st[0], st[1], &m->normals[i]);
            }
    }
    if (tris) drc_drop_unused(*tris);  // they are in the point list when they count as points (flatten), and flatten would add them again
    c.s = std::move(f);
}

// --- CGR --------------------------------------------------------------------------------------------------------------

// A mesh the CGR encoder writes: triangles with at least one that does not repeat a point index.
bool cgr_written(const Mesh& m) {
    if (m.topology == Topology::Points) return false;
    for (std::size_t t = 0; t < m.triangle_count(); ++t) {
        const std::uint32_t* i = &m.indices[t * 3];
        if (i[0] != i[1] && i[1] != i[2] && i[0] != i[2]) return true;
    }
    return false;
}

// A written face carries the solid flag or not: a written mesh of neither kind is read back as a surface.
bool cgr_kinds(Ctx& c) {
    bool r = false;
    for (std::uint32_t mi : c.meshes) {
        Mesh& m = c.s.meshes[mi];
        if (!cgr_written(m) || m.kind != BodyKind::Unknown) continue;
        r = true;
        m.kind = BodyKind::Surface;
    }
    return r;
}

// What a CGR reader returns, as compared: the scene flattened in world space (a geometry node holds world coordinates),
// every non-finite coordinate written as 0.
void cgr_decoder_form(Ctx& c, std::string& problem) {
    Scene f = compare::flatten(c.s, false);
    std::size_t non_finite = 0;
    auto zero = [&](std::vector<float>& v) {
        for (float& x : v)
            if (!std::isfinite(x)) { x = 0.0f; ++non_finite; }
    };
    for (Mesh& m : f.meshes) zero(m.positions);
    for (Polyline& p : f.polylines) zero(p.points);
    if (c.features.count("non-finite") != (non_finite > 0) && problem.empty())
        problem = non_finite ? "non-finite values are changed without a report" : "the encoder reported 'non-finite' but every value is finite";
    // Normals (world space, as flatten has them) through the CGR normal code; the vertices of meshes without normals stay
    // 0 0 0 in the flat mesh (no normal block), in the order flatten emits them.
    std::vector<char> coded;
    for_each_node(c.s, [&](const Node& n, const Matrix4&) {
        for (std::uint32_t mi : n.meshes) {
            const Mesh& m = c.s.meshes[mi];
            if (m.topology != Topology::Points) coded.insert(coded.end(), m.vertex_count(), !m.normals.empty());
        }
    });
    bool normals = false;
    for (Mesh& m : f.meshes) {
        if (m.topology == Topology::Points || m.normals.empty()) continue;
        for (std::size_t v = 0; v < coded.size() && 3 * v + 2 < m.normals.size(); ++v) {
            if (!coded[v]) continue;
            normals = true;
            const auto code = formats::catia::tess::encode_normal(&m.normals[3 * v]);
            formats::catia::tess::decode_normal(code.code, code.a, code.b, &m.normals[3 * v]);
        }
    }
    if (c.features.count("normal-quantization") != normals && problem.empty())
        problem = normals ? "normals are quantized without a report" : "the encoder reported 'normal-quantization' without normals";
    c.s = std::move(f);
}

// --- 3D XML -----------------------------------------------------------------------------------------------------------
//
// What the 3DXML decoder gives back (encode/threedxml.cpp states the mapping): built from the scene left by the other losses
// (dropped meshes removed, transforms that are no 3x4 affine matrix already the identity, names XML text). Each structural key
// must be reported exactly when the construction needs it.

// A representation file name a mesh name may claim: <name>.3DRep of printable ASCII without / \ : * ? " < > | # %.
bool threedxml_file_name(const std::string& n) {
    const std::string ext = ".3DRep";
    if (n.size() <= ext.size() || n.compare(n.size() - ext.size(), ext.size(), ext) != 0 || n[0] == ' ' || n[0] == '.') return false;
    for (char ch : n)
        if (ch < 0x20 || ch > 0x7e || std::string("/\\:*?\"<>|#%").find(ch) != std::string::npos) return false;
    return true;
}

struct ThreeDxmlForm {
    explicit ThreeDxmlForm(const Scene& scene) : s(scene), roles(scene.nodes.size(), 0), occurrences(scene.nodes.size(), 0) {}
    const Scene& s;
    Scene out;
    std::map<std::uint32_t, std::uint32_t> ref, wrap, rep;     // source node -> expected node
    std::map<std::uint32_t, std::vector<std::uint32_t>> rep_meshes;  // source node of a representation -> expected meshes
    std::vector<std::uint32_t> rep_order;                          // source nodes of the representations, in file order
    std::vector<int> roles, occurrences;
    bool reference_nodes = false;
    std::set<std::uint32_t> used_meshes, used_lines;
    std::size_t mesh_uses = 0, line_uses = 0;

    bool geometry(std::uint32_t x) const { return !s.nodes[x].meshes.empty() || !s.nodes[x].polylines.empty(); }
    std::uint32_t add(Node n) {
        out.nodes.push_back(std::move(n));
        return std::uint32_t(out.nodes.size() - 1);
    }
    std::uint32_t representation(std::uint32_t x) {
        if (auto it = rep.find(x); it != rep.end()) return it->second;
        Node n;
        n.name = s.nodes[x].name;
        for (std::uint32_t mi : s.nodes[x].meshes) {
            out.meshes.push_back(s.meshes[mi]);
            n.meshes.push_back(std::uint32_t(out.meshes.size() - 1));
            used_meshes.insert(mi);
            ++mesh_uses;
        }
        for (std::uint32_t li : s.nodes[x].polylines) {
            out.polylines.push_back(s.polylines[li]);
            n.polylines.push_back(std::uint32_t(out.polylines.size() - 1));
            used_lines.insert(li);
            ++line_uses;
        }
        rep_meshes[x] = n.meshes;
        rep_order.push_back(x);
        return rep[x] = add(std::move(n));
    }
    std::uint32_t reference(std::uint32_t y) {
        if (auto it = ref.find(y); it != ref.end()) return it->second;
        Node n;
        n.name = s.nodes[y].name;
        const std::uint32_t id = ref[y] = add(std::move(n));
        std::vector<std::uint32_t> kids;
        if (s.nodes[y].transform == kIdentity && !geometry(y)) {
            roles[y] |= 1;
            for (std::uint32_t c : s.nodes[y].children) kids.push_back(child(c));
        } else {
            reference_nodes = true;
            kids.push_back(child(y));
        }
        out.nodes[id].children = std::move(kids);
        return id;
    }
    std::uint32_t wrapper(std::uint32_t x) {
        if (auto it = wrap.find(x); it != wrap.end()) return it->second;
        reference_nodes = true;
        Node n;
        n.name = s.nodes[x].name;
        const std::uint32_t id = wrap[x] = add(std::move(n));
        std::vector<std::uint32_t> kids;
        if (geometry(x)) kids.push_back(representation(x));
        for (std::uint32_t c : s.nodes[x].children) kids.push_back(child(c));
        out.nodes[id].children = std::move(kids);
        return id;
    }
    std::uint32_t child(std::uint32_t c) {
        const Node& n = s.nodes[c];
        if (n.children.empty() && n.transform == kIdentity) {
            roles[c] |= 2;
            return representation(c);
        }
        roles[c] |= 4;
        ++occurrences[c];
        Node inst;
        inst.name = n.name;
        inst.transform = n.transform;
        const std::uint32_t id = add(std::move(inst));
        const std::uint32_t target = !geometry(c) && n.children.size() == 1 ? reference(n.children[0]) : wrapper(c);
        out.nodes[id].children = {target};
        return id;
    }
};

void threedxml_decoder_form(Ctx& c, std::string& problem) {
    const Scene& s = c.s;
    if (s.nodes.empty()) return;
    ThreeDxmlForm f(s);
    f.out.format = s.format;
    f.out.unit_to_mm = s.unit_to_mm;
    f.out.warnings = s.warnings;
    f.out.notes = s.notes;
    f.out.nodes.push_back({});
    const Node& n0 = s.nodes[0];
    const bool root_shaped = n0.transform == kIdentity && !f.geometry(0) && n0.children.size() == 1 && n0.name == s.nodes[n0.children[0]].name;
    const std::uint32_t root = f.reference(root_shaped ? n0.children[0] : 0);
    f.out.nodes[0].name = f.out.nodes[root].name;
    f.out.nodes[0].children = {root};
    bool shared = false;
    for (std::size_t x = 0; x < s.nodes.size(); ++x) shared |= f.occurrences[x] > 1 || ((f.roles[x] & 1) + ((f.roles[x] >> 1) & 1) + ((f.roles[x] >> 2) & 1)) > 1;
    // Representation files in writing order (depth first): mesh names claimed first, then the node's name as a file name
    // (encode/threedxml.cpp rep_base) made unique as base_2, base_3, ...
    std::set<std::string> taken;
    std::map<std::string, std::size_t> suffix;  // names given per base so far
    std::map<std::uint32_t, std::string> file;
    for (std::uint32_t x : f.rep_order) {
        const std::vector<std::uint32_t>& ms = f.rep_meshes[x];
        if (ms.empty() || c.uvr()) continue;  // uvr: no claims (mesh names are not stored)
        const std::string& n = f.out.meshes[ms[0]].name;
        bool one = threedxml_file_name(n);
        for (std::uint32_t m : ms) one &= f.out.meshes[m].name == n;
        if (one && taken.insert(n).second) file[x] = n;
    }
    bool renamed = false;
    for (std::uint32_t x : f.rep_order) {
        const std::vector<std::uint32_t>& ms = f.rep_meshes[x];
        if (!file.count(x)) {
            std::string base = s.nodes[x].name.empty() || s.nodes[x].name[0] == ' ' || s.nodes[x].name[0] == '.' ? "rep" + s.nodes[x].name : s.nodes[x].name;
            for (char& ch : base)
                if (ch < 0x20 || ch > 0x7e || std::string("/\\:*?\"<>|#%").find(ch) != std::string::npos) ch = '_';
            std::size_t& k = suffix[base];  // the first free of base, base_2, base_3, ...
            std::string name = k ? base + "_" + std::to_string(k + 1) : base;
            while (taken.count(name + ".3DRep")) name = base + "_" + std::to_string(++k + 1);
            ++k;
            file[x] = name + ".3DRep";
            taken.insert(file[x]);
        }
        for (std::uint32_t m : ms) {
            renamed |= f.out.meshes[m].name != file[x];
            f.out.meshes[m].name = file[x];
        }
    }
    const bool instancing = f.mesh_uses > f.used_meshes.size() || f.line_uses > f.used_lines.size();
    auto check = [&](const char* key, bool happens) {
        if (c.features.count(key) != std::size_t(happens) && problem.empty())
            problem = std::string(key) + (happens ? " happens without a report" : " is reported but does not happen");
    };
    check("root-node", !root_shaped);
    check("reference-nodes", f.reference_nodes);
    check("shared-nodes", shared);
    check("mesh-instancing", instancing);
    if (!c.uvr()) check("mesh-file-names", renamed);
    if (c.uvr()) {
        // Binary representations (encode/threedxml.cpp, variant uvr): a face is a colour run without its degenerate
        // triangles (a run left empty is no face), the mesh colour is the first face's, normals pass through the CFV3
        // normal code, and a representation without geometry is reported by the decoder.
        bool recoloured = false, normals = false;
        for (Mesh& m : f.out.meshes) {
            std::vector<std::uint32_t> before(m.triangle_count() + 1, 0), kept;
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                const std::uint32_t* i = &m.indices[t * 3];
                const bool keep = i[0] != i[1] && i[1] != i[2] && i[0] != i[2];
                before[t + 1] = before[t] + keep;
                if (keep) kept.insert(kept.end(), i, i + 3);
            }
            std::vector<FaceGroup> groups;
            for (const FaceGroup& g : m.groups)
                if (before[g.first + g.count] > before[g.first]) groups.push_back({before[g.first], before[g.first + g.count] - before[g.first], g.color});
            m.indices = std::move(kept);
            m.groups = std::move(groups);
            if (!m.groups.empty()) {
                recoloured |= !(m.color == m.groups[0].color);
                m.color = m.groups[0].color;
            }
            for (std::size_t v = 0; v + 2 < m.normals.size(); v += 3) {
                normals = true;
                const auto code = formats::catia::tess::encode_normal(&m.normals[v]);
                formats::catia::tess::decode_normal(code.code, code.a, code.b, &m.normals[v]);
            }
        }
        check("mesh-color", recoloured);
        check("normal-quantization", normals);
        for (std::uint32_t x : f.rep_order) {
            const Node& n = f.out.nodes[f.rep.at(x)];
            if (n.meshes.empty() && n.polylines.empty()) f.out.warnings.push_back("representation '" + file[x] + "' holds no tessellation");
        }
    }
    c.s = std::move(f.out);
}

using Handler = std::function<bool(Ctx&, std::string&)>;  // returns whether the source contains the loss

// Handlers in the order they must apply.
const std::vector<std::pair<std::string, Handler>>& handlers() {
    static const std::vector<std::pair<std::string, Handler>> table = {
        {"units", [](Ctx& c, std::string&) { const bool r = c.s.unit_to_mm != 1.0; c.s.unit_to_mm = 1.0; return r; }},
        {"warnings", [](Ctx& c, std::string&) { const bool r = !c.s.warnings.empty(); c.s.warnings.clear(); return r; }},
        {"name-encoding", [](Ctx& c, std::string&) {
             if (!c.is("dxf")) return c.skip = true, false;
             bool r = false;   // block names, before the structure that depends on them
             for (Node& n : c.s.nodes) { const std::string k = dxf_name(n.name); r |= k != n.name; n.name = k; }
             for (Mesh& m : c.s.meshes) { const std::string k = dxf_name(m.name); r |= k != m.name; m.name = k; }
             return r;
         }},
        {"point-mesh-names", [](Ctx& c, std::string& problem) {
             if (!c.is("dxf")) return problem = "point-mesh-names is a loss of DXF only", false;
             bool r = false;   // the decoder names a point cloud after its block + " (points)"
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (!dxf_points(m) || ends_with(m.name, kPointsSuffix)) continue;
                 m.name += kPointsSuffix;
                 r = true;
             }
             return r;
         }},
        {"shared-nodes", [](Ctx& c, std::string& problem) {
             if (c.is("3dxml")) return true;  // threedxml_decoder_form()
             if (!c.is("gltf") && !c.is("3mf") && !c.is("dxf")) return problem = "shared-nodes is a loss of glTF, 3MF and DXF only", false;
             return gltf_unshare(c.s);
         }},
        {"root-node", [](Ctx& c, std::string& problem) {
             if (c.is("3dxml")) return true;  // threedxml_decoder_form()
             if (!c.is("gltf") && !c.is("3mf") && !c.is("dxf")) return problem = "root-node is a loss of glTF, 3MF and DXF only", false;
             return c.is("dxf") ? dxf_root(c.s) : gltf_root(c.s, c.is("3mf") ? "build" : "root");
         }},
        {"node-matrix", [](Ctx& c, std::string& problem) {
             if (!c.is("gltf") && !c.is("3mf") && !c.is("dxf") && !c.is("3dxml")) return problem = "node-matrix is a loss of glTF, 3MF, DXF and 3DXML only", false;
             bool r = false;
             for (Node& n : c.s.nodes)
                 if (!(c.is("dxf") ? dxf_matrix_ok(n.transform) : c.is("3mf") || c.is("3dxml") ? threemf_matrix_ok(n.transform) : gltf_matrix_ok(n.transform)) && n.transform != kIdentity) { n.transform = kIdentity; r = true; }
             return r;
         }},
        {"non-finite", [](Ctx& c, std::string& problem) {
             if (c.is("drc") && c.variant != "lossless") return true;  // in world space: drc_decoder_form()
             if (c.is("cgr")) return true;                               // in world space: cgr_decoder_form()
             if (c.uvr()) {  // coordinates (normals pass through the normal code)
                 bool r = false;
                 auto zero = [&](std::vector<float>& v) { for (float& f : v) if (!std::isfinite(f)) { f = 0.0f; r = true; } };
                 for (std::uint32_t mi : c.meshes) zero(c.s.meshes[mi].positions);
                 for (Polyline& p : c.s.polylines) zero(p.points);
                 return r;
             }
             if (!c.is("gltf") && !c.is("3mf") && !c.is("dxf")) return problem = "non-finite is a loss of glTF, 3MF, DXF, CGR, 3DXML uvr and quantized Draco only", false;
             bool r = false;
             auto zero = [&](std::vector<float>& v) { for (float& f : v) if (!std::isfinite(f)) { f = 0.0f; r = true; } };
             for (std::uint32_t mi : c.meshes) { zero(c.s.meshes[mi].positions); zero(c.s.meshes[mi].normals); }
             for (Polyline& p : c.s.polylines) zero(p.points);
             return r;
         }},
        {"body-kind", [](Ctx& c, std::string&) {
             if (c.is("cgr") || c.uvr()) return cgr_kinds(c);
             bool r = false;
             for (Mesh& m : c.s.meshes) {   // the DXF decoder reads triangles as surfaces
                 const BodyKind kept = c.is("dxf") && m.topology == Topology::Triangles && !is_bare(m) && !m.positions.empty() ? BodyKind::Surface : BodyKind::Unknown;
                 r |= m.kind != kept;
                 m.kind = kept;
             }
             return r;
         }},
        {"degenerate-triangles", [](Ctx& c, std::string& problem) {
             if (c.uvr()) {  // dropped after the faces are the colour runs: threedxml_decoder_form()
                 for (std::uint32_t mi : c.meshes) {
                     const Mesh& m = c.s.meshes[mi];
                     if (m.topology == Topology::Points || m.positions.empty()) continue;
                     for (std::size_t t = 0; t < m.indices.size(); t += 3)
                         if (m.indices[t] == m.indices[t + 1] || m.indices[t + 1] == m.indices[t + 2] || m.indices[t] == m.indices[t + 2]) return true;
                 }
                 return false;
             }
             if (!c.is("3mf") && !c.is("cgr")) return problem = "degenerate-triangles is a loss of 3MF, CGR and 3DXML uvr only", false;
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
                     if (c.is("gltf") || c.is("dxf") || c.is("3dxml")) c.dropped.insert(mi);  // a primitive has at least one vertex; a DXF has no entity for a mesh without vertices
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
             if (c.is("gltf") || c.is("3mf") || c.is("dxf") || c.is("3dxml"))
                 for (std::uint32_t i = 0; i < c.src.meshes.size(); ++i)
                     if (!c.meshes.count(i)) c.dropped.insert(i);  // a glTF mesh is instantiated by nodes only
             return c.meshes.size() < c.src.meshes.size();
         }},
        {"unreferenced-polylines", [](Ctx& c, std::string&) {
             std::set<std::uint32_t> used;  // reached from the root, as the encoder counts them (a node nothing links to is not)
             for (std::uint32_t id : reachable_nodes(c.s)) used.insert(c.s.nodes[id].polylines.begin(), c.s.nodes[id].polylines.end());
             const bool r = used.size() < c.s.polylines.size();
             if (c.is("gltf") || c.is("3mf") || c.is("dxf") || c.is("3dxml")) {  // only the polylines reached from the root remain
                 const std::vector<std::uint32_t> reach = reachable_nodes(c.s);
                 for (std::uint32_t id = 0; id < c.s.nodes.size(); ++id)
                     if (std::find(reach.begin(), reach.end(), id) == reach.end()) c.s.nodes[id].polylines.clear();
                 std::map<std::uint32_t, std::uint32_t> at;  // kept polylines in order of first use; one used by several nodes stays one
                 std::vector<Polyline> kept;
                 for (Node& n : c.s.nodes)
                     for (std::uint32_t& li : n.polylines) {
                         const auto it = at.emplace(li, std::uint32_t(kept.size()));
                         if (it.second) kept.push_back(c.s.polylines[li]);
                         li = it.first->second;
                     }
                 c.s.polylines = std::move(kept);
             }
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
             if (c.is("gltf") || c.is("dxf")) {  // a triangle mesh without triangles is written as points; meshes of both kinds are separate primitives
                 for (std::uint32_t mi : c.meshes)
                     if (is_bare(c.s.meshes[mi])) {
                         c.s.meshes[mi].topology = Topology::Points;
                         if (c.is("dxf")) c.s.meshes[mi].groups.clear();   // the groups were of triangles
                     }
                 return bare;
             }
             return bare || (!c.is("obj") && points && triangles);
         }},
        {"unreferenced-vertices", [](Ctx& c, std::string& problem) {
             if (c.is("3dxml")) {  // a mesh without triangles has no Face (uvr: none that does not repeat a point): not written
                 bool r = false;
                 for (std::uint32_t mi : c.meshes) {
                     const Mesh& m = c.s.meshes[mi];
                     if (is_bare(m) || (c.uvr() && m.topology == Topology::Triangles && !m.positions.empty() && !cgr_written(m))) { c.dropped.insert(mi); r = true; }
                 }
                 return r;
             }
             if (!(c.is("drc") && c.variant == "edgebreaker") && !c.is("cgr")) return problem = "unreferenced-vertices is a loss of Draco EdgeBreaker, CGR and 3DXML only", false;
             bool r = false;  // meshes without triangles lose every vertex, triangle meshes those no triangle uses (Draco; CGR stores them)
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points || m.positions.empty()) continue;
                 if (m.indices.empty()) {
                     m.positions.clear();
                     m.normals.clear();
                     m.colors.clear();
                     r = true;
                 } else if (!c.is("cgr")) {
                     r |= drc_drop_unused(m);
                 }
             }
             return r;
         }},
        {"point-clouds", [](Ctx& c, std::string& problem) {
             if (c.is("3mf") || c.is("3dxml")) {  // a mesh needs triangles
                 bool dropped = false;
                 for (std::uint32_t mi : c.meshes)
                     if (c.s.meshes[mi].topology == Topology::Points && !c.s.meshes[mi].positions.empty()) { c.dropped.insert(mi); dropped = true; }
                 return dropped;
             }
             if (!c.is("stl") && !c.is("cgr") && !(c.is("drc") && c.variant == "edgebreaker")) return problem = "point-clouds is not a loss of this format", false;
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
             if (c.is("stl") || c.is("3mf") || c.is("dxf") || c.is("cgr") || c.is("3dxml")) {  // a facet has one colour: the first corner's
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
             } else if (c.is("drc")) {  // one point list with colours: meshes that have no colour of their own get the default face colour
                 for (std::uint32_t mi : c.meshes) {
                     Mesh& m = c.s.meshes[mi];
                     if (!m.colors.empty() || m.positions.empty() || drc_face_colored(m)) continue;
                     drc_fill_colors(m);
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
             if (c.is("3dxml")) {  // the faces are the colour runs: groups in order, gaps in the mesh colour
                 for (std::uint32_t mi : c.meshes) {
                     Mesh& m = c.s.meshes[mi];
                     if (c.dropped.count(mi) || m.topology == Topology::Points || m.indices.empty()) continue;
                     bool exact;
                     const std::vector<Run> runs = runs_of(m, exact);
                     bool same = runs.size() == m.groups.size();
                     for (std::size_t k = 0; same && k < runs.size(); ++k) same = runs[k].first == m.groups[k].first && runs[k].count == m.groups[k].count && runs[k].color == m.groups[k].color;
                     if (same) continue;
                     set_groups(m, runs);
                     r = true;
                 }
                 return r;
             }
             if (c.is("gltf") || c.is("3mf") || c.is("dxf")) {
                 for (std::uint32_t mi : c.meshes) {
                     if (c.dropped.count(mi)) continue;
                     if (c.is("dxf")) r |= c.s.meshes[mi].topology == Topology::Triangles && !c.s.meshes[mi].indices.empty() && dxf_decoder_form(c.s.meshes[mi]);
                     else r |= c.is("3mf") ? threemf_decoder_form(c.s.meshes[mi]) : gltf_decoder_form(c.s.meshes[mi]);
                 }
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
             if (c.is("3mf") || c.is("dxf")) {  // the core specification has no normals; no DXF entity has them
                 bool r = false;
                 for (std::uint32_t mi : c.meshes)
                     if (!c.dropped.count(mi) && !c.s.meshes[mi].normals.empty()) { c.s.meshes[mi].normals.clear(); r = true; }
                 return r;
             }
             if (c.is("drc")) {  // one point list with normals: meshes without get 0 0 0
                 bool r = false;
                 for (std::uint32_t mi : c.meshes) {
                     Mesh& m = c.s.meshes[mi];
                     if (!m.normals.empty() || m.positions.empty()) continue;
                     m.normals.assign(m.positions.size(), 0.0f);
                     r = true;
                 }
                 return r;
             }
             if (c.is("ply") || c.is("off")) {  // one vertex list: meshes without normals get 0 0 0
                 std::size_t with = 0;
                 for (std::uint32_t mi : c.instances) with += c.s.meshes[mi].has_normals();
                 return with > 0 && with < c.instances.size();
             }
             if (!c.is("stl")) return problem = "normals is not a loss of this format", false;
             bool r = false;
             for (std::uint32_t mi : c.meshes) {  // one normal per facet: the first corner's
                 Mesh& m = c.s.meshes[mi];
                 if (m.topology == Topology::Points || m.normals.empty()) continue;
                 bool differs = false;
                 for (std::size_t t = 0; t < m.triangle_count() && !differs; ++t)
                     for (std::size_t k = 1; k < 3; ++k) differs |= std::memcmp(m.corner_normal(t, 0), m.corner_normal(t, k), 12) != 0;
                 if (!differs) continue;
                 std::vector<float> facets;
                 for (std::size_t t = 0; t < m.triangle_count(); ++t) facets.insert(facets.end(), m.corner_normal(t, 0), m.corner_normal(t, 0) + 3);
                 m.normals.clear();
                 m.triangle_normals = std::move(facets);
                 r = true;
             }
             // facet normals of 0 0 0 mean "unset": binary reads one mesh (all zero = no normals), ASCII one per solid
             std::vector<std::uint32_t> with;
             for (std::uint32_t mi : c.meshes)
                 if (c.s.meshes[mi].topology != Topology::Points && c.s.meshes[mi].has_normals()) with.push_back(mi);
             bool all_zero = !with.empty();
             for (std::uint32_t mi : with) all_zero &= facet_normals_zero(c.s.meshes[mi]);
             for (std::uint32_t mi : with)
                 if (c.variant == "ascii" ? facet_normals_zero(c.s.meshes[mi]) : all_zero) {
                     c.s.meshes[mi].normals.clear();
                     c.s.meshes[mi].triangle_normals.clear();
                     r = true;
                 }
             return r;
         }},
        {"polylines", [](Ctx& c, std::string& problem) {
             if (c.is("stl") || c.is("off") || c.is("drc")) return map_polylines(c.s, [](const Polyline&) { return std::vector<Polyline>(); });
             if (c.is("gltf")) return map_polylines(c.s, [](const Polyline& p) { return p.points.size() >= 6 ? std::vector<Polyline>{p} : std::vector<Polyline>(); });
             if (c.is("3mf")) return map_polylines(c.s, [](const Polyline&) { return std::vector<Polyline>(); });
             if (c.is("dxf")) return map_polylines(c.s, [](const Polyline& p) { return p.points.size() >= 6 ? std::vector<Polyline>{p} : std::vector<Polyline>(); });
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
             if (c.is("3dxml")) return true;  // threedxml_decoder_form()
             if (!c.is("gltf") && !c.is("dxf")) return problem = "mesh-instancing is a loss of glTF and DXF only", false;
             return c.is("dxf") ? dxf_instancing(c) : gltf_instancing(c);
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
             if (!c.is("3mf") && !c.is("dxf")) return problem = "mesh-nodes is a loss of 3MF and DXF only", false;
             return c.is("dxf") ? dxf_mesh_nodes(c) : threemf_mesh_nodes(c);
         }},
        {"unnamed-meshes", [](Ctx& c, std::string& problem) {
             if (!c.is("3mf")) return problem = "unnamed-meshes is a loss of 3MF only", false;
             return threemf_unnamed(c);
         }},
        {"name-encoding", [](Ctx& c, std::string& problem) {
             if (c.is("dxf")) return c.skip = true, false;   // done early: the names decide the structure
             if (!c.is("gltf") && !c.is("3mf") && !c.is("3dxml")) return problem = "name-encoding is a loss of glTF, 3MF, DXF and 3DXML only", false;
             bool r = false;
             for (Node& n : c.s.nodes) { const std::string k = c.is("3mf") || c.is("3dxml") ? xml_clean(n.name) : utf8_clean(n.name); r |= k != n.name; n.name = k; }
             for (Mesh& m : c.s.meshes) { const std::string k = c.is("3mf") ? xml_clean(m.name) : utf8_clean(m.name); r |= k != m.name; m.name = k; }
             return r;
         }},
        {"reference-nodes", [](Ctx& c, std::string& problem) {
             if (!c.is("3dxml")) return problem = "reference-nodes is a loss of 3DXML only", false;
             return true;  // threedxml_decoder_form()
         }},
        {"mesh-file-names", [](Ctx& c, std::string& problem) {
             if (!c.is("3dxml") || c.uvr()) return problem = "mesh-file-names is a loss of 3DXML (xml) only", false;
             return true;  // threedxml_decoder_form()
         }},
        {"node-blocks", [](Ctx& c, std::string& problem) {
             if (!c.is("dxf")) return problem = "node-blocks is a loss of DXF only", false;
             return dxf_blocks(c);
         }},
        {"equal-blocks", [](Ctx& c, std::string& problem) {
             if (!c.is("dxf")) return problem = "equal-blocks is a loss of DXF only", false;
             return dxf_equal_blocks(c);
         }},
        {"name-collisions", [](Ctx& c, std::string& problem) {
             if (!c.is("dxf")) return problem = "name-collisions is a loss of DXF only", false;
             return dxf_collisions(c);
         }},
        {"point-colors", [](Ctx& c, std::string& problem) {
             if (!c.is("dxf")) return problem = "point-colors is a loss of DXF only", false;
             bool r = false;   // a point has its entity's colour: a cloud without vertex colours gets its colour, the cloud's own colour is the default
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (c.dropped.count(mi) || !dxf_points(m)) continue;
                 r |= m.colors.empty() || !(m.color == kDefault);
                 if (m.colors.empty())
                     for (std::size_t v = 0; v < m.vertex_count(); ++v) m.colors.insert(m.colors.end(), {m.color.r, m.color.g, m.color.b, m.color.a});
                 m.color = kDefault;
             }
             return r;
         }},
        {"mesh-names", [](Ctx& c, std::string&) {
             for (std::uint32_t mi : c.instances) if (!c.s.meshes[mi].name.empty()) return true;
             return false;
         }},
        {"face-colors", [](Ctx& c, std::string& problem) {
             if (!c.is("drc")) return problem = "face-colors is a loss of Draco only", false;
             bool r = false;
             for (std::uint32_t mi : c.meshes) {
                 Mesh& m = c.s.meshes[mi];
                 if (m.positions.empty() || !drc_face_colored(m)) continue;
                 r = true;
                 if (m.colors.empty()) drc_fill_colors(m);
                 m.groups.clear();
                 m.color = kDefault;
             }
             return r;
         }},
        {"face-order", [](Ctx& c, std::string& problem) {
             if (!(c.is("drc") && c.variant == "edgebreaker")) return problem = "face-order is a loss of Draco EdgeBreaker only", false;
             for (std::uint32_t mi : c.instances) if (c.s.meshes[mi].topology == Topology::Triangles && !c.s.meshes[mi].indices.empty()) return true;
             return false;
         }},
        // Checked and applied on the merged world-space form by drc_decoder_form().
        {"position-quantization", [](Ctx& c, std::string& problem) {
             if (!(c.is("drc") && c.variant != "lossless")) return problem = "position-quantization is a loss of quantized Draco only", false;
             return true;
         }},
        {"mesh-color", [](Ctx& c, std::string& problem) {
             if (!c.uvr()) return problem = "mesh-color is a loss of 3DXML uvr only", false;
             return true;  // threedxml_decoder_form()
         }},
        {"normal-quantization", [](Ctx& c, std::string& problem) {
             if (c.is("cgr")) return true;  // in world space: cgr_decoder_form()
             if (c.uvr()) return true;      // threedxml_decoder_form()
             if (!(c.is("drc") && c.variant != "lossless")) return problem = "normal-quantization is a loss of quantized Draco and CGR only", false;
             return true;
         }},
    };
    return table;
}

}  // namespace

Scene apply_losses(const Scene& input, const std::string& encoder, const std::string& variant, const std::vector<std::string>& features, std::string& problem) {
    Scene s = input;
    // The encoders of these formats store normals per vertex and receive a mesh with per-triangle normals split (VertexNormalScene).
    if (encoder == "gltf" || encoder == "3mf" || encoder == "dxf" || encoder == "drc" || encoder == "cgr" || encoder == "3dxml")
        for (Mesh& m : s.meshes) facet_to_vertex_normals(m);
    Ctx c{s, input, encoder, variant, {}, {}, {}, false, {}};
    c.features.insert(features.begin(), features.end());
    for_each_node(s, [&](const Node& n, const Matrix4&) {
        for (std::uint32_t mi : n.meshes) {
            c.instances.push_back(mi);
            c.meshes.insert(mi);
        }
    });
    std::set<std::string> left(features.begin(), features.end());
    for (const auto& [name, handler] : handlers()) {
        if (!left.count(name)) continue;
        std::string why;
        c.skip = false;
        const bool real = handler(c, why);
        if (c.skip) continue;   // an entry of another stage of the same key follows
        left.erase(name);
        if (!why.empty() && problem.empty()) problem = why;
        else if (!real && problem.empty()) problem = "the encoder reported '" + name + "' but the source scene has nothing of it to lose";
    }
    if (!c.dropped.empty()) remove_meshes(s, c.dropped);
    if (c.is("drc")) drc_decoder_form(c, problem);
    if (c.is("cgr")) cgr_decoder_form(c, problem);
    if (c.is("3dxml")) threedxml_decoder_form(c, problem);
    for (const std::string& f : left)
        if (problem.empty()) problem = "the encoder reported '" + f + "', which has no model of what it loses";
    return s;
}

}  // namespace testsupport::rt
